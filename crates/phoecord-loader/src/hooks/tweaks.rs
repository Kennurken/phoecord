//! Client behaviour switches of the 2.4.23 plugins: one-instruction rewrites of Phoenix's code,
//! found by the structural locators ([`phoecord_sigs::targets::Tweaks`], cached per build with the
//! other structural targets).
//!
//! | Plugin | Switch | What changes |
//! |:---|:---|:---|
//! | SpotifyTweaks | `keepPlayingInVoice` | the function that pauses Spotify after 30 s of talking in voice returns at once |
//! | SpotifyTweaks | `keepActivityWhenIdle` | the presence builder keeps the Spotify activity while you are idle |
//! | MoreQuickReactions | `reactionCount` | the message hover bar's `take(3)` of your most used emojis takes 1 to 20 |
//! | HideComposerButtons | `gift` | the chat bar's branch past the Nitro gift button always jumps |
//! | SendAndForget | (enabled) | after a forward to one channel or DM, the function that opens it returns at once |
//!
//! The rule is the AOB table's, "exactly one match or off": a switch whose locator missed is off,
//! and so is one whose site no longer holds the bytes the locator read on this build (another mod
//! patched it, or a cached result from other code): nothing is ever written at a guessed place.
//! Each switch stands alone; a miss is logged and turns off only that switch. The switches are
//! read once, when the loader starts: a change needs a client restart (as with the other code
//! patches, [`super::behaviour`]).

use phoecord_sigs::{
    index::Isa,
    locate::reactions,
    targets::{Patch, Tweaks},
};
use phoecord_transport::config::Config;
use std::fmt;

/// SpotifyTweaks' table in `config.toml`.
pub const SPOTIFY_ID: &str = "spotify_tweaks";
/// SendAndForget's table in `config.toml`.
pub const FORWARD_ID: &str = "send_and_forget";
/// HideComposerButtons' table in `config.toml`.
pub const COMPOSER_ID: &str = "hide_composer_buttons";
/// MoreQuickReactions' table in `config.toml`.
pub const REACTIONS_ID: &str = "more_quick_reactions";
/// How many quick reactions MoreQuickReactions shows when `reactionCount` is not set (Vencord's
/// default).
pub const REACTIONS_DEFAULT: u8 = 5;
/// The most quick reactions it shows: the hover bar has room for no more (Vencord allows 42).
pub const REACTIONS_MOST: u8 = 20;

/// One switch of one plugin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    /// SpotifyTweaks `keepPlayingInVoice`.
    SpotifyAutoPause,
    /// SpotifyTweaks `keepActivityWhenIdle`.
    SpotifyIdleActivity,
    /// SendAndForget, which has no switch but `enabled`.
    StayAfterForward,
    /// HideComposerButtons `gift`.
    ComposerGift,
    /// MoreQuickReactions `reactionCount`: how many quick reactions, 1 to [`REACTIONS_MOST`].
    QuickReactions(u8),
}

impl Switch {
    /// The plugins' boolean switches, in the order they are applied and logged.
    pub const SWITCHES: [Switch; 4] = [
        Switch::SpotifyAutoPause,
        Switch::SpotifyIdleActivity,
        Switch::StayAfterForward,
        Switch::ComposerGift,
    ];

    /// The plugin's table in `config.toml`.
    pub fn plugin(self) -> &'static str {
        match self {
            Switch::SpotifyAutoPause | Switch::SpotifyIdleActivity => SPOTIFY_ID,
            Switch::QuickReactions(_) => REACTIONS_ID,
            Switch::ComposerGift => COMPOSER_ID,
            Switch::StayAfterForward => FORWARD_ID,
        }
    }

    /// The setting that turns it on, the reused plugin's key.
    pub fn setting(self) -> &'static str {
        match self {
            Switch::SpotifyAutoPause => "keepPlayingInVoice",
            Switch::SpotifyIdleActivity => "keepActivityWhenIdle",
            Switch::QuickReactions(_) => "reactionCount",
            Switch::ComposerGift => "gift",
            Switch::StayAfterForward => "enabled",
        }
    }

    /// The patch it writes, as the locators found it on this build.
    pub fn patch(self, tweaks: &Tweaks) -> Result<Patch, String> {
        let found = match self {
            Switch::SpotifyAutoPause => &tweaks.spotify_auto_pause,
            Switch::SpotifyIdleActivity => &tweaks.spotify_idle_activity,
            Switch::ComposerGift => &tweaks.composer_gift,
            Switch::StayAfterForward => &tweaks.stay_after_forward,
            Switch::QuickReactions(count) => {
                return tweaks
                    .quick_reactions
                    .as_ref()
                    .map(|&site| reactions_patch(site, count))
                    .map_err(|e| format!("locator missed: {e}"));
            }
        };
        found
            .as_ref()
            .copied()
            .map_err(|e| format!("locator missed: {e}"))
    }
}

