//! Joining the client's dismiss stack (`mana_gpui::components::dismiss::Stacks`), so Escape
//! closes PhoeCord's modal and not the User Settings it is drawn in.
//!
//! The client closes the top entry of this stack on Escape before any keybinding runs. An entry
//! is registered anew by every render of the view that shows the layer, and is gone with the
//! first render that does not register it. [`Dismiss::register`] does what the client's own
//! modal in User Settings does: `build` makes the entry's config around an on-dismiss closure,
//! PhoeCord puts its own vtable where the builder put the closure's, and `register` takes the
//! config. The two functions and the kind are those `phoecord-sigs`' `dismiss_stack` finds
//! (static, Phoenix `0.1.0.2498`).
//!
//! **Not run on Phoenix** (2.5.1).

use crate::hooks::abi::Memory;
use std::sync::OnceLock;

/// `build(out, name, len, kind, closure)`: fills a config; the closure is moved into its `Rc`.
pub type BuildFn = unsafe extern "C-unwind" fn(usize, usize, usize, usize, usize);
/// `register(config, window, app)`, which takes the config.
pub type RegisterFn = unsafe extern "C-unwind" fn(usize, usize, usize);
/// The closure's call: `(closure, window, app)`.
pub type OnDismiss = unsafe extern "C-unwind" fn(usize, usize, usize);

/// In `build` of `0.1.0.2498`: the `lea` of the closure's own vtable.
pub const VTABLE_LEA: usize = 330;
/// The entry's kind, as the client's User Settings modal passes it.
const KIND: usize = 0x0F;
/// The entry's name: one layer of PhoeCord's at a time. The client keeps the pointer.
static NAME: &str = "phoecord-settings-modal";
/// Room for a config (`0x88` bytes on this build) and for the closure the builder copies.
const CONFIG_WORDS: usize = 0x20;
const CLOSURE_BYTES: usize = 0x400;

#[repr(C, align(16))]
struct Config([usize; CONFIG_WORDS]);

#[repr(C, align(16))]
struct Closure([u8; CLOSURE_BYTES]);

/// A `dyn Fn` vtable.
#[repr(C)]
struct VTable {
    drop_in_place: unsafe extern "C-unwind" fn(usize),
    size: usize,
    align: usize,
    call_once: OnDismiss,
    call_mut: OnDismiss,
    call: OnDismiss,
}

unsafe extern "C-unwind" fn no_drop(_: usize) {}

/// The client's functions and PhoeCord's closure.
pub struct Dismiss {
    build: BuildFn,
    register: RegisterFn,
    /// The vtable the builder puts in the config.
    theirs: usize,
    ours: &'static VTable,
}

impl Dismiss {
    /// From the builder at `build` and the registrar at `register`; `on_dismiss` runs on
    /// Escape. `None` when the builder does not hold its vtable where this build does.
    ///
    /// # Safety
    /// `build` and `register` are those functions of the running client.
    pub unsafe fn at(
        mem: &dyn Memory,
        build: usize,
        register: usize,
        on_dismiss: OnDismiss,
    ) -> Option<Dismiss> {
        let theirs = vtable_of(mem, build)?;
        // The same size and align as the client's closure, so it frees what it allocated.
        let (size, align) = (mem.word(theirs + 8)?, mem.word(theirs + 16)?);
        if size > CLOSURE_BYTES || !align.is_power_of_two() || align > 16 {
            return None;
        }
        let ours = Box::leak(Box::new(VTable {
            drop_in_place: no_drop,
            size,
            align,
            call_once: on_dismiss,
            call_mut: on_dismiss,
            call: on_dismiss,
        }));
        // SAFETY: the caller's contract; a function pointer is one address.
        unsafe {
            Some(Dismiss {
                build: std::mem::transmute::<usize, BuildFn>(build),
                register: std::mem::transmute::<usize, RegisterFn>(register),
                theirs,
                ours,
            })
        }
    }

    /// Puts the layer on the stack for the frame being rendered. `false` when the config does
    /// not hold the client's vtable: nothing is registered then.
    ///
    /// # Safety
    /// Called from a view's render on the client's UI thread, with its window and app.
    pub unsafe fn register(&self, window: usize, app: usize) -> bool {
        let mut config = Config([0; CONFIG_WORDS]);
        let closure = Closure([0; CLOSURE_BYTES]);
        // SAFETY: the caller's contract; the builder fills the config, which is larger than
        // its own, and copies at most the closure's size from the zeros.
        unsafe {
            (self.build)(
                (&raw mut config) as usize,
                NAME.as_ptr() as usize,
                NAME.len(),
                KIND,
                (&raw const closure) as usize,
            );
        }
        let Some(slot) = config.0.iter().position(|word| *word == self.theirs) else {
            return false;
        };
        config.0[slot] = std::ptr::from_ref(self.ours) as usize;
        // SAFETY: the caller's contract; `register` moves the config in.
        unsafe { (self.register)((&raw mut config) as usize, window, app) };
        true
    }
}

