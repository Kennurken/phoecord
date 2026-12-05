//! Asking the client for one more frame (task 2.4.9's motion), from ken's own static RE of
//! Phoenix `0.1.0.2208` (private recon note `ken-static-2.4.9-frames-2026-12-02.md`).
//!
//! GPUI draws a window only when it is dirty, and marking a view dirty while the window is being
//! drawn does not make it dirty again: GPUI's own `request_animation_frame` therefore puts a
//! callback on the window's next-frame list that notifies the view once the draw is over. The
//! client has no free-standing copy of that function, but it has a sibling with the same body
//! ([`crate::found::FrameRequests`], signature `frame_schedule`): it puts a boxed 16-byte closure
//! holding a word it is given on the window's next-frame list and wakes the
//! platform. Its closure then looks that word up in a registry of the client's own animations.
//!
//! [`Frames::request`] calls it with the rendered view's entity id, then gives the box it just
//! pushed PhoeCord's own vtable ([`VTABLE`]): the client's own drop glue, same size, same
//! alignment, and a `call_once` that calls `App::notify` (signature `app_notify`) with that id.
//! GPUI calls a `Box<dyn FnOnce>` through its vtable and frees it with the vtable's size and
//! alignment, so the client's allocation is freed as it would have been. The drop word is copied
//! from the vtable the client gave the box, never left at 0: a box dropped without being called
//! (a window closed with the callback pending) goes through it, and the client's code may call it
//! without a null check.
//!
//! A render's last argument is its `&mut Context<T>`: the app at [`CX_APP`] and the entity's id,
//! two `u32` halves, at [`CX_ENTITY`] (read from the client's own inlined `cx.notify()`s).
//!
//! **Not run on Phoenix** (2.5.1).

use crate::hooks::abi::Memory;
use std::sync::atomic::{AtomicUsize, Ordering};

// In a `Window`: the next-frame callbacks, an `Rc<RefCell<Vec<Box<dyn FnOnce(&mut Window, &mut
// App)>>>>`, at an offset that moves between builds (`0x3070` on 0.1.0.2208, `0x3558` on
// 0.1.0.2498): `Frames` carries it, read from `frame_schedule`'s own `mov r14, [rsi + disp32]`
// (`crate::found::FrameRequests::callbacks`), never assumed. In its `RcBox`: the borrow flag,
// then the `Vec` (capacity, pointer, length).
const BORROW: usize = 0x10;
const LIST_PTR: usize = 0x20;
const LIST_LEN: usize = 0x28;
/// One `Box<dyn FnOnce>`: data, vtable.
const BOXED: usize = 16;
/// The closure `frame_schedule` boxes: the word it is given, then a `u32`.
const CLOSURE_SIZE: usize = 16;

/// In a render's `&mut Context<T>`: `&mut App`.
pub const CX_APP: usize = 0;
/// In a render's `&mut Context<T>`: the entity's id, its index then its version.
pub const CX_ENTITY: usize = 8;

/// `frame_schedule(window, word)`.
pub type Schedule = unsafe extern "C-unwind" fn(usize, u64);
/// `App::notify(app, index, version)`.
pub type Notify = unsafe extern "C-unwind" fn(usize, u32, u32);
type CallOnce = unsafe extern "C-unwind" fn(usize, usize, usize);

/// A Rust `dyn FnOnce` vtable: drop glue, size, alignment, `call_once`. The drop glue is the
/// client's own, written once it is read (an `AtomicUsize` is laid out as a `usize`).
#[repr(C)]
struct VTable {
    drop_in_place: AtomicUsize,
    size: usize,
    align: usize,
    call_once: CallOnce,
}

static VTABLE: VTable = VTable {
    drop_in_place: AtomicUsize::new(0),
    size: CLOSURE_SIZE,
    align: 8,
    call_once: on_next_frame,
};

static NOTIFY: std::sync::OnceLock<Notify> = std::sync::OnceLock::new();

/// The same box with [`on_poll`] as its `call_once` (2.4.10): a frame-by-frame poll.
#[cfg(all(windows, target_arch = "x86_64"))]
static POLL_VTABLE: VTable = VTable {
    drop_in_place: AtomicUsize::new(0),
    size: CLOSURE_SIZE,
    align: 8,
    call_once: on_poll,
};

/// What [`poll`] asks each frame, and the frames it asks with.
#[cfg_attr(not(all(windows, target_arch = "x86_64")), allow(dead_code))]
struct Poller {
    frames: Frames,
    /// Told the client's `&mut App` outside a draw; `true` when the poll is over.
    done: fn(usize) -> bool,
}

