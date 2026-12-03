//! The client's switch row (Mana's labelled toggle) as an element with PhoeCord's own click
//! (task 2.3.3), from the static pass on Phoenix `0.1.0.2208` (private recon note
//! `ken-static-2.3.3-switch-row-2026-11-30.md`). Three client functions, in order:
//!
//! 1. **row** `(out, id_ptr, id_len, checked)` writes a row of [`ROW_LEN`] bytes whose
//!    `ElementId` is a `&'static str`, switched to `checked`;
//! 2. **label** `(out, row, shared_string)` sets a plain `SharedString` label on the row and
//!    writes the row's first [`LABELLED_LEN`] bytes to `out`;
//! 3. **into_any** `(out, row)` consumes the row and writes its 32-byte `AnyElement`.
//!
//! The row keeps its `on_change` at [`ON_CHANGE`]: an `Option<Rc<dyn Fn(bool, &mut Window,
//! &mut App)>>` (two words, zero for none). PhoeCord writes its own `Rc` there: a static-shaped
//! `RcBox` of its own memory whose strong count is so large that the client can never bring it to
//! zero, so the client never frees it (and never needs PhoeCord to allocate with the client's
//! allocator). The vtable's `call` gets the data pointer in `rcx`, the new state in `dl`, and the
//! window and app in `r8` and `r9`; the client's own listener reads exactly these.
//!
//! The click only tells [`set_handler`]'s handler a [`key`](callback) and the new state. The page
//! shows the change at its next render, which GPUI's click handling asks for (`window.refresh()`
//! on mouse up); that last part is **not confirmed on a running Phoenix** (2.5.1).

use super::element::{ANY_ELEMENT_WORDS, SharedString};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, PoisonError};

/// The row the client's switch builder writes.
pub const ROW_LEN: usize = 0x248;
/// The part of the row the label setter writes back.
pub const LABELLED_LEN: usize = 0x1d8;
/// Where the row keeps its `on_change`: the `Rc` pointer, then the vtable.
pub const ON_CHANGE: usize = 0x230;
/// The most distinct callbacks [`callback`] makes; each is a few words, never freed.
pub const CALLBACKS: usize = 4096;
/// So large that the client's counting never reaches zero.
const STRONG: usize = 1 << 60;

/// `(out, id_ptr, id_len, checked)`.
pub type RowFn = unsafe extern "C-unwind" fn(usize, usize, usize, usize);
/// `(out, row, label)`.
pub type LabelFn = unsafe extern "C-unwind" fn(usize, usize, usize);
/// `(out, row)`.
pub type IntoAnyFn = unsafe extern "C-unwind" fn(usize, usize);
/// `Fn::call(data, value, window, app)`; only the low byte of `value` is the `bool`.
type CallFn = unsafe extern "C-unwind" fn(*const usize, usize, usize, usize);

/// A Rust `dyn Fn` vtable: no drop glue, size, alignment, `call_once`, `call_mut`, `call`.
#[repr(C)]
struct VTable {
    drop_in_place: usize,
    size: usize,
    align: usize,
    call_once: CallFn,
    call_mut: CallFn,
    call: CallFn,
}

static VTABLE: VTable = VTable {
    drop_in_place: 0,
    size: size_of::<usize>(),
    align: align_of::<usize>(),
    call_once: on_change,
    call_mut: on_change,
    call: on_change,
};

/// The `RcBox` behind a callback: both counts, then the closure's data (the key).
#[repr(C)]
struct RcBox {
    strong: usize,
    weak: usize,
    key: usize,
}

type Handler = Box<dyn Fn(usize, bool, usize) + Send + Sync>;
static HANDLER: OnceLock<Handler> = OnceLock::new();

/// What a click does: `handler(key, new_state, app)`, `app` the client's `&mut App` (the switch's
/// listener is `Fn(&bool, &mut Window, &mut App)`; checked live on 0.1.0.2208, 2026-12-04: the
/// window and the app a render of the same window was given), on the UI thread outside a draw.
/// The first call wins.
pub fn set_handler(handler: impl Fn(usize, bool, usize) + Send + Sync + 'static) {
    let _ = HANDLER.set(Box::new(handler));
}

unsafe extern "C-unwind" fn on_change(
    data: *const usize,
    value: usize,
    _window: usize,
    app: usize,
) {
    // SAFETY: the client calls this through `VTABLE` only, with `data` pointing at the `key` of
    // one of the boxes `callback` leaked.
    let key = unsafe { *data };
    let on = value & 0xff != 0;
    // Nothing may unwind into the client's click dispatch.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if let Some(handler) = HANDLER.get() {
            handler(key, on, app);
        }
    }));
}