/// The count's `imm32` at `site` rewritten from Phoenix's 3 to `count`.
fn reactions_patch(site: usize, count: u8) -> Patch {
    let isa = Isa::X86_64 { win64: true };
    let shipped = u32::from(reactions::SHIPPED).to_le_bytes();
    Patch {
        site,
        len: 4,
        shipped,
        patched: reactions::with_count(isa, shipped, count),
    }
}

/// MoreQuickReactions' count: `reactionCount` rounded into 1..=[`REACTIONS_MOST`], or the default.
fn reaction_count(cfg: &Config) -> u8 {
    let value = cfg
        .plugins
        .get(REACTIONS_ID)
        .and_then(|t| t.get("reactionCount"))
        .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|i| i as f64)));
    match value {
        Some(v) if v.is_finite() => v.round().clamp(1.0, f64::from(REACTIONS_MOST)) as u8,
        _ => REACTIONS_DEFAULT,
    }
}

/// The switches the user turned on: none of a plugin that is not enabled; a switch missing from
/// the table takes its default (every switch here defaults to on, as in the reused plugins).
pub fn wanted(cfg: &Config) -> Vec<Switch> {
    let reactions = cfg
        .is_enabled(REACTIONS_ID)
        .then(|| Switch::QuickReactions(reaction_count(cfg)));
    Switch::SWITCHES
        .into_iter()
        .filter(|s| cfg.is_enabled(s.plugin()))
        .filter(|s| {
            cfg.plugins
                .get(s.plugin())
                .and_then(|t| t.get(s.setting()))
                .and_then(|v| v.as_bool())
                .unwrap_or(true)
        })
        .chain(reactions)
        .collect()
}

/// Why a patch was not written.
#[derive(Debug, PartialEq, Eq)]
pub enum TweakError {
    /// The site is not inside the image.
    OutOfImage,
    /// The site holds other bytes than the locator read on this build.
    Changed(Vec<u8>),
    /// A patch of a length the writer does not handle.
    Length(usize),
    /// A 2- or 4-byte patch whose site is not aligned to its own width: the single store
    /// [`write::apply`]'s doc promises (a thread sees the old or the new instruction whole, never
    /// a mix) is not guaranteed across a word boundary, so a locator bug that lands here is
    /// refused instead of silently writing a torn instruction.
    Unaligned,
    /// Windows refused to change the page protection.
    Protect,
}

impl fmt::Display for TweakError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TweakError::OutOfImage => f.write_str("the site is outside the image"),
            TweakError::Changed(found) => write!(
                f,
                "the site holds {found:02x?}, not the bytes this build ships; left alone"
            ),
            TweakError::Length(n) => write!(f, "a {n}-byte patch is not written"),
            TweakError::Unaligned => f.write_str("the site is not aligned to the patch's width"),
            TweakError::Protect => f.write_str("the page protection could not be changed"),
        }
    }
}

impl std::error::Error for TweakError {}

