//! Reading an APK as a zip file, wherever its bytes are. Rebuilding one is `files.rs` and `one.rs`.
//!
//! The input is not trusted. Nothing of it becomes a path on this computer, and what could make
//! two readers see different files (a name that is there twice, entries that overlap) is refused.

use std::io::{Read, Seek};

use anyhow::{Context, bail, ensure};
use object::Endianness;
use object::elf::{EM_AARCH64, FileHeader64};
use object::read::elf::FileHeader as _;
use zip::ZipArchive;

pub(crate) const MANIFEST: &str = "AndroidManifest.xml";
pub(crate) const PACKAGE: &str = "com.discord";
/// Discord's own is well under 1 MB.
pub(crate) const MAX_MANIFEST: u64 = 16 << 20;

pub(crate) fn open<R: Read + Seek>(apk: R) -> anyhow::Result<ZipArchive<R>> {
    ZipArchive::new(apk).context("not an APK (not a zip file, or a damaged one)")
}

/// The loader has to be a 64-bit ARM library, or Discord would not start with it.
pub fn check_loader(loader: &[u8]) -> anyhow::Result<()> {
    let machine = FileHeader64::<Endianness>::parse(loader)
        .ok()
        .and_then(|header| Some(header.e_machine(header.endian().ok()?)));
    ensure!(
        machine == Some(EM_AARCH64),
        "the loader is not a 64-bit ARM library; it should be libpcl.so built for Android"
    );
    Ok(())
}

/// Refuses an APK that two readers could see differently, or with names that lead out of it.
pub(crate) fn check_entries<R: Read + Seek>(archive: &mut ZipArchive<R>) -> anyhow::Result<()> {
    ensure!(
        !archive.has_duplicate_names() && !archive.has_overlapping_entries()?,
        "a damaged APK: its entries repeat or overlap"
    );
    for i in 0..archive.len() {
        let entry = archive.by_index_raw(i)?;
        let name = entry.name().context("an entry's name can't be read")?;
        ensure!(
            entry.enclosed_name().is_some() && !name.contains('\\'),
            "an entry has a name no APK should have: {name:?}"
        );
        ensure!(!entry.encrypted(), "{name:?} is encrypted");
    }
    Ok(())
}

/// The bytes of the binary manifest.
pub(crate) fn manifest<R: Read + Seek>(archive: &mut ZipArchive<R>) -> anyhow::Result<Vec<u8>> {
    let Some(manifest) = archive.index_for_name(MANIFEST) else {
        bail!("not an APK: it has no {MANIFEST}");
    };
    let mut bytes = Vec::new();
    archive
        .by_index(manifest)?
        .take(MAX_MANIFEST)
        .read_to_end(&mut bytes)
        .with_context(|| format!("reading {MANIFEST}"))?;
    Ok(bytes)
}

#[cfg(not(target_family = "wasm"))]
/// Whether a binary manifest has this string among its own: they are all in one pool, each with
/// its length before it and a zero after it, in UTF-8 or UTF-16. A split names the package too.
pub(crate) fn names_package(manifest: &[u8], package: &str) -> bool {
    let length = package.len() as u8;
    let utf8 = [&[length, length], package.as_bytes(), &[0]].concat();
    let utf16: Vec<u8> = [u16::from(length)]
        .into_iter()
        .chain(package.encode_utf16())
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    [utf8, utf16]
        .iter()
        .any(|wanted| manifest.windows(wanted.len()).any(|part| part == wanted))
}

/// Where a stored entry's bytes have to start: a multiple of this.
pub(crate) fn alignment(name: &str) -> u16 {
    if name.ends_with(".so") { 16 * 1024 } else { 4 }
}

/// Whether an entry belongs to an old signature: a JAR (v1) one, or the Play Store's
/// `stamp-cert-sha256`. In `META-INF/` only files directly in it count: the rest of that folder
/// is the app's own, and `base.apk` has `META-INF/services/` there, which `ServiceLoader` reads
/// at run time. A v2 or v3 signature is not an entry at all; it sits between the entries and the
/// central directory and is lost when the zip is rebuilt.
pub(crate) fn is_signature_file(entry: &str) -> bool {
    if entry == "stamp-cert-sha256" {
        return true;
    }
    let upper = entry.to_ascii_uppercase();
    let Some(name) = upper.strip_prefix("META-INF/") else {
        return false;
    };
    !name.contains('/')
        && (name == "MANIFEST.MF"
            || [".SF", ".RSA", ".DSA", ".EC"]
                .iter()
                .any(|ext| name.ends_with(ext)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_files_are_recognised() {
        for name in [
            "META-INF/MANIFEST.MF",
            "META-INF/BNDLTOOL.SF",
            "META-INF/BNDLTOOL.RSA",
            "META-INF/CERT.DSA",
            "META-INF/CERT.EC",
            "meta-inf/cert.rsa",
            "stamp-cert-sha256",
        ] {
            assert!(is_signature_file(name), "{name}");
        }
    }

    #[test]
    fn the_rest_of_meta_inf_stays() {
        for name in [
            "META-INF/services/b60.c",
            "META-INF/services/some.RSA",
            "META-INF/androidx.core_core.version",
            "META-INF/kotlin_release.kotlin_module",
            "META-INF/com/android/build/gradle/app-metadata.properties",
            "assets/META-INF/MANIFEST.MF",
            "MANIFEST.MF",
            "res/raw/cert.rsa",
            "assets/stamp-cert-sha256",
        ] {
            assert!(!is_signature_file(name), "{name}");
        }
    }

    #[test]
    fn the_package_is_the_whole_string() {
        let utf16 = |text: &str| -> Vec<u8> {
            [text.len() as u16]
                .into_iter()
                .chain(text.encode_utf16())
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .collect()
        };
        assert!(names_package(b"..\x0b\x0bcom.discord\0..", PACKAGE));
        assert!(names_package(&utf16("com.discord"), PACKAGE));
        assert!(!names_package(&utf16("com.discord.other"), PACKAGE));
        assert!(!names_package(b"\x11\x11com.discord.other\0", PACKAGE));
        assert!(!names_package(b"", PACKAGE));
    }
}
