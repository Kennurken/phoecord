//! Client behaviour patches (task 2.3.20): AlwaysTrust, NoUnblockToJump and ShowAllMessageButtons.
//!
//! # NoUnblockToJump
//!
//! (Vencord: NoUnblockToJump, by Rini, GPL-3.0-or-later.) Search, pins, the history pane, the
//! inbox and the official messages page ask one function whether a jump to a message is refused:
//! because its author is blocked, ignored or likely a spammer (private recon notes, 2.3.20). It
//! is replaced as a whole by "not refused"; nothing else about blocking changes. Off until
//! `[plugins.no_unblock_to_jump] enabled = true`.
//!
//! # AlwaysTrust
//!
//! (Vencord: AlwaysTrust, by zt and Trwy, GPL-3.0-or-later.) No "untrusted link" and "suspicious
//! download" prompts.
//!
//! Phoenix classifies every link click in one function, which asks three checks in turn (private
//! recon notes, 2.3.20). Each is a plain function, replaced as a whole; the original is not
//! called:
//!
//! | Switch | Check | Replacement | Default |
//! |:---|:---|:---|:---|
//! | `domain` | is this website trusted? | yes | on |
//! | `file` | is this a suspicious download? | no (`None`) | on |
//! | `protocol` | is this app protocol trusted? | yes | **off** |
//!
//! `protocol` is not in Vencord: with it any custom scheme opens another program without a
//! question, which is more than "untrusted link" suggests. The blocked-domain check is a safety
//! list, not a trust prompt, and is left alone.
//!
//! Switches live in `config.toml`, off until the user turns the plugin on:
//!
//! ```toml
//! [plugins.always_trust]
//! enabled = true
//! domain = true
//! file = true
//! protocol = false
//! ```
//!
//! Each patch has its own locator: a miss turns off only that patch. The replacements are a few
//! instructions that cannot panic or allocate, so they run without a panic guard. They are read
//! once, when the loader starts; a change needs a client restart (as in Vencord).
//!
//! # ShowAllMessageButtons
//!
//! (Vencord: ShowAllMessageButtons, by Nuckyz, GPL-3.0-or-later.) The message row's action
//! buttons (reply, react, more) always show, instead of only on hover or while Shift is held.
//!
//! The row does not decide this itself. GPUI's own hover/conditional-style machinery reads one
//! byte of the window input state generically, for every element that declares a
//! `.when(modifiers.shift, ...)`-style condition — confirmed by a live hardware read-watchpoint
//! on that byte while hovering a message and holding Shift (private recon notes, 2.3.20,
//! `re-2-3-20-shift-probe-2026-12-01.md`): the readers are deep in GPUI's hit-test / style-cache
//! internals, not one row function. The one write is not generic, though: a single per-event
//! function translates `GetKeyState` into the input state's ctrl/alt/shift/win bytes (`modifier_update`
//! locator). This patch runs that function unchanged — so every other key and modifier keeps
//! working — and then forces the byte it just wrote for Shift to `1`. The readers of that byte
//! (the message row, and any other modifier-gated hover reveal in the client) see Shift held.
//!
//! ## What the forced byte does not reach (static, from the matched body on 0.1.0.2208)
//!
//! The four bytes at `+0xe6f..+0xe72` are the platform window's cache of the modifiers it last
//! reported (`+0xe6f == 2` is read as "none reported yet": the function then always writes).
//! The function reads the real state with `GetKeyState` into registers and builds every event
//! it returns from those registers, never from the cache: a modifier key gives "modifiers
//! changed" (tag 9) with the real ctrl/alt/shift/win, any other key gives a key-down (tag 8)
//! with the same real modifiers packed into its argument. So:
//!
//! - key events, shortcuts and the "modifiers changed" events carry the real Shift;
//! - but the cache decides whether "modifiers changed" is sent at all: pressing Shift alone now
//!   matches the forced cache and sends nothing, so GPUI learns of a held Shift only from the
//!   next other event that carries modifiers; releasing it is still reported. A key pressed
//!   with Shift still carries Shift (its key-down reads `GetKeyState`);
//! - mouse events are not built here, so a click's modifiers do not come from this function.
//!   Whether a click handler reads the cache (Shift+click on "Delete message" deletes without the
//!   confirmation dialog) is **not checked**: it needs the live run (2.5.1). Until then the plugin
//!   stays off by default, and `docs/PLUGINS.md` says so;
//! - the function runs on key events only, so the buttons show from the first key press after
//!   the client starts, not before.
//!
//! Off until `[plugins.show_all_message_buttons] enabled = true`.

