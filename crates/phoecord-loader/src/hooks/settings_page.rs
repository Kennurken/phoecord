//! PhoeCord's own element on Phoenix's native settings page (task 2.3.3): an inline detour on
//! the user settings section render. After the original has drawn the developer page
//! (`page = 16`, `byte [self+0x61f]`, `ken-static-2.3.3-2026-11-28.md`), the hook wraps the
//! page's output element in a new `div` with PhoeCord's element as a second child, using the
//! client's own GPUI calls (`re-2-3-10-render-abi-2026-11-29.md`, §3):
//!
//! 1. the 32-byte `AnyElement` the original left at `sret` is read;
//! 2. `div()` builds a new root; `Div::child::<AnyElement>` pushes the original onto it (moved,
//!    so the page keeps its own layout), then PhoeCord's element;
//! 3. `into_any_element` writes the new root back over `sret`.
//!
//! It runs on every render of the page (each frame builds a new tree), synchronously right after
//! the original, so everything lives in the same per-frame arena.
//!
//! **Not done yet:** PhoeCord's element is an empty `div()`. The client's own switch row
//! (`0x8b8d766`) returns a `0x244`-byte component, not an element: the page turns it into one
//! through a label from the i18n catalog (`0x89b0190`, `DEVELOPER_MODE`), a label setter
//! (`0x852f9f0`) and further steps not read yet. A text element is not located either. Not run
//! on Phoenix: the live check is task 2.5.1, after the release (ruling 2026-11-29).

use super::abi::Memory;
use super::detour::ProcessMemory;
use super::guard::{Breaker, LogFn};
use crate::hook::{HookError, HookSet};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// `page = 16` is the developer page (`ken-static-2.3.3-2026-11-28.md`).
const DEVELOPER_PAGE: u8 = 16;
/// The word holding the page byte (`+0x61f`) as its top byte.
const PAGE_WORD_OFFSET: usize = 0x618;
/// An `AnyElement`: arena, data, vtable, a zero word.
const ANY_ELEMENT_LEN: usize = 32;

/// `gpui::div(out, &'static Location)`; `out` takes the `0x88`-byte `Div`.
type DivFn = unsafe extern "C" fn(*mut u8, usize);
/// `Div::child::<AnyElement>(out, parent, child) -> out`: moves `parent` into `out` with `child`
/// (moved) pushed onto its children.
type ChildFn = unsafe extern "C" fn(*mut u8, *mut u8, *mut u8) -> *mut u8;
/// `<Div as IntoElement>::into_any_element(out, div) -> out`: consumes `div`.
type IntoAnyFn = unsafe extern "C" fn(*mut u8, *mut u8) -> *mut u8;

/// Room for one `Div` (`0x88` bytes), aligned like a stack temporary of the client's.
#[repr(C, align(16))]
struct DivSlot([u8; 0x90]);
#[repr(C, align(16))]
struct AnySlot([u8; ANY_ELEMENT_LEN]);

struct State {
    log: LogFn,
    breaker: Breaker,
    div: DivFn,
    location: usize,
    child: ChildFn,
    into_any: IntoAnyFn,
}

static STATE: OnceLock<State> = OnceLock::new();
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static LOGGED: AtomicBool = AtomicBool::new(false);

/// # Safety
/// `found` must be [`crate::locators::settings_page::find`]'s result on this running client.
pub unsafe fn prepare(
    set: &mut HookSet,
    base: usize,
    found: crate::locators::settings_page::SettingsPage,
    log: LogFn,
) -> Result<(), HookError> {
    // SAFETY: forwarded from the caller's contract: the three RVAs are the targets of the
    // render's own calls to these functions, so they have these signatures.
    let state = unsafe {
        State {
            log,
            breaker: Breaker::new("settings_page"),
            div: std::mem::transmute::<usize, DivFn>(base + found.div_rva as usize),
            location: base + found.div_location_rva as usize,
            child: std::mem::transmute::<usize, ChildFn>(base + found.child_rva as usize),
            into_any: std::mem::transmute::<usize, IntoAnyFn>(base + found.into_any_rva as usize),
        }
    };
    if STATE.set(state).is_err() {
        return Err(HookError::Detour(
            "the settings page hook is already prepared".into(),
        ));
    }
    let target = base + found.render_rva as usize;
    // SAFETY: forwarded from the caller's contract; `entry` calls the original with every
    // argument register and the one stack argument re-homed, then runs the hook.
    let hook = unsafe { set.add(target as *const (), entry as *const ()) }?;
    ORIGINAL.store(hook.original() as usize, Ordering::Release);
    Ok(())
}

/// `rcx` = sret output, `rdx` = self, `r8`/`r9` kept. The caller's stack argument 5 sits at
/// `[entry_rsp + 0x28]` (after the return address and the 32-byte home area); two pushes and
/// `sub rsp, 0x38` put it at `[rsp + 0x70]`, and it is copied to `[rsp + 0x20]`, where the
/// original finds it once `call` has pushed its return address. (The first cut read
/// `[entry_rsp + 0x20]`, the `r9` home slot, and passed that instead.)
#[unsafe(naked)]
unsafe extern "C" fn entry() {
    std::arch::naked_asm!(
        "push rsi",
        "push rdi",
        "sub rsp, 0x38",
        "mov rsi, rcx",
        "mov rdi, rdx",
        "mov rax, [rsp + 0x70]",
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
    let Some(page_word) = mem.word(this + PAGE_WORD_OFFSET) else {
        return;
    };
    if ((page_word >> 56) & 0xff) as u8 != DEVELOPER_PAGE {
        return;
    }
    let mut original = AnySlot([0; ANY_ELEMENT_LEN]);
    if !mem.read(sret, &mut original.0) || original.0[..8] == [0; 8] {
        return;
    }
    let mut root = DivSlot([0; 0x90]);
    let mut with_page = DivSlot([0; 0x90]);
    let mut ours = DivSlot([0; 0x90]);
    let mut ours_any = AnySlot([0; ANY_ELEMENT_LEN]);
    let mut full = DivSlot([0; 0x90]);
    // SAFETY: each call is one the client itself makes on this page, with buffers at least as
    // large and aligned as its own stack temporaries; every `Div` and `AnyElement` is moved
    // exactly once (into `child` or `into_any`), and the page's own element is moved into the
    // new root before `sret` is overwritten, so nothing is dropped twice or leaked. It runs inside
    // the render, where the frame's arena is open.
    unsafe {
        (state.div)(root.0.as_mut_ptr(), state.location);
        (state.child)(
            with_page.0.as_mut_ptr(),
            root.0.as_mut_ptr(),
            original.0.as_mut_ptr(),
        );
        // TODO(2.3.3): PhoeCord's switch row or page instead of an empty `div` (see the module
        // docs: the switch component's label and its conversion to an element are not read yet).
        (state.div)(ours.0.as_mut_ptr(), state.location);
        (state.into_any)(ours_any.0.as_mut_ptr(), ours.0.as_mut_ptr());
        (state.child)(
            full.0.as_mut_ptr(),
            with_page.0.as_mut_ptr(),
            ours_any.0.as_mut_ptr(),
        );
        (state.into_any)(sret as *mut u8, full.0.as_mut_ptr());
    }
    if !LOGGED.swap(true, Ordering::Relaxed) {
        (state.log)("settings page: the developer page's output wrapped with PhoeCord's element");
    }
}
