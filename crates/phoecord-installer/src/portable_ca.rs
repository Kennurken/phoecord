//! Portable mode's proxy certificate (PhoeCord Portable M3, Windows only).
//!
//! Like an installed PhoeCord, a portable one trusts its CA in Current User > Trusted Root **once
//! per PC and keeps it** (owner decision 2026-12-13): [`ensure_trusted`] does nothing when the
//! portable folder's CA is trusted already, otherwise it adds it (Windows asks "install this
//! certificate?" once) and leaves it. Nothing is removed on exit. 1.0.4 removed the certificate at
//! the end of every session and kept a marker `<data>\proxy-ca.trusted` for crash cleanup: that
//! marker is now just deleted ([`drop_old_marker`]), the certificate stays. Outside portable mode
//! every function here does nothing (`portable == false`).

use anyhow::{Result, bail};
use std::path::{Path, PathBuf};

/// The 1.0.4 marker's name in the data folder (no longer written).
pub const MARKER: &str = "proxy-ca.trusted";

/// The certificate store, behind a trait so tests never touch the real one.
pub trait CaStore {
    /// Add the CA in `ca_pem` (Current User > Trusted Root).
    fn add(&self, ca_pem: &Path) -> Result<()>;
    /// Is the certificate in `ca_pem` in the store?
    fn has(&self, ca_pem: &Path) -> Result<bool>;
}

/// The real store (`certutil -user`, no admin).
pub struct RealStore;

impl CaStore for RealStore {
    fn add(&self, ca_pem: &Path) -> Result<()> {
        phoecord_proxy::trust::install(ca_pem)
    }
    fn has(&self, ca_pem: &Path) -> Result<bool> {
        phoecord_proxy::trust::is_trusted(ca_pem)
    }
}

/// `<data>\proxy-ca.trusted`.
pub fn marker_path(data: &Path) -> PathBuf {
    data.join(MARKER)
}

/// Delete the marker a 1.0.4 session left; the certificate stays. `true` when a marker was there.
pub fn drop_old_marker(portable: bool, data: &Path) -> bool {
    portable && std::fs::remove_file(marker_path(data)).is_ok()
}

/// A portable launch that uses the proxy: make sure the CA at `ca_pem` is trusted. `Ok(false)`
/// when not portable or when it is trusted already (no prompt), `Ok(true)` when it was added now.
pub fn ensure_trusted(
    portable: bool,
    store: &dyn CaStore,
    data: &Path,
    ca_pem: &Path,
) -> Result<bool> {
    if !portable {
        return Ok(false);
    }
    drop_old_marker(portable, data);
    if store.has(ca_pem).unwrap_or(false) {
        return Ok(false);
    }
    if let Err(e) = store.add(ca_pem) {
        bail!(
            "Windows did not trust the PhoeCord certificate. Press \"Yes\" in the Windows \
             certificate window and start again ({e:#})"
        );
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Fake {
        trusted: RefCell<bool>,
        adds: RefCell<u32>,
        deny_add: bool,
    }

    impl CaStore for Fake {
        fn add(&self, _: &Path) -> Result<()> {
            *self.adds.borrow_mut() += 1;
            if self.deny_add {
                bail!("declined");
            }
            *self.trusted.borrow_mut() = true;
            Ok(())
        }
        fn has(&self, _: &Path) -> Result<bool> {
            Ok(*self.trusted.borrow())
        }
    }

    fn pem() -> PathBuf {
        PathBuf::from("ca.pem")
    }

    #[test]
    fn the_first_portable_launch_trusts_once_and_keeps_it() {
        let d = tempfile::tempdir().unwrap();
        let f = Fake::default();
        assert!(ensure_trusted(true, &f, d.path(), &pem()).unwrap());
        assert!(*f.trusted.borrow());
        // The next launch: already trusted, no second prompt.
        assert!(!ensure_trusted(true, &f, d.path(), &pem()).unwrap());
        assert_eq!(*f.adds.borrow(), 1);
        assert!(!marker_path(d.path()).exists());
    }

    #[test]
    fn a_certificate_trusted_before_needs_no_prompt() {
        let d = tempfile::tempdir().unwrap();
        let f = Fake::default();
        *f.trusted.borrow_mut() = true;
        assert!(!ensure_trusted(true, &f, d.path(), &pem()).unwrap());
        assert_eq!(*f.adds.borrow(), 0);
    }

    #[test]
    fn not_portable_touches_nothing() {
        let d = tempfile::tempdir().unwrap();
        let f = Fake::default();
        std::fs::write(marker_path(d.path()), "x\n").unwrap();
        assert!(!ensure_trusted(false, &f, d.path(), &pem()).unwrap());
        assert!(!drop_old_marker(false, d.path()));
        assert_eq!(*f.adds.borrow(), 0);
        assert!(marker_path(d.path()).exists());
    }

    #[test]
    fn an_old_marker_is_deleted_and_the_certificate_kept() {
        let d = tempfile::tempdir().unwrap();
        let f = Fake::default();
        *f.trusted.borrow_mut() = true;
        std::fs::write(
            marker_path(d.path()),
            "0123456789abcdef0123456789abcdef01234567\n",
        )
        .unwrap();
        ensure_trusted(true, &f, d.path(), &pem()).unwrap();
        assert!(!marker_path(d.path()).exists());
        assert!(*f.trusted.borrow());
    }

    #[test]
    fn a_declined_prompt_says_to_press_yes_and_start_again() {
        let d = tempfile::tempdir().unwrap();
        let f = Fake {
            deny_add: true,
            ..Fake::default()
        };
        let e = ensure_trusted(true, &f, d.path(), &pem()).unwrap_err();
        let msg = format!("{e:#}");
        assert!(msg.contains("Press \"Yes\""), "{msg}");
        assert!(msg.contains("start again"), "{msg}");
    }
}
