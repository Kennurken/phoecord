//! TEMPORARY raw-address probe for 2.4.16's banner lead, round 2 — not a feature, never merged.
//!
//! Round 1 ([`super::banner_probe`]) ruled out the `+0x1028` tag (equal on a profile with and
//! without a banner) and found no Discord CDN link anywhere in `ProfileView`'s own first
//! `0x2000` bytes on a live run, either profile, on both builds — so the banner's own data is
//! never written back into `ProfileView` at all. Read as: it only ever exists as a *call
//! argument* of the 3-function chain `phoecord-recon/re-2-4-16-banner-2026-12-06.md` found
//! statically (`0x9b1704` → `0x9080700` → `0xad7ba15`), live for the length of that one call,
//! never landing anywhere `banner_probe`'s memory scan could reach.
//!
//! This hooks the chain's first and last calls directly by their own RVA — not through
//! `view_wrap`, which only ever sees `ProfileView`'s own render arguments — and logs their raw
//! argument registers (Windows x64: `rcx`, `rdx`, `r8`, `r9`) plus a CDN-link scan of whatever
//! `rdx` points at. Every call is passed through to the original unchanged; nothing here writes
//! client memory or changes what the client draws.
//!
//! RVAs are 0.1.0.2208 only, the build the banner lead's addresses were all read from.

use crate::hooks::abi::Memory;

const CDN: &str = "https://cdn.discordapp.com/";
const LINK_MIN: usize = 20;
const LINK_MAX: usize = 512;

/// A CDN link at `(ptr, len)`, the same shape [`super::avatar::find_link`] reads.
fn string_at(mem: &dyn Memory, ptr: usize, len: usize) -> Option<String> {
    if ptr == 0 || !(LINK_MIN..=LINK_MAX).contains(&len) {
        return None;
    }
    [ptr, ptr.checked_add(16)?].into_iter().find_map(|at| {
        let mut head = [0u8; CDN.len()];
        if !mem.read(at, &mut head) || head != *CDN.as_bytes() {
            return None;
        }
        let mut bytes = vec![0u8; len];
        mem.read(at, &mut bytes)
            .then(|| String::from_utf8(bytes).ok())
            .flatten()
    })
}

/// Every CDN-looking `(pointer, length)` word pair in `len` bytes at `base`, each paired with
/// its byte offset from `base`; plus `base` itself tried as one direct `(ptr, len)` pair, since
/// a `&str`/`String` passed to a function by value has no memory home to scan — the registers
/// holding it (here, `rdx`/`r8`) already are that pair.
fn scan(mem: &dyn Memory, base: usize, len: usize) -> Vec<(i64, String)> {
    let mut window = vec![0u8; len];
    if !mem.read(base, &mut window) {
        return Vec::new();
    }
    let word = |i: usize| -> u64 {
        let mut w = [0u8; 8];
        w.copy_from_slice(&window[i..i + 8]);
        u64::from_le_bytes(w)
    };
    (0..len / 8 - 1)
        .filter_map(|i| {
            let (ptr, l) = (word(i * 8) as usize, word(i * 8 + 8) as usize);
            string_at(mem, ptr, l).map(|link| (i as i64 * 8, link))
        })
        .collect()
}

/// How many bytes of `rdx`'s own struct the last call's log dumps and scans (its build fills
/// `[rbp+0x1f8]`'s struct up to `0xf0` bytes — `rep movsb ecx=0xc0`-sized copies feed it, so
/// `0x100` covers it with room).
const LAST_DUMP: usize = 0x100;

#[cfg(all(windows, target_arch = "x86_64"))]
pub use install::{RVA_FIRST, RVA_LAST, prepare};

#[cfg(all(windows, target_arch = "x86_64"))]
mod install {
    use super::{LAST_DUMP, scan};
    use crate::hook::{HookError, HookSet};
    use crate::hooks::abi::Memory;
    use crate::hooks::detour::ProcessMemory;
    use crate::hooks::guard::LogFn;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

    pub const RVA_FIRST: usize = 0x9b1704;
    pub const RVA_LAST: usize = 0xad7ba15;
    /// A hard stop regardless of dedup, so a genuinely pathological case (every call distinct)
    /// still can't flood the file across a whole session.
    const MAX_LOGS: u32 = 64;

    type Fn4 = unsafe extern "C" fn(usize, usize, usize, usize) -> usize;