/// The `Rc<dyn Fn>` that reports `key`: the address of its box. One box per key, kept for the life
/// of the process; `None` once [`CALLBACKS`] keys have one.
fn callback(key: usize) -> Option<usize> {
    static BOXES: OnceLock<Mutex<HashMap<usize, usize>>> = OnceLock::new();
    let mut boxes = BOXES
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if let Some(at) = boxes.get(&key) {
        return Some(*at);
    }
    if boxes.len() >= CALLBACKS {
        return None;
    }
    let boxed: &'static mut RcBox = Box::leak(Box::new(RcBox {
        strong: STRONG,
        weak: 1,
        key,
    }));
    let at = (&raw mut *boxed) as usize;
    boxes.insert(key, at);
    Some(at)
}

/// The client's switch row functions.
#[derive(Clone, Copy)]
pub struct Switches {
    pub row: RowFn,
    pub label: LabelFn,
    pub into_any: IntoAnyFn,
}

/// Room for a row, aligned like the client's stack temporaries.
#[repr(C, align(16))]
struct Row([u8; ROW_LEN]);

#[repr(C, align(16))]
struct Any([usize; ANY_ELEMENT_WORDS]);

impl Switches {
    /// The functions at these addresses.
    ///
    /// # Safety
    /// Each address must be the entry of that client function in this process.
    #[cfg(target_pointer_width = "64")]
    pub unsafe fn at(row: usize, label: usize, into_any: usize) -> Switches {
        // SAFETY: forwarded from the caller's contract; a function pointer is one address.
        unsafe {
            Switches {
                row: std::mem::transmute::<usize, RowFn>(row),
                label: std::mem::transmute::<usize, LabelFn>(label),
                into_any: std::mem::transmute::<usize, IntoAnyFn>(into_any),
            }
        }
    }

    /// The `AnyElement` of a switch row with `id` (unique on the page), `label`, switched to
    /// `on`; a click calls the handler with `key`. `None` when no callback can be made: nothing
    /// was built then.
    ///
    /// # Safety
    /// The functions must be the client's own, and the call made on the client's UI thread inside
    /// a draw; the element must be used once, in that draw.
    pub unsafe fn element(
        &self,
        id: &'static str,
        label: &'static str,
        on: bool,
        key: usize,
    ) -> Option<[usize; ANY_ELEMENT_WORDS]> {
        let on_change = callback(key)?;
        let mut row = Row([0; ROW_LEN]);
        let mut labelled = Row([0; ROW_LEN]);
        let mut text = SharedString::of(label);
        let mut any = Any([0; ANY_ELEMENT_WORDS]);
        // SAFETY: forwarded from the caller's contract. Every buffer is as large as what the
        // client writes and aligned as it aligns them. The row and the label are moved: each is
        // used once. The `on_change` words are written while the row's own are still `None`.
        unsafe {
            (self.row)(
                (&raw mut row) as usize,
                id.as_ptr() as usize,
                id.len(),
                usize::from(on),
            );
            (self.label)(
                (&raw mut labelled) as usize,
                (&raw mut row) as usize,
                (&raw mut text) as usize,
            );
        }
        row.0[..LABELLED_LEN].copy_from_slice(&labelled.0[..LABELLED_LEN]);
        row.0[ON_CHANGE..ON_CHANGE + 8].copy_from_slice(&on_change.to_ne_bytes());
        let vtable = (&raw const VTABLE) as usize;
        row.0[ON_CHANGE + 8..ON_CHANGE + 16].copy_from_slice(&vtable.to_ne_bytes());
        // SAFETY: as above; the row is consumed.
        unsafe { (self.into_any)((&raw mut any) as usize, (&raw mut row) as usize) };
        Some(any.0)
    }
}

#[cfg(test)]
pub(crate) mod stand_in {
    //! Switch functions with the client's calling convention that keep what they are given.

    use super::*;
    use std::cell::RefCell;

    /// One row as the stand-ins saw it.
    #[derive(Debug, Default, Clone, PartialEq)]
    pub struct Seen {
        pub id: String,
        pub on: bool,
        pub label: String,
        /// The `Rc` and vtable words of the finished row.
        pub on_change: [usize; 2],
    }

    thread_local! {
        pub static ROWS: RefCell<Vec<Seen>> = const { RefCell::new(Vec::new()) };
    }

    pub fn take() -> Vec<Seen> {
        ROWS.with(|r| std::mem::take(&mut *r.borrow_mut()))
    }

    unsafe fn text(ptr: usize, len: usize) -> String {
        // SAFETY: the code under test passes a `'static` string's pointer and length.
        let bytes = unsafe { std::slice::from_raw_parts(ptr as *const u8, len) };
        String::from_utf8_lossy(bytes).into_owned()
    }