use crate::found::{Found, LocatorError, Scan};
use phoecord_transport::config::Config;

/// The plugin's table in `config.toml`.
pub const ID: &str = "always_trust";

/// One patch of AlwaysTrust.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Patch {
    Domain,
    File,
    Protocol,
}

impl Patch {
    pub const ALL: [Patch; 3] = [Patch::Domain, Patch::File, Patch::Protocol];

    /// The setting's name, Vencord's where Vencord has it.
    pub fn setting(self) -> &'static str {
        match self {
            Patch::Domain => "domain",
            Patch::File => "file",
            Patch::Protocol => "protocol",
        }
    }

    fn default_on(self) -> bool {
        self != Patch::Protocol
    }

    /// The entry of the function this patch replaces, in this build.
    pub fn locate(self, scan: &Scan<'_>) -> Result<u32, LocatorError> {
        fn rva<T>(found: Result<Found<T>, LocatorError>) -> Result<u32, LocatorError> {
            found.map(|f| f.rva)
        }
        match self {
            Patch::Domain => rva(scan.link_website_trusted()),
            Patch::File => rva(scan.link_suspicious_download()),
            Patch::Protocol => rva(scan.link_protocol_trusted()),
        }
    }
}

/// NoUnblockToJump's table in `config.toml`.
pub const NO_UNBLOCK_ID: &str = "no_unblock_to_jump";

/// Whether the user switched NoUnblockToJump on.
pub fn jump_wanted(cfg: &Config) -> bool {
    cfg.is_enabled(NO_UNBLOCK_ID)
}

/// ShowAllMessageButtons's table in `config.toml`.
pub const SHOW_BUTTONS_ID: &str = "show_all_message_buttons";

/// Whether the user switched ShowAllMessageButtons on.
pub fn show_buttons_wanted(cfg: &Config) -> bool {
    cfg.is_enabled(SHOW_BUTTONS_ID)
}

/// The patches the user switched on: none unless the plugin is enabled.
pub fn wanted(cfg: &Config) -> Vec<Patch> {
    if !cfg.is_enabled(ID) {
        return Vec::new();
    }
    let table = cfg.plugins.get(ID);
    Patch::ALL
        .into_iter()
        .filter(|p| {
            table
                .and_then(|t| t.get(p.setting()))
                .and_then(|v| v.as_bool())
                .unwrap_or_else(|| p.default_on())
        })
        .collect()
}

/// Offset of the Shift-held byte in the window input state the modifier-update function takes
/// as its fourth argument, on the build `file_version` (`None` for a build nobody read).
///
/// 0.1.0.2208 (live probe, `re-2-3-20-shift-probe-2026-12-01.md`): ctrl `+0xe6f`, alt `+0xe70`,
/// shift `+0xe71`, win `+0xe72`, all written together. 0.1.0.2498 (static, 2.4.21): the function
/// is the same instruction for instruction (`phoecord-recon/tools/dispdiff.py`, shape 1.0) and
/// every displacement of the state moved by `0x1090`, so ctrl is `+0x18ff` and shift `+0x1901`.
///
/// Any other build: the byte decoded from its own code ([`structural_modifier_state`]):
/// `+0x19e9` on 2.0.101321 and 2.0.101329, whose function takes the state first.
pub fn shift_offset_for_build(file_version: Option<&str>) -> Option<usize> {
    match file_version? {
        "0.1.0.2208" => Some(0xe71),
        "0.1.0.2498" => Some(0x1901),
        _ => structural_modifier_state().map(|state| state.shift),
    }
}

/// The argument of `modifier_update` that points to the window input state: the fourth on
/// 0.1.0.2208 and 0.1.0.2498 (`(out, msg, l_param, state) -> out`), the first on 2.0.x
/// (`(state, msg, l_param)`), decoded for the running build when the Shift byte decoded along is
/// `shift_at`.
pub fn state_arg_for(shift_at: usize) -> usize {
    structural_modifier_state()
        .filter(|state| state.shift == shift_at)
        .map_or(3, |state| state.state_arg)
}