static POLLER: std::sync::OnceLock<Poller> = std::sync::OnceLock::new();

/// The callback: `App::notify` of the id the box holds.
unsafe extern "C-unwind" fn on_next_frame(data: usize, _window: usize, app: usize) {
    // SAFETY: the client calls this through `VTABLE` only, with the box `Frames::request` gave
    // it, whose first word is an entity id, and its own `&mut App`.
    let id = unsafe { (data as *const u64).read() };
    if let Some(notify) = NOTIFY.get() {
        // SAFETY: the client's own `App::notify`, with its own app and an id it gave PhoeCord.
        unsafe { notify(app, id as u32, (id >> 32) as u32) };
    }
}

/// The poll's callback (Windows x64 only, where the process memory reader is): asks [`Poller::done`], and for one more frame while it says no and frames
/// are left (the box's word).
#[cfg(all(windows, target_arch = "x86_64"))]
unsafe extern "C-unwind" fn on_poll(data: usize, window: usize, app: usize) {
    // SAFETY: as `on_next_frame`: the box `Frames::push` gave the client, its first word ours.
    let left = unsafe { (data as *const u64).read() };
    let Some(poller) = POLLER.get() else { return };
    if (poller.done)(app) || left <= 1 {
        return;
    }
    // SAFETY: the client's UI thread, after its draw, with its own window; the list is checked
    // for a borrow before the push.
    let _ = unsafe {
        poller.frames.push(
            &crate::hooks::detour::ProcessMemory,
            window,
            left - 1,
            &POLL_VTABLE,
        )
    };
}

/// Sets what [`poll`] asks each frame. The first one set stays.
pub fn set_poller(frames: Frames, done: fn(usize) -> bool) {
    let _ = POLLER.set(Poller { frames, done });
}

/// Asks `done` of [`set_poller`] after each of the next `frames` frames of `window` until it
/// says it is done: how a UI-thread click waits for what a plugin's thread does with it (2.4.10,
/// a modal opened from that thread). `false` when no poller is set or nothing was pushed.
///
/// # Safety
/// On the client's UI thread, outside a draw, with its own window.
pub unsafe fn poll(window: usize, frames: u64) -> bool {
    let Some(poller) = POLLER.get() else {
        return false;
    };
    // The process memory reader exists on Windows x64 only, where the client runs.
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        // SAFETY: the caller's contract.
        unsafe {
            poller.frames.push(
                &crate::hooks::detour::ProcessMemory,
                window,
                frames.max(1),
                &POLL_VTABLE,
            )
        }
        .is_ok()
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = (poller, window, frames);
        false
    }
}

/// Marks the views of `entity` dirty now, outside a draw (a click): the window draws again and
/// renders them. `false` when `app_notify` was not located.
///
/// # Safety
/// `app` is the client's `&mut App`, on its UI thread, and no draw is running.
pub unsafe fn notify(app: usize, entity: u64) -> bool {
    match NOTIFY.get() {
        Some(notify) => {
            // SAFETY: the caller's contract; an id the client gave PhoeCord.
            unsafe { notify(app, entity as u32, (entity >> 32) as u32) };
            true
        }
        None => false,
    }
}

/// The entity id of the view whose render was given `cx`, as [`Frames::request`] reads it.
pub fn entity_of(mem: &dyn Memory, cx: usize) -> Option<u64> {
    let entity = mem.word(cx.checked_add(CX_ENTITY)?)? as u64;
    (entity >> 32 != 0).then_some(entity)
}

/// What a frame is asked for with.
#[derive(Clone, Copy)]
pub struct Frames {
    schedule: Schedule,
    /// Offset in a `Window` of its next-frame callbacks.
    callbacks: usize,
}

/// Why no frame was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameError {
    Unreadable,
    /// The context holds no entity id.
    NoEntity,
    /// The next-frame list is borrowed (the client would panic).
    Busy,
    /// What was pushed is not the box `frame_schedule` makes: left as it is.
    NotPushed,
}

impl Frames {
    /// The functions at these addresses; `callbacks` is the `Window` offset `schedule` reads its
    /// next-frame list at.
    ///
    /// # Safety
    /// Each address must be the entry of that client function in this process, and `callbacks`
    /// the offset read from `schedule`'s own code.
    #[cfg(target_pointer_width = "64")]
    pub unsafe fn at(schedule: usize, notify: usize, callbacks: usize) -> Frames {
        // SAFETY: forwarded from the caller's contract; a function pointer is one address.
        unsafe {
            let notify = std::mem::transmute::<usize, Notify>(notify);
            let _ = NOTIFY.set(notify);
            Frames {
                schedule: std::mem::transmute::<usize, Schedule>(schedule),
                callbacks,
            }
        }
    }