    /// A cheap, order-sensitive hash (FNV-1a), good enough to tell "the same bytes again" from
    /// "something changed" — not a security hash, just a dedup key.
    fn fingerprint(bytes: &[u8]) -> u64 {
        let mut h: u64 = 0xcbf29ce484222325;
        for &b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x100000001b3);
        }
        h
    }

    static LOG: OnceLock<LogFn> = OnceLock::new();
    static ORIGINAL_FIRST: AtomicUsize = AtomicUsize::new(0);
    static ORIGINAL_LAST: AtomicUsize = AtomicUsize::new(0);
    static COUNT_FIRST: AtomicU32 = AtomicU32::new(0);
    static COUNT_LAST: AtomicU32 = AtomicU32::new(0);
    /// The previous call's own argument fingerprint, so a redraw that repeats the exact same
    /// call (same `rcx`/`rdx`/`r8`/`r9`) logs once, not once per frame; a real content change
    /// (a different profile opened) always gets through.
    static LAST_FIRST: AtomicU64 = AtomicU64::new(0);
    static LAST_LAST: AtomicU64 = AtomicU64::new(0);

    unsafe extern "C" fn entry_first(rcx: usize, rdx: usize, r8: usize, r9: usize) -> usize {
        let print = fingerprint(
            [rcx, rdx, r8, r9]
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect::<Vec<u8>>()
                .as_slice(),
        );
        if LAST_FIRST.swap(print, Ordering::Relaxed) != print
            && COUNT_FIRST.fetch_add(1, Ordering::Relaxed) < MAX_LOGS
            && let Some(log) = LOG.get()
        {
            log(&format!(
                "banner-chain first(0x{RVA_FIRST:x}) rcx={rcx:#x} rdx={rdx:#x} r8={r8:#x} r9={r9:#x}"
            ));
        }
        // SAFETY: the trampoline stored before the set was installed; every argument is passed
        // through unchanged, nothing here reads or writes them beyond this log line.
        unsafe {
            let original: Fn4 = std::mem::transmute(ORIGINAL_FIRST.load(Ordering::Acquire));
            original(rcx, rdx, r8, r9)
        }
    }

    unsafe extern "C" fn entry_last(rcx: usize, rdx: usize, r8: usize, r9: usize) -> usize {
        let mem = ProcessMemory;
        let mut bytes = vec![0u8; LAST_DUMP];
        let readable = mem.read(rdx, &mut bytes);
        // Fingerprint the pointed-at struct's own bytes, not the registers: `rdx` itself can
        // differ (a different stack slot) while what it points at is identical, which is the
        // common case across redraws of the same unchanged profile.
        let print = fingerprint(&bytes);
        if (!readable || LAST_LAST.swap(print, Ordering::Relaxed) != print)
            && COUNT_LAST.fetch_add(1, Ordering::Relaxed) < MAX_LOGS
            && let Some(log) = LOG.get()
        {
            let dump = if readable {
                bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
            } else {
                "unreadable".into()
            };
            let links = scan(&mem, rdx, LAST_DUMP);
            log(&format!(
                "banner-chain last(0x{RVA_LAST:x}) rcx={rcx:#x} rdx={rdx:#x} r8={r8:#x} r9={r9:#x} rdx-dump={dump} rdx-links={links:?}"
            ));
        }
        // SAFETY: as `entry_first`.
        unsafe {
            let original: Fn4 = std::mem::transmute(ORIGINAL_LAST.load(Ordering::Acquire));
            original(rcx, rdx, r8, r9)
        }
    }

    /// Prepares both detours (not active until the set is installed). Works once per process.
    ///
    /// # Safety
    /// `base` is the running image's own base address (`GetModuleHandleW(null)`), and this must
    /// run only on 0.1.0.2208, whose `RVA_FIRST`/`RVA_LAST` these are.
    pub unsafe fn prepare(set: &mut HookSet, base: usize, log: LogFn) -> Result<(), HookError> {
        let _ = LOG.set(log);
        // SAFETY: forwarded from the caller's contract; both entries pass every argument on.
        let first = unsafe { set.add((base + RVA_FIRST) as *const (), entry_first as *const ()) }?;
        ORIGINAL_FIRST.store(first.original() as usize, Ordering::Release);
        let last = unsafe { set.add((base + RVA_LAST) as *const (), entry_last as *const ()) }?;
        ORIGINAL_LAST.store(last.original() as usize, Ordering::Release);
        Ok(())
    }
}