    unsafe extern "C-unwind" fn row(out: usize, id: usize, len: usize, on: usize) {
        // SAFETY: `out` is a row buffer; its first byte marks it as built.
        unsafe {
            (out as *mut u8).write_bytes(0, ROW_LEN);
            (out as *mut u8).write(0x5A);
            ROWS.with(|r| {
                r.borrow_mut().push(Seen {
                    id: text(id, len),
                    on: on & 0xff != 0,
                    ..Seen::default()
                })
            });
        }
    }

    unsafe extern "C-unwind" fn label(out: usize, row: usize, string: usize) {
        // SAFETY: `row` was filled by `row`, `string` is a static-form `SharedString`.
        unsafe {
            assert_eq!(*(string as *const u8), 0x18);
            let label = text(
                *((string + 8) as *const usize),
                *((string + 16) as *const usize),
            );
            std::ptr::copy(row as *const u8, out as *mut u8, LABELLED_LEN);
            ((out + 1) as *mut u8).write(0x7B);
            ROWS.with(|r| r.borrow_mut().last_mut().expect("a row").label = label);
        }
    }

    unsafe extern "C-unwind" fn into_any(out: usize, row: usize) {
        // SAFETY: `row` is a finished row, `out` four words.
        unsafe {
            assert_eq!(*(row as *const u8), 0x5A, "the row the builder made");
            assert_eq!(*((row + 1) as *const u8), 0x7B, "with the labelled part");
            let on_change = *((row + ON_CHANGE) as *const [usize; 2]);
            let n = ROWS.with(|r| {
                let mut r = r.borrow_mut();
                r.last_mut().expect("a row").on_change = on_change;
                r.len()
            });
            (out as *mut [usize; 4]).write([0x51, n, 0x53, 0]);
        }
    }

    pub const SWITCHES: Switches = Switches {
        row,
        label,
        into_any,
    };

    /// What the client does on a click: read the `Rc`, call through the vtable.
    ///
    /// # Safety
    /// `on_change` must be the words of a row [`SWITCHES`] finished.
    /// The `&mut App` a stand-in click passes.
    pub const APP: usize = 0xa99;

    pub unsafe fn click(on_change: [usize; 2], value: usize) {
        let [rc, vtable] = on_change;
        // SAFETY: forwarded from the caller's contract; the data follows the two counts.
        unsafe {
            let vtable = vtable as *const VTable;
            ((*vtable).call)((rc + 16) as *const usize, value, 0, APP);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_is_built_labelled_and_given_our_callback() {
        stand_in::take();
        // SAFETY: the switch functions are the stand-ins.
        let element = unsafe { stand_in::SWITCHES.element("phoecord-a", "Первый", true, 7) };
        assert_eq!(element, Some([0x51, 1, 0x53, 0]));
        let rows = stand_in::take();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].id.as_str(), rows[0].label.as_str(), rows[0].on),
            ("phoecord-a", "Первый", true)
        );
        assert_ne!(rows[0].on_change[0], 0, "an Rc");
        assert_eq!(rows[0].on_change[1], (&raw const VTABLE) as usize);
    }

    #[test]
    fn a_key_keeps_one_box_and_a_click_reports_it_with_the_new_state() {
        static CLICKS: Mutex<Vec<(usize, bool)>> = Mutex::new(Vec::new());
        set_handler(|key, on, app| {
            assert_eq!(app, stand_in::APP);
            CLICKS.lock().unwrap().push((key, on));
            assert_ne!(key, 9003, "a panic stays on this side");
        });
        stand_in::take();
        // SAFETY: the switch functions are the stand-ins.
        unsafe {
            stand_in::SWITCHES.element("a", "A", false, 9001);
            stand_in::SWITCHES.element("a", "A", true, 9001);
            stand_in::SWITCHES.element("c", "C", false, 9003);
        }
        let rows = stand_in::take();
        assert_eq!(rows[0].on_change, rows[1].on_change);
        assert_ne!(rows[0].on_change, rows[2].on_change);
        // SAFETY: each is the `on_change` of a finished row. Garbage above the low byte is what
        // a `bool` in `dl` leaves in `rdx`.
        unsafe {
            stand_in::click(rows[0].on_change, 0xAB00_0001);
            stand_in::click(rows[0].on_change, 0xAB00);
            stand_in::click(rows[2].on_change, 1);
        }
        let clicks = CLICKS.lock().unwrap();
        assert_eq!(*clicks, [(9001, true), (9001, false), (9003, true)]);
        let counts = rows[0].on_change[0] as *const usize;
        // SAFETY: the leaked box starts with its two counts.
        assert_eq!(unsafe { (*counts, *counts.add(1)) }, (STRONG, 1));
    }
}