    /// Asks the client to draw `window` again after this frame, and to render again the view
    /// whose render was given `cx`. On an error nothing was pushed, or what was pushed is left as
    /// the client made it (a harmless lookup in its own registry).
    ///
    /// # Safety
    /// The functions must be the client's own; `window` and `cx` the window and context of a
    /// render that is running now, on the client's UI thread.
    pub unsafe fn request(
        &self,
        mem: &dyn Memory,
        window: usize,
        cx: usize,
    ) -> Result<(), FrameError> {
        let entity = mem.word(cx + CX_ENTITY).ok_or(FrameError::Unreadable)? as u64;
        // A slotmap key's version is never zero.
        if entity >> 32 == 0 {
            return Err(FrameError::NoEntity);
        }
        // SAFETY: forwarded from the caller's contract.
        unsafe { self.push(mem, window, entity, &VTABLE) }
    }

    /// Puts a box holding `word` on `window`'s next-frame list, called through `with`.
    ///
    /// # Safety
    /// As [`Frames::request`]; `window` may also be used outside a draw, on the UI thread.
    unsafe fn push(
        &self,
        mem: &dyn Memory,
        window: usize,
        word: u64,
        with: &'static VTable,
    ) -> Result<(), FrameError> {
        let entity = word;
        let list = mem
            .word(window + self.callbacks)
            .ok_or(FrameError::Unreadable)?;
        if mem.word(list + BORROW).ok_or(FrameError::Unreadable)? != 0 {
            return Err(FrameError::Busy);
        }
        // SAFETY: the caller's contract; the list is not borrowed, so the client's push succeeds.
        unsafe { (self.schedule)(window, entity) };
        let len = mem.word(list + LIST_LEN).ok_or(FrameError::Unreadable)?;
        let items = mem.word(list + LIST_PTR).ok_or(FrameError::Unreadable)?;
        let last = len
            .checked_sub(1)
            .and_then(|i| i.checked_mul(BOXED))
            .and_then(|o| items.checked_add(o))
            .ok_or(FrameError::NotPushed)?;
        let data = mem.word(last).ok_or(FrameError::Unreadable)?;
        let vtable = mem.word(last + 8).ok_or(FrameError::Unreadable)?;
        let drop = mem.word(vtable).ok_or(FrameError::Unreadable)?;
        if mem.word(data) != Some(entity as usize)
            || mem.word(vtable + 8) != Some(CLOSURE_SIZE)
            || mem.word(vtable + 16) != Some(8)
            || mem.word(list + BORROW) != Some(0)
        {
            return Err(FrameError::NotPushed);
        }
        // The client's drop glue for this closure: every box `frame_schedule` makes has the same
        // vtable, so one word serves them all.
        with.drop_in_place.store(drop, Ordering::Relaxed);
        // SAFETY: `last + 8` is the vtable word of the box the client has just pushed, in its
        // own list, which nothing borrows; the new vtable has the same drop glue, size and
        // alignment.
        unsafe { ((last + 8) as *mut usize).write(std::ptr::from_ref(with) as usize) };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::abi::Memory;
    use std::sync::Mutex;

    /// The list's offset in the test's window (0.1.0.2498's).
    const NEXT_FRAME_CALLBACKS: usize = 0x3558;

    /// This process's own memory, unchecked: the tests only hand it valid addresses.
    struct Direct;
    impl Memory for Direct {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            // SAFETY: test addresses only.
            unsafe {
                std::ptr::copy_nonoverlapping(addr as *const u8, buf.as_mut_ptr(), buf.len())
            };
            true
        }
    }

    #[repr(C)]
    struct RcList {
        strong: usize,
        weak: usize,
        borrow: isize,
        cap: usize,
        ptr: *mut [usize; 2],
        len: usize,
    }

    #[repr(C, align(8))]
    struct Window([u8; NEXT_FRAME_CALLBACKS + 8]);

    /// The client's drop glue for its closure: nothing to drop.
    unsafe extern "C-unwind" fn their_drop(_data: usize) {}

