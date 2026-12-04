//! Colours outside the palette on the running Phoenix (task 3.1.4): a detour on every copy of
//! the client's colour builder ([`crate::locators::colour`], `fn(out: &mut Hsla, rgba: u32)`)
//! that swaps the `rgba` argument for its `[remap]` entry ([`crate::theme::Remap`]) and then runs
//! the original. Literal colours and palette colours both go through the builder, so both are
//! remapped.
//!
//! The builder runs for every colour the client builds while it paints (about 2730 call sites),
//! so the detour is lock-free: the live table is a leaked [`Remap`] behind an [`AtomicPtr`], and
//! a null pointer (no theme, or a theme without `[remap]`) is the fast path: one atomic load,
//! then the original. [`set_remap`] (the live reload) publishes a new table and never frees the
//! old one, since a paint on another thread may still be reading it; reloads are rare and a
//! table is at most [`crate::theme::remap::MAX_ENTRIES`] entries.
//!
//! The lookup is a binary search on sorted slices: it cannot panic, so nothing can unwind into
//! the client from here.
//!
//! **Not run on Phoenix yet.** The builder's shape (`rcx` = the output, `edx` = the colour) is
//! read from its prologue in `phoecord-recon` ("3.1.4 prep", 2026-12-04); the first live run of
//! the theme engine confirms it.

use crate::theme::Remap;
use std::sync::atomic::{AtomicPtr, Ordering};

static TABLE: AtomicPtr<Remap> = AtomicPtr::new(std::ptr::null_mut());

/// Publishes the table the detour applies; an empty one turns it back into a pass-through.
pub fn set_remap(remap: &Remap) {
    let next = if remap.is_empty() {
        std::ptr::null_mut()
    } else {
        Box::into_raw(Box::new(remap.clone()))
    };
    // The old table stays allocated: a paint on another thread may still be reading it.
    TABLE.swap(next, Ordering::AcqRel);
}

/// The colour the client draws for `rgba` (`0xRRGGBBAA`) under the current table.
#[inline]
pub fn remapped(rgba: u32) -> u32 {
    let table = TABLE.load(Ordering::Acquire);
    if table.is_null() {
        return rgba;
    }
    // SAFETY: a non-null pointer was published by `set_remap` from `Box::into_raw` and is never
    // freed.
    unsafe { &*table }.apply(rgba)
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub use install::{ID, prepare};

#[cfg(all(windows, target_arch = "x86_64"))]
mod install {
    use super::remapped;
    use crate::hook::{HookError, HookSet};
    use crate::locators::colour::MAX_COPIES;
    use std::sync::atomic::{AtomicUsize, Ordering};

    pub const ID: &str = "colour remap";

    /// `fn(out: &mut Hsla, rgba: u32)`: the output in `rcx`, the colour in `edx`. The other two
    /// argument registers are passed through untouched, and whatever comes back in `rax` too.
    type Builder = unsafe extern "C" fn(usize, usize, usize, usize) -> usize;

    static ORIGINALS: [AtomicUsize; MAX_COPIES] = [const { AtomicUsize::new(0) }; MAX_COPIES];

    /// One entry per copy, so each knows its own trampoline.
    unsafe extern "C" fn entry<const N: usize>(
        out: usize,
        rgba: usize,
        c: usize,
        d: usize,
    ) -> usize {
        let rgba = remapped(rgba as u32) as usize;
        // SAFETY: the trampoline of copy `N`, stored before the set was installed; the arguments
        // are the client's own but for the colour, which the builder reads as `edx` only.
        unsafe {
            let original: Builder = std::mem::transmute(ORIGINALS[N].load(Ordering::Acquire));
            original(out, rgba, c, d)
        }
    }

    const ENTRIES: [Builder; MAX_COPIES] = [
        entry::<0>, entry::<1>, entry::<2>, entry::<3>, entry::<4>, entry::<5>, entry::<6>,
        entry::<7>,
    ];

    /// Prepares a detour on every copy at `targets` (not active until the set is installed).
    /// Works once per process.
    ///
    /// # Safety
    /// Every target is the entry of a copy of the colour builder, located by
    /// [`crate::locators::colour::find`] (at most [`MAX_COPIES`]), with enough relocatable bytes
    /// at its start.
    pub unsafe fn prepare(set: &mut HookSet, targets: &[usize]) -> Result<(), HookError> {
        if targets.len() > MAX_COPIES {
            return Err(HookError::Detour(format!(
                "{} copies of the colour builder, at most {MAX_COPIES}",
                targets.len()
            )));
        }
        if ORIGINALS[0].load(Ordering::Acquire) != 0 {
            return Err(HookError::Detour(
                "the colour remap is already prepared".into(),
            ));
        }
        for (n, &target) in targets.iter().enumerate() {
            // SAFETY: forwarded from the caller's contract; the entry passes every argument on.
            let hook = unsafe { set.add(target as *const (), ENTRIES[n] as *const ()) }?;
            // Stored before the set is installed, so the detour never runs without it.
            ORIGINALS[n].store(hook.original() as usize, Ordering::Release);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One test: [`TABLE`] is process-wide.
    #[test]
    fn empty_is_a_pass_through_and_a_reload_swaps_the_table() {
        assert_eq!(remapped(0x1a1a1eff), 0x1a1a1eff);
        let table: toml::Table = r##""#1a1a1e" = "#101014""##.parse().unwrap();
        let first = Remap::from_table(&table, &mut Vec::new());
        set_remap(&first);
        assert_eq!(remapped(0x1a1a1eff), 0x101014ff);
        assert_eq!(remapped(0x2b2c31ff), 0x2b2c31ff);
        let table: toml::Table = r##""#2b2c31" = "#000000""##.parse().unwrap();
        set_remap(&Remap::from_table(&table, &mut Vec::new()));
        assert_eq!(remapped(0x1a1a1eff), 0x1a1a1eff);
        assert_eq!(remapped(0x2b2c31ff), 0x000000ff);
        set_remap(&Remap::default());
        assert_eq!(remapped(0x2b2c31ff), 0x2b2c31ff);
    }
}
