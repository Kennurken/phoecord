//! PhoeCord's own row on Phoenix's native settings page (task 2.3.3): an inline detour on the
//! user settings section render, calling the client's own Mana/GPUI builders to append a row
//! after Phoenix finishes drawing the developer page (`page = 16`, `byte [self+0x61f]`,
//! `ken-static-2.3.3-2026-11-28.md`), rather than re-implementing `Div`/`Style` byte layouts.
//!
//! The call chain (`ken-static-2.3.3-mana-abi-2026-11-29.md`): the switch-row builder
//! (`SettingsPage::switch_row_rva`) builds a complete, self-contained toggle row given an id
//! string and a state bit — the same shared library call every settings switch on the page uses,
//! 213 call sites across the binary. `append` (`SettingsPage::append_rva`) then splices that row
//! into the page's own root content, the value already sitting at the render's sret slot once the
//! original has run. Both calls happen synchronously, right after the original returns, still
//! inside the same per-frame arena the rest of that frame's tree keeps allocating from (the same
//! reasoning [`context_menu`](super::context_menu) already relies on for its own native append
//! call) — never across a frame boundary, which is what the client's own `"attempted to
//! dereference an ArenaRef after its Arena was cleared"` panic guards against.
//!
//! Not attempted here, by design (`ken-static-2.3.3-mana-abi-2026-11-29.md`, "still open"): a
//! label or description on the row (the client's own text goes through its i18n/formatting
//! engine, far deeper and riskier to call into than a plain builder) and the two cosmetic
//! `Styled`-chain setters. Whether `append` replaces a single child or pushes onto a list is also
//! unresolved by reading alone — this row is the live smoke test that settles it (task 2.5.1,
//! after the release, ruling 2026-11-29): until then, this code is written but not exercised
//! against a running client.