    /// The client's vtable; its drop word is set in [`setup`] (a function address is not a const).
    static THEIRS: Mutex<[usize; 6]> = Mutex::new([0, CLOSURE_SIZE, 8, 0, 0, 0]);

    /// What `frame_schedule` does: box the word and a `u32`, push it with its own vtable.
    unsafe extern "C-unwind" fn schedule(window: usize, word: u64) {
        // SAFETY: the test's window holds a pointer to its list at the offset.
        unsafe {
            let list = &mut *(*((window + NEXT_FRAME_CALLBACKS) as *const *mut RcList));
            assert_eq!(list.borrow, 0);
            let data = Box::leak(Box::new([word, 7])).as_mut_ptr() as usize;
            list.ptr
                .add(list.len)
                .write([data, THEIRS.lock().unwrap().as_ptr() as usize]);
            list.len += 1;
        }
    }

    static NOTIFIED: Mutex<Vec<(usize, u32, u32)>> = Mutex::new(Vec::new());
    unsafe extern "C-unwind" fn notify(app: usize, index: u32, version: u32) {
        NOTIFIED.lock().unwrap().push((app, index, version));
    }

    fn setup() -> (Box<Window>, Box<RcList>, Vec<[usize; 2]>) {
        THEIRS.lock().unwrap()[0] = their_drop as unsafe extern "C-unwind" fn(usize) as usize;
        let mut items = vec![[0usize; 2]; 4];
        let list = Box::new(RcList {
            strong: 1,
            weak: 1,
            borrow: 0,
            cap: 4,
            ptr: items.as_mut_ptr(),
            len: 0,
        });
        let mut window = Box::new(Window([0; NEXT_FRAME_CALLBACKS + 8]));
        let at = (&raw const *list) as usize;
        window.0[NEXT_FRAME_CALLBACKS..].copy_from_slice(&at.to_le_bytes());
        (window, list, items)
    }

    fn frames() -> Frames {
        // SAFETY: stand-ins with the client functions' signatures.
        unsafe {
            Frames::at(
                schedule as Schedule as usize,
                notify as Notify as usize,
                NEXT_FRAME_CALLBACKS,
            )
        }
    }

    #[test]
    fn a_request_pushes_a_callback_that_notifies_the_rendered_entity() {
        let (window, list, items) = setup();
        let cx: [u32; 4] = [0, 0, 42, 3];
        // SAFETY: stand-ins and buffers of this test.
        let result =
            unsafe { frames().request(&Direct, window.0.as_ptr() as usize, cx.as_ptr() as usize) };
        assert_eq!(result, Ok(()));
        assert_eq!(list.len, 1);
        let [data, vtable] = items[0];
        assert_eq!(vtable, (&raw const VTABLE) as usize);
        // What GPUI does with it next frame.
        // SAFETY: the vtable PhoeCord wrote, with the box the stand-in made.
        unsafe { (VTABLE.call_once)(data, 0, 0xA99) };
        assert!(NOTIFIED.lock().unwrap().contains(&(0xA99, 42, 3)));
        assert_eq!((VTABLE.size, VTABLE.align), (CLOSURE_SIZE, 8));
    }

    #[test]
    fn the_replaced_vtable_keeps_the_clients_drop_glue() {
        let (window, _list, items) = setup();
        let cx: [u32; 4] = [0, 0, 9, 2];
        // SAFETY: stand-ins and buffers of this test.
        let result =
            unsafe { frames().request(&Direct, window.0.as_ptr() as usize, cx.as_ptr() as usize) };
        assert_eq!(result, Ok(()));
        assert_eq!(items[0][1], (&raw const VTABLE) as usize);
        let drop = VTABLE.drop_in_place.load(Ordering::Relaxed);
        assert_ne!(drop, 0);
        assert_eq!(drop, THEIRS.lock().unwrap()[0]);
    }

    #[test]
    fn a_borrowed_list_or_a_missing_entity_asks_for_nothing() {
        let (window, mut list, _items) = setup();
        let w = window.0.as_ptr() as usize;
        let no_entity: [u32; 4] = [0, 0, 5, 0];
        // SAFETY: as above.
        unsafe {
            assert_eq!(
                frames().request(&Direct, w, no_entity.as_ptr() as usize),
                Err(FrameError::NoEntity)
            );
            list.borrow = -1;
            let cx: [u32; 4] = [0, 0, 5, 1];
            assert_eq!(
                frames().request(&Direct, w, cx.as_ptr() as usize),
                Err(FrameError::Busy)
            );
        }
        assert_eq!(list.len, 0);
    }
}