/// The vtable the builder `build` gives the entry's closure: the `lea` at [`VTABLE_LEA`] on
/// 0.1.0.2498, else (Discord 2.0.x, 0x117 on 2.0.101321) the last `lea r64, [rip + disp32]` within
/// [`BUILD_REACH`] bytes whose target reads as a closure vtable (drop glue, a size and an
/// alignment). A wrong pick registers nothing: `register` only swaps a vtable it finds.
fn vtable_of(mem: &dyn Memory, build: usize) -> Option<usize> {
    if let Some(vtable) =
        lea_at(mem, build.checked_add(VTABLE_LEA)?).filter(|&v| looks_like_vtable(mem, v))
    {
        return Some(vtable);
    }
    let mut code = [0u8; BUILD_REACH];
    if !mem.read(build, &mut code) {
        return None;
    }
    (0..BUILD_REACH - 7)
        .filter(|&off| {
            code[off] & 0xF8 == 0x48 && code[off + 1] == 0x8D && code[off + 2] & 0xC7 == 0x05
        })
        .filter_map(|off| lea_at(mem, build + off))
        .filter(|&v| looks_like_vtable(mem, v))
        .last()
}

/// How far into the builder its closure's vtable is looked for.
const BUILD_REACH: usize = 0x200;

/// The target of the `lea r64, [rip + disp32]` at `at`.
fn lea_at(mem: &dyn Memory, at: usize) -> Option<usize> {
    let mut lea = [0u8; 7];
    if !mem.read(at, &mut lea) {
        return None;
    }
    let [rex, 0x8D, modrm, a, b, c, d] = lea else {
        return None;
    };
    if rex & 0xF8 != 0x48 || modrm & 0xC7 != 0x05 {
        return None;
    }
    let to = isize::try_from(i32::from_le_bytes([a, b, c, d])).ok()?;
    (at + lea.len()).checked_add_signed(to)
}

/// Whether `at` reads as a closure vtable: drop glue (null when there is none), a size up to
/// [`CLOSURE_BYTES`] and a power-of-two alignment up to 16.
fn looks_like_vtable(mem: &dyn Memory, at: usize) -> bool {
    let (Some(_), Some(size), Some(align)) = (mem.word(at), mem.word(at + 8), mem.word(at + 16))
    else {
        return false;
    };
    (1..=CLOSURE_BYTES).contains(&size) && align.is_power_of_two() && align <= 16
}

/// Whether a registration has been reported as failed.
pub static FAILED: OnceLock<()> = OnceLock::new();

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local! {
        static GIVEN: Cell<usize> = const { Cell::new(0) };
        static TAKEN: Cell<usize> = const { Cell::new(0) };
    }

    struct Bytes(Vec<(usize, Vec<u8>)>);

    impl Memory for Bytes {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            self.0.iter().any(|(at, bytes)| {
                let Some(from) = addr.checked_sub(*at) else {
                    return false;
                };
                let Some(part) = bytes.get(from..from + buf.len()) else {
                    return false;
                };
                buf.copy_from_slice(part);
                true
            })
        }
    }

    const BUILD: usize = 0x1000;
    const THEIRS: usize = 0x9000;

    unsafe extern "C-unwind" fn build(out: usize, name: usize, len: usize, kind: usize, _: usize) {
        assert_eq!((len, kind), (NAME.len(), KIND));
        // SAFETY: the name the code under test passes.
        let given = unsafe { std::slice::from_raw_parts(name as *const u8, len) };
        assert_eq!(given, NAME.as_bytes());
        // SAFETY: the config the code under test passes.
        unsafe { (out as *mut usize).add(7).write(GIVEN.get()) };
    }

    unsafe extern "C-unwind" fn register(config: usize, window: usize, app: usize) {
        assert_eq!((window, app), (1, 2));
        // SAFETY: the same config.
        TAKEN.set(unsafe { (config as *const usize).add(7).read() });
    }

    unsafe extern "C-unwind" fn closed(_: usize, _: usize, _: usize) {}

    #[test]
    fn the_entry_is_registered_with_phoecords_closure_in_the_clients_place() {
        let mut lea = vec![0x48, 0x8D, 0x05];
        let to = i32::try_from(THEIRS - (BUILD + VTABLE_LEA + 7)).unwrap();
        lea.extend(to.to_le_bytes());
        let table: Vec<u8> = [0usize, 24, 8]
            .iter()
            .flat_map(|w| w.to_le_bytes())
            .collect();
        let mem = Bytes(vec![(BUILD + VTABLE_LEA, lea), (THEIRS, table)]);
        assert_eq!(vtable_of(&mem, BUILD), Some(THEIRS));
        // SAFETY: stand-ins; the function addresses are replaced below.
        let found = unsafe { Dismiss::at(&mem, BUILD, register as *const () as usize, closed) };
        let mut dismiss = found.unwrap();
        dismiss.build = build;
        assert_eq!((dismiss.ours.size, dismiss.ours.align), (24, 8));
        GIVEN.set(THEIRS);
        // SAFETY: the stand-ins.
        assert!(unsafe { dismiss.register(1, 2) });
        assert_eq!(TAKEN.get(), std::ptr::from_ref(dismiss.ours) as usize);
        // A config without the client's vtable is not registered.
        GIVEN.set(5);
        TAKEN.set(0);
        // SAFETY: as above.
        assert!(!unsafe { dismiss.register(1, 2) });
        assert_eq!(TAKEN.get(), 0);
        // And no lea where it should be is no dismiss stack.
        assert!(vtable_of(&Bytes(Vec::new()), BUILD).is_none());
    }
}