/// Where the running build's `modifier_update` keeps Shift, when it was decoded and plausible.
fn structural_modifier_state() -> Option<phoecord_sigs::table::elements::ModifierState> {
    let state = *crate::structural::layouts()?.modifier_state.as_ref().ok()?;
    (state.state_arg < 4 && (0x100..0x10000).contains(&state.shift)).then_some(state)
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub use install::{prepare, prepare_jump, prepare_show_buttons};

#[cfg(all(windows, target_arch = "x86_64"))]
mod install {
    use super::Patch;
    use crate::hook::{HookError, HookSet};
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Windows x64: `is_website_trusted(ctx, url_ptr, url_len) -> bool` and
    /// `is_protocol_trusted` with the same arguments.
    pub(super) extern "C" fn trusted(_ctx: *mut u8, _url: *const u8, _len: usize) -> bool {
        true
    }

    /// `Option<Sus>`'s `None`, in the first word of the output.
    pub(super) const NOT_SUSPICIOUS: u64 = u64::MAX;

    /// Windows x64: `suspicious_download(out: *mut Option<Sus>, url_ptr, url_len)`, which returns
    /// `out`.
    pub(super) unsafe extern "C" fn not_suspicious(
        out: *mut u64,
        _url: *const u8,
        _len: usize,
    ) -> *mut u64 {
        // SAFETY: the client passes its own output buffer, which the original always writes; its
        // first word alone says `None`.
        unsafe { out.write(NOT_SUSPICIOUS) };
        out
    }

    /// The "not refused" case of the client's `JumpRejection`: the first word of the output
    /// alone says it, as in the original.
    pub(super) const JUMP_ALLOWED: u64 = 0x8000_0000_0000_0000;

    /// Windows x64: `jump_rejection(out: *mut JumpRejection, client, message)`, which returns
    /// `out`.
    pub(super) unsafe extern "C" fn jump_allowed(
        out: *mut u64,
        _client: *const u8,
        _message: *const u8,
    ) -> *mut u64 {
        // SAFETY: the client passes its own output buffer, which the original always writes.
        unsafe { out.write(JUMP_ALLOWED) };
        out
    }

    /// Prepares NoUnblockToJump's detour over the check at `target`.
    ///
    /// # Safety
    /// `target` must be the entry of the jump check, located by its signature, with enough
    /// relocatable bytes at its start.
    pub unsafe fn prepare_jump(set: &mut HookSet, target: usize) -> Result<(), HookError> {
        // SAFETY: forwarded from the caller's contract; the replacement has the signature and
        // ABI of the function it replaces.
        unsafe { set.add(target as *const (), jump_allowed as *const ()) }.map(drop)
    }

    /// The Shift-held byte's offset the detour writes, set once in [`prepare_show_buttons`]
    /// (see [`shift_offset_for_build`](super::shift_offset_for_build)).
    static SHIFT_AT: AtomicUsize = AtomicUsize::new(0);

    /// The relocated original of the modifier-update detour, set once in [`prepare_show_buttons`]
    /// before the hook set is installed.
    static MODIFIER_ORIGINAL: AtomicUsize = AtomicUsize::new(0);

    /// Windows x64: the per-event keyboard/modifier-state writer `modifier_update(out, msg,
    /// l_param, state) -> out` locates.
    type ModifierUpdateFn = unsafe extern "C-unwind" fn(*mut u32, u32, usize, *mut u8) -> *mut u32;

    /// Prepares ShowAllMessageButtons's detour over the modifier-state writer at `target`;
    /// `shift_at` is the Shift byte's offset in the state on this build.
    ///
    /// # Safety
    /// `target` must be the entry of the modifier-state writer, located by its signature, with
    /// enough relocatable bytes at its start, and `shift_at` the offset of the byte it writes
    /// Shift to ([`shift_offset_for_build`](super::shift_offset_for_build)).
    pub unsafe fn prepare_show_buttons(
        set: &mut HookSet,
        target: usize,
        shift_at: usize,
    ) -> Result<(), HookError> {
        // SAFETY: forwarded from the caller's contract; `shift_always_held` has the signature
        // and ABI of the function it covers and passes every argument to it unchanged.
        let hook = unsafe {
            set.add(
                target as *const (),
                shift_always_held as ModifierUpdateFn as *const (),
            )
        }?;
        // Stored before the set is installed, so the detour never runs without it.
        MODIFIER_ORIGINAL.store(hook.original() as usize, Ordering::Release);
        SHIFT_AT.store(shift_at, Ordering::Release);
        STATE_ARG.store(super::state_arg_for(shift_at), Ordering::Release);
        Ok(())
    }

    /// Which of the four argument registers carries the window input state
    /// ([`state_arg_for`](super::state_arg_for)), set once in [`prepare_show_buttons`].
    static STATE_ARG: AtomicUsize = AtomicUsize::new(3);

    /// Runs the client's own modifier-state writer unchanged, then forces the Shift-held byte
    /// it just wrote to `1`. The byte is read generically by GPUI's hover/conditional-style
    /// machinery (not by one message-row function), so this makes the engine always believe
    /// Shift is held. The four argument registers and the return register pass through as they
    /// are, so the same detour covers 2.0.x's `(state, msg, l_param)` writer; the state is the
    /// argument [`STATE_ARG`] names.
    unsafe extern "C-unwind" fn shift_always_held(
        out: *mut u32,
        msg: u32,
        l_param: usize,
        state: *mut u8,
    ) -> *mut u32 {
        // SAFETY: the trampoline of the function this detour covers, stored before the detour is
        // installed; every argument is passed on exactly as received.
        let original: ModifierUpdateFn =
            unsafe { std::mem::transmute(MODIFIER_ORIGINAL.load(Ordering::Acquire)) };
        // SAFETY: as above; `out` and `state` are the caller's, untouched here.
        let ret = unsafe { original(out, msg, l_param, state) };
        let state = match STATE_ARG.load(Ordering::Acquire) {
            0 => out.cast::<u8>(),
            3 => state,
            // A state in the message or `l_param` register is no pointer this detour can trust.
            _ => std::ptr::null_mut(),
        };
        if !state.is_null() {
            // SAFETY: `state` is the client's own window input state, large enough that the
            // original just wrote to it at this same offset (the other three modifier bytes
            // immediately before it, a struct tag and a timestamp immediately after).
            unsafe { state.add(SHIFT_AT.load(Ordering::Acquire)).write(1) };
        }
        ret
    }

    /// Prepares the detour of `patch` over the function at `target` (not active until the set is
    /// installed).
    ///
    /// # Safety
    /// `target` must be the entry of the function `patch` replaces, located by its signature,
    /// with enough relocatable bytes at its start.
    pub unsafe fn prepare(set: &mut HookSet, patch: Patch, target: usize) -> Result<(), HookError> {
        let detour = match patch {
            Patch::Domain | Patch::Protocol => trusted as *const (),
            Patch::File => not_suspicious as *const (),
        };
        // SAFETY: forwarded from the caller's contract; each replacement has the signature and
        // ABI of the function it replaces.
        unsafe { set.add(target as *const (), detour) }.map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signatures::SignatureSet;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn config(text: &str) -> Config {
        // Tests run in parallel: each call needs its own directory.
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "phoecord-behaviour-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config.toml");
        std::fs::write(&file, text).unwrap();
        let cfg = Config::load(&file).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        cfg
    }

    #[test]
    fn off_until_enabled_and_protocol_only_when_asked_for() {
        assert!(wanted(&Config::default()).is_empty());
        assert!(wanted(&config("[plugins.always_trust]\ndomain = true")).is_empty());
        assert_eq!(
            wanted(&config("[plugins.always_trust]\nenabled = true")),
            [Patch::Domain, Patch::File]
        );
        assert_eq!(
            wanted(&config(
                "[plugins.always_trust]\nenabled = true\ndomain = false\nprotocol = true"
            )),
            [Patch::File, Patch::Protocol]
        );
    }

    #[test]
    fn a_missing_signature_turns_off_only_its_patch() {
        // Made-up code; each name finds its own bytes, `protocol` has no entry.
        let set = SignatureSet::parse(
            "[build.\"1\"]\n\
             link_website_trusted = { aob = \"11 22 33\" }\n\
             link_suspicious_download = { aob = \"44 55 66\" }",
        )
        .unwrap();
        let version = crate::version::ClientVersion {
            file_version: Some("1".into()),
            text_hash: "00".into(),
            text_rva: 0x1000,
            text_len: 0,
        };
        let (_, sigs) = set.select(&version).unwrap();
        let text = [0u8, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66];
        let scan = Scan {
            sigs,
            text: &text,
            text_rva: 0x1000,
            image_len: 0x2000,
            structural: None,
            build: "",
        };
        assert_eq!(Patch::Domain.locate(&scan), Ok(0x1001));
        assert_eq!(Patch::File.locate(&scan), Ok(0x1004));
        assert_eq!(
            Patch::Protocol.locate(&scan),
            Err(LocatorError::Missing("link_protocol_trusted"))
        );
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn the_detours_replace_the_checks_and_are_removed() {
        use crate::hook::HookSet;
        use std::hint::black_box;

        // Stand-ins with the client functions' signatures.
        #[inline(never)]
        extern "C" fn untrusted(_ctx: *mut u8, _url: *const u8, len: usize) -> bool {
            black_box(len) == usize::MAX
        }
        #[inline(never)]
        unsafe extern "C" fn suspicious(out: *mut u64, _url: *const u8, len: usize) -> *mut u64 {
            // SAFETY: the test passes a valid buffer.
            unsafe { out.write(black_box(len) as u64) };
            out
        }
        type Trusted = extern "C" fn(*mut u8, *const u8, usize) -> bool;
        type Suspicious = unsafe extern "C" fn(*mut u64, *const u8, usize) -> *mut u64;
        let trusted_fn = black_box(untrusted as Trusted);
        let suspicious_fn = black_box(suspicious as Suspicious);
        let call = || {
            let mut out = 0u64;
            let null = std::ptr::null_mut();
            // SAFETY: `out` is a valid buffer; neither stand-in reads the url.
            let back = unsafe { suspicious_fn(&mut out, null, 7) };
            assert_eq!(back, &raw mut out);
            (trusted_fn(null, null, 7), out)
        };
        assert_eq!(call(), (false, 7));

        let mut set = HookSet::new();
        // SAFETY: both targets are functions of this test with the replacements' signatures.
        unsafe {
            prepare(&mut set, Patch::Domain, trusted_fn as usize).unwrap();
            prepare(&mut set, Patch::File, suspicious_fn as usize).unwrap();
        }
        set.install_all().unwrap();
        assert_eq!(call(), (true, u64::MAX));
        set.uninstall_all().unwrap();
        assert_eq!(call(), (false, 7));
    }

    #[test]
    fn the_jump_patch_is_off_until_enabled() {
        assert!(!jump_wanted(&Config::default()));
        assert!(!jump_wanted(&config(
            "[plugins.no_unblock_to_jump]\nenabled = false"
        )));
        assert!(jump_wanted(&config(
            "[plugins.no_unblock_to_jump]\nenabled = true"
        )));
        // The other plugin's switch does nothing here.
        assert!(!jump_wanted(&config(
            "[plugins.always_trust]\nenabled = true"
        )));
    }

    #[test]
    fn the_show_buttons_patch_is_off_until_enabled() {
        assert!(!show_buttons_wanted(&Config::default()));
        assert!(!show_buttons_wanted(&config(
            "[plugins.show_all_message_buttons]\nenabled = false"
        )));
        assert!(show_buttons_wanted(&config(
            "[plugins.show_all_message_buttons]\nenabled = true"
        )));
        // Another plugin's switch does nothing here.
        assert!(!show_buttons_wanted(&config(
            "[plugins.always_trust]\nenabled = true"
        )));
    }

    #[test]
    fn the_shift_byte_is_known_per_build() {
        assert_eq!(shift_offset_for_build(Some("0.1.0.2208")), Some(0xe71));
        assert_eq!(shift_offset_for_build(Some("0.1.0.2498")), Some(0x1901));
        assert_eq!(shift_offset_for_build(Some("0.1.0.9999")), None);
        assert_eq!(shift_offset_for_build(None), None);
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn the_show_buttons_detour_forces_shift_and_is_removed() {
        use crate::hook::HookSet;
        use std::hint::black_box;

        // The first of the four modifier bytes in the stand-in's state: the build's own layout.
        static CTRL_AT: AtomicUsize = AtomicUsize::new(0);

        // A stand-in with the modifier-update function's signature: writes ctrl/alt/shift/win
        // from its low nibble (bit 0..3) into the state at CTRL_AT.., as the real function
        // does, and hands back `out` with its own tag.
        #[inline(never)]
        unsafe extern "C-unwind" fn update(
            out: *mut u32,
            msg: u32,
            l_param: usize,
            state: *mut u8,
        ) -> *mut u32 {
            let bits = black_box(l_param) as u8;
            let at = CTRL_AT.load(Ordering::Relaxed);
            // SAFETY: the test passes a buffer with room for these offsets.
            unsafe {
                state.add(at).write(bits & 1);
                state.add(at + 1).write((bits >> 1) & 1);
                state.add(at + 2).write((bits >> 2) & 1);
                state.add(at + 3).write((bits >> 3) & 1);
                out.write(msg);
            }
            out
        }
        type Update = unsafe extern "C-unwind" fn(*mut u32, u32, usize, *mut u8) -> *mut u32;
        let update_fn = black_box(update as Update);

        // Stand-ins of both builds: 0.1.0.2208's state and 0.1.0.2498's, whose bytes moved.
        for (build, ctrl_at) in [("0.1.0.2208", 0xe6fusize), ("0.1.0.2498", 0x18ff)] {
            CTRL_AT.store(ctrl_at, Ordering::Relaxed);
            let shift_at = shift_offset_for_build(Some(build)).unwrap();
            assert_eq!(shift_at, ctrl_at + 2, "{build}");
            let mut state = vec![0u8; ctrl_at + 0x20];
            let mut call = |l_param: usize| {
                let mut out = 0u32;
                // SAFETY: `state` has room for every offset the stand-in and the detour touch.
                unsafe { update_fn(&mut out, 42, l_param, state.as_mut_ptr()) };
                (
                    out,
                    state[ctrl_at],
                    state[ctrl_at + 1],
                    state[ctrl_at + 2],
                    state[ctrl_at + 3],
                )
            };
            assert_eq!(call(0b0000), (42, 0, 0, 0, 0), "{build}");
            assert_eq!(call(0b0100), (42, 0, 0, 1, 0), "{build}"); // shift alone, from the key state

            let mut set = HookSet::new();
            // SAFETY: the target is a function of this test with the replacement's signature, and
            // `shift_at` is the byte the stand-in writes Shift to.
            unsafe { prepare_show_buttons(&mut set, update_fn as usize, shift_at) }.unwrap();
            set.install_all().unwrap();
            // Ctrl, alt and win still come from the real key state; shift is always forced on.
            assert_eq!(call(0b0000), (42, 0, 0, 1, 0), "{build}");
            assert_eq!(call(0b1011), (42, 1, 1, 1, 1), "{build}");
            set.uninstall_all().unwrap();
            assert_eq!(call(0b0000), (42, 0, 0, 0, 0), "{build}");
        }
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn the_jump_detour_allows_and_is_removed() {
        use crate::hook::HookSet;
        use std::hint::black_box;

        // A stand-in with the check's signature that refuses (case 1).
        #[inline(never)]
        unsafe extern "C" fn refused(out: *mut u64, _client: *const u8, _m: *const u8) -> *mut u64 {
            // SAFETY: the test passes a valid buffer.
            unsafe { out.write(black_box(0x8000_0000_0000_0001)) };
            out
        }
        type Check = unsafe extern "C" fn(*mut u64, *const u8, *const u8) -> *mut u64;
        let check = black_box(refused as Check);
        let call = || {
            let mut out = 0u64;
            let null = std::ptr::null();
            // SAFETY: `out` is a valid buffer; the stand-in reads nothing else.
            let back = unsafe { check(&mut out, null, null) };
            assert_eq!(back, &raw mut out);
            out
        };
        assert_eq!(call(), 0x8000_0000_0000_0001);

        let mut set = HookSet::new();
        // SAFETY: the target is a function of this test with the replacement's signature.
        unsafe { prepare_jump(&mut set, check as usize) }.unwrap();
        set.install_all().unwrap();
        assert_eq!(call(), 0x8000_0000_0000_0000);
        set.uninstall_all().unwrap();
        assert_eq!(call(), 0x8000_0000_0000_0001);
    }
}