/// Whether `patch` may be written over `live`, the bytes now at its site: `Ok(true)` to write,
/// `Ok(false)` when they already are the patched ones (a second loader start in the same process),
/// an error for anything else.
pub fn check(patch: &Patch, live: &[u8]) -> Result<bool, TweakError> {
    if !matches!(patch.len, 1 | 2 | 4) {
        return Err(TweakError::Length(patch.len));
    }
    if live == patch.patched() {
        return Ok(false);
    }
    if live != patch.shipped() {
        return Err(TweakError::Changed(live.to_vec()));
    }
    Ok(true)
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub use write::apply;

#[cfg(all(windows, target_arch = "x86_64"))]
mod write {
    use super::{TweakError, check};
    use phoecord_sigs::targets::Patch;
    use std::ops::Range;
    use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
    use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    /// Writes `patch` into the running image at `base + patch.site`, after [`check`]ing the bytes
    /// there. One store of the patch's width, so a thread running the code sees the old or the
    /// new instruction whole: refused when the site is not aligned to that width, since only
    /// then is the store guaranteed indivisible, and the locators are trusted but not proven to
    /// keep every patch inside one aligned word.
    ///
    /// # Safety
    /// `image` must be the host exe's mapped range and `base` its start; `patch` must be what the
    /// structural locators found on this very build.
    pub unsafe fn apply(image: Range<usize>, base: usize, patch: &Patch) -> Result<(), TweakError> {
        let len = patch.len;
        let at = base
            .checked_add(patch.site)
            .filter(|&at| at >= image.start && at.saturating_add(len) <= image.end)
            .ok_or(TweakError::OutOfImage)?;
        if !matches!(len, 1 | 2 | 4) {
            return Err(TweakError::Length(len));
        }
        if at % len != 0 {
            return Err(TweakError::Unaligned);
        }
        // SAFETY: `at..at + len` lies inside the mapped image (checked above).
        let live = unsafe { std::slice::from_raw_parts(at as *const u8, len) }.to_vec();
        if !check(patch, &live)? {
            return Ok(());
        }
        let mut old = 0;
        // SAFETY: changes the protection of the page(s) holding the patch's bytes, in the image.
        if unsafe { VirtualProtect(at as *const _, len, PAGE_EXECUTE_READWRITE, &mut old) } == 0 {
            return Err(TweakError::Protect);
        }
        let p = patch.patched;
        // SAFETY: the bytes are writable now; one store of the patch's width.
        unsafe {
            match len {
                1 => (at as *mut u8).write_volatile(p[0]),
                2 => (at as *mut u16).write_unaligned(u16::from_le_bytes([p[0], p[1]])),
                _ => (at as *mut u32).write_unaligned(u32::from_le_bytes(p)),
            }
        }
        let mut ignored = 0;
        // SAFETY: puts back the protection the page(s) had.
        unsafe { VirtualProtect(at as *const _, len, old, &mut ignored) };
        // SAFETY: tells the processor that this process's code changed.
        unsafe { FlushInstructionCache(GetCurrentProcess(), at as *const _, len) };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn config(text: &str) -> Config {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "phoecord-tweaks-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, text).unwrap();
        let cfg = Config::load(&path).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        cfg
    }

    fn patch(shipped: &[u8], patched: &[u8]) -> Patch {
        let mut p = Patch {
            site: 0x1000,
            len: shipped.len(),
            shipped: [0; 4],
            patched: [0; 4],
        };
        p.shipped[..shipped.len()].copy_from_slice(shipped);
        p.patched[..patched.len()].copy_from_slice(patched);
        p
    }

    #[test]
    fn nothing_is_wanted_while_the_plugin_is_off() {
        assert!(wanted(&config("")).is_empty());
        assert!(
            wanted(&config(
                "[plugins.spotify_tweaks]\nenabled = false\nkeepPlayingInVoice = true"
            ))
            .is_empty()
        );
    }

    #[test]
    fn switches_default_on_and_turn_off_one_by_one() {
        assert_eq!(
            wanted(&config("[plugins.spotify_tweaks]\nenabled = true")),
            vec![Switch::SpotifyAutoPause, Switch::SpotifyIdleActivity]
        );
        assert_eq!(
            wanted(&config(
                "[plugins.spotify_tweaks]\nenabled = true\nkeepPlayingInVoice = false"
            )),
            vec![Switch::SpotifyIdleActivity]
        );
    }

    #[test]
    fn a_plugin_without_settings_is_its_enabled_switch() {
        assert_eq!(
            wanted(&config("[plugins.send_and_forget]\nenabled = true")),
            vec![Switch::StayAfterForward]
        );
    }

    #[test]
    fn the_reaction_count_is_clamped_and_defaults_to_five() {
        let on = |extra: &str| {
            wanted(&config(&format!(
                "[plugins.more_quick_reactions]\nenabled = true\n{extra}"
            )))
        };
        assert_eq!(on(""), vec![Switch::QuickReactions(5)]);
        assert_eq!(on("reactionCount = 8"), vec![Switch::QuickReactions(8)]);
        assert_eq!(on("reactionCount = 7.6"), vec![Switch::QuickReactions(8)]);
        assert_eq!(on("reactionCount = 0"), vec![Switch::QuickReactions(1)]);
        assert_eq!(on("reactionCount = 42"), vec![Switch::QuickReactions(20)]);
        assert!(wanted(&config("[plugins.more_quick_reactions]\nenabled = false")).is_empty());
    }

    #[test]
    fn the_reaction_patch_rewrites_only_the_count() {
        let mut t = Tweaks::missed("x");
        assert!(Switch::QuickReactions(8).patch(&t).is_err());
        t.quick_reactions = Ok(0x2a40);
        let p = Switch::QuickReactions(8).patch(&t).unwrap();
        assert_eq!(
            (p.site, p.shipped(), p.patched()),
            (0x2a40, &[3, 0, 0, 0][..], &[8, 0, 0, 0][..])
        );
        assert_eq!(check(&p, &[3, 0, 0, 0]), Ok(true));
        // Phoenix's own count is nothing to write.
        let same = Switch::QuickReactions(3).patch(&t).unwrap();
        assert_eq!(check(&same, &[3, 0, 0, 0]), Ok(false));
    }

    #[test]
    fn a_missed_locator_is_an_error_of_that_switch_only() {
        let mut t = Tweaks::missed("not found");
        t.spotify_idle_activity = Ok(patch(&[0x85], &[0x39]));
        assert!(Switch::SpotifyAutoPause.patch(&t).is_err());
        assert_eq!(
            Switch::SpotifyIdleActivity.patch(&t),
            Ok(patch(&[0x85], &[0x39]))
        );
    }

    #[test]
    fn only_the_shipped_bytes_are_overwritten() {
        let p = patch(&[0x0f, 0x85], &[0x90, 0xe9]);
        assert_eq!(check(&p, &[0x0f, 0x85]), Ok(true));
        assert_eq!(check(&p, &[0x90, 0xe9]), Ok(false), "already patched");
        assert_eq!(
            check(&p, &[0xe9, 0x00]),
            Err(TweakError::Changed(vec![0xe9, 0x00])),
            "another mod's bytes"
        );
        let odd = patch(&[1, 2, 3], &[4, 5, 6]);
        assert_eq!(check(&odd, &[1, 2, 3]), Err(TweakError::Length(3)));
    }

    /// The bytes of `pe` (a file) at `rva`.
    fn at<'a>(pe: &crate::pe::Pe<'a>, rva: usize, len: usize) -> &'a [u8] {
        let s = pe
            .sections
            .iter()
            .find(|s| {
                let start = s.virtual_address as usize;
                (start..start + s.virtual_size as usize).contains(&rva)
            })
            .expect("rva in a section");
        let off = rva - s.virtual_address as usize;
        &pe.section_data(s).expect("section bytes")[off..off + len]
    }

    /// Every tweak resolves on real builds, and its site holds the bytes it ships. Runs only when
    /// `PHOECORD_PHOENIX_EXE` names local `Discord.exe` files (separated like `PATH`): client
    /// binaries never go into the repository.
    #[test]
    fn the_tweaks_resolve_on_the_given_builds() {
        let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
            eprintln!("PHOECORD_PHOENIX_EXE is not set: nothing to check");
            return;
        };
        for path in std::env::split_paths(&paths) {
            let name = path.display().to_string();
            let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
            let pe = crate::pe::Pe::parse(&data).unwrap_or_else(|e| panic!("{name}: {e}"));
            let targets = crate::structural::locate(&pe, pe.image_base as usize, None)
                .unwrap_or_else(|| panic!("{name}: no function table"));
            let tweaks = &targets.tweaks;
            for (tweak, found) in tweaks.report() {
                assert!(found.is_ok(), "{name}: {tweak}: {found:?}");
            }
            for s in Switch::SWITCHES
                .into_iter()
                .chain([Switch::QuickReactions(8)])
            {
                let p = s.patch(tweaks).unwrap();
                assert_eq!(check(&p, at(&pe, p.site, p.len)), Ok(true), "{name}: {s:?}");
            }
        }
    }
}