use super::abi::Memory;
use super::detour::ProcessMemory;
use super::guard::{Breaker, LogFn};
use crate::hook::{HookError, HookSet};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Id string for PhoeCord's row, in the same shape the client's own switch rows use (a short,
/// stable key — `"set-devmode"` for Developer Mode). Never freed: a `'static` reference into this
/// DLL's own rodata, unlike the row itself, which the client's per-frame arena owns.
const ROW_ID: &str = "phoecord_settings_row";

/// `page = 16` is the developer page (`ken-static-2.3.3-2026-11-28.md`); not shown anywhere until
/// its own native sidebar entry (Developer Mode) is reached, same as the client's own switch.
const DEVELOPER_PAGE: u8 = 16;

struct State {
    log: LogFn,
    breaker: Breaker,
    switch_row: SwitchRow,
    append: Append,
}

/// `(out: *mut row, id: *const u8, id_len: usize, state: u8) -> *mut row`. `out` only needs to
/// outlive this call: the client's per-frame arena takes ownership of its own copy (the same
/// `0x88`-byte-wrapper-into-larger-scratch shape `div`'s own locator analysis already found; the
/// generous size here is scratch room, not a load-bearing struct size).
type SwitchRow = unsafe extern "C" fn(*mut u8, *const u8, usize, u8) -> *mut u8;
/// `(root: usize, row: *const u8) -> *mut u8`. `root` is the value already at the render's sret
/// slot once the original has run (`*sret`, not `sret` itself).
type Append = unsafe extern "C" fn(usize, *const u8) -> *mut u8;

static STATE: OnceLock<State> = OnceLock::new();
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
/// Set once appended, so every later render of the page (every frame it stays open) does not
/// re-append: left for the live test (task 2.5.1) to say whether that is even needed, or whether
/// `append` already replaces instead of accumulating.
static APPENDED_ONCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// # Safety
/// `found` must be [`crate::locators::settings_page::find`]'s result on this running client: the
/// render's own entry (unique match of its 48-byte prologue), and the switch-row/append RVAs
/// resolved from it, turned into absolute addresses in this process.
pub unsafe fn prepare(
    set: &mut HookSet,
    base: usize,
    found: crate::locators::settings_page::SettingsPage,
    log: LogFn,
) -> Result<(), HookError> {
    let state = State {
        log: log.clone(),
        breaker: Breaker::new("settings_page"),
        // SAFETY: forwarded from the caller's contract: these RVAs are the switch-row builder
        // and append, found from the render's own (unique) entry.
        switch_row: unsafe {
            std::mem::transmute::<usize, SwitchRow>(base + found.switch_row_rva as usize)
        },
        append: unsafe { std::mem::transmute::<usize, Append>(base + found.append_rva as usize) },
    };
    if STATE.set(state).is_err() {
        return Err(HookError::Detour(
            "the settings page hook is already prepared".into(),
        ));
    }
    let target = base + found.render_rva as usize;
    // SAFETY: forwarded from the caller's contract; `entry` calls the original with every
    // argument register and the one stack argument (`Context`, re-homed to this deeper frame)
    // untouched, then inspects the sret slot and `self` afterwards.
    let hook = unsafe { set.add(target as *const (), entry as *const ()) }?;
    ORIGINAL.store(hook.original() as usize, Ordering::Release);
    Ok(())
}

/// `rcx` = sret output, `rdx` = self (`UserSettings`), `r8`/`r9` kept, stack arg 5 (`Context`,
/// `[entry_rsp+0x20]`) re-homed to where the original will look for it from this deeper frame:
/// two pushes (`0x10`) plus `sub rsp, 0x38` deeper, so `0x10+0x38+0x20 = 0x68` before the call.
#[unsafe(naked)]
unsafe extern "C" fn entry() {
    std::arch::naked_asm!(
        "push rsi",
        "push rdi",
        "sub rsp, 0x38",
        "mov rsi, rcx",
        "mov rdi, rdx",
        "mov rax, [rsp + 0x68]",
        "mov [rsp + 0x20], rax",
        "call qword ptr [rip + {original}]",
        "mov [rsp + 0x30], rax",
        "mov rcx, rsi",
        "mov rdx, rdi",
        "call {hook}",
        "mov rax, [rsp + 0x30]",
        "add rsp, 0x38",
        "pop rdi",
        "pop rsi",
        "ret",
        hook = sym on_entry,
        original = sym ORIGINAL,
    );
}

/// Called after the original render returns, with the same `sret`/`self` it was entered with.
extern "C" fn on_entry(sret: usize, this: usize) {
    let Some(state) = STATE.get() else { return };
    state
        .breaker
        .guard(&state.log, || (), || after_render(state, sret, this));
}

fn after_render(state: &State, sret: usize, this: usize) {
    let mem = ProcessMemory;
    let Some(page_word) = mem.word(this + 0x618) else {
        return;
    };
    let page = ((page_word >> 56) & 0xff) as u8;
    if page != DEVELOPER_PAGE {
        return;
    }
    if APPENDED_ONCE.swap(true, Ordering::AcqRel) {
        return;
    }
    let Some(root) = mem.word(sret) else {
        return (state.log)("settings page: sret slot not readable, row not appended");
    };
    // A generous scratch buffer: the switch-row builder's own fields go up to +0x243 on
    // 0.1.0.2208 (`ken-static-2.3.3-mana-abi-2026-11-29.md`); only this call's own stack frame
    // needs to outlive it, not the process, so any headroom here is cheap.
    let mut row = [0u8; 0x300];
    // SAFETY: `row` is this call's own 0x300-byte stack buffer, well over the builder's own
    // largest observed field offset; `ROW_ID` is a `'static` string in this DLL's own rodata.
    // The client's per-frame arena, still open (this runs synchronously right after the
    // original, before the frame's tree walk moves on), takes ownership of its own copy, so the
    // builder does not need `row` to outlive this call.
    unsafe {
        (state.switch_row)(row.as_mut_ptr(), ROW_ID.as_ptr(), ROW_ID.len(), 1);
    }
    // SAFETY: `root` is the page's own root content, already valid (the original just populated
    // it); `row` is this call's freshly built row, still backed by the same stack frame.
    unsafe {
        (state.append)(root, row.as_ptr());
    }
    (state.log)(
        "settings page: a PhoeCord row appended to the developer page (2.3.3, not yet live-tested, task 2.5.1)",
    );
}
