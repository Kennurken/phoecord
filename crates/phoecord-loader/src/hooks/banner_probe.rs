//! TEMPORARY, read-only live probe for 2.4.16's open banner lead — not a feature, never merged.
//!
//! `phoecord-recon/re-2-4-16-banner-2026-12-06.md` (private repo) found a plausible discriminant
//! at `ProfileView` state + `0x1028` (right after the already-confirmed user id at
//! [`crate::hooks::profile::USER_ID_OFFSET`], `0x1018`) that gates two render paths, both ending
//! in the same 3-call chain — read as "has a banner" vs. not, but never confirmed against a real
//! running client. This hook changes nothing: it only logs, once per distinct profile shown, a
//! hex dump around that offset and every Discord CDN link it can find pointed at from the whole
//! scanned window, the same pointer-chase [`crate::hooks::avatar::find_link`] uses for an avatar.
//!
//! Delete this file (and its one registration line in `entry.rs`) once the live read is in
//! `phoecord-recon`; it exists only to produce that one log.

use crate::hooks::abi::Memory;
use crate::hooks::guard::LogFn;
use crate::hooks::profile::USER_ID_OFFSET;
use crate::hooks::view_wrap::{RenderCall, ViewHook};
use std::sync::atomic::{AtomicU64, Ordering};

/// How far past the state pointer to read and scan. Covers the user id (`0x1018`), the
/// candidate tag (`0x1028`) and well past it, in case the banner's own link sits further in.
const SCAN_LEN: usize = 0x2000;
/// How many bytes around `0x1028` the hex dump shows.
const DUMP_FROM: usize = 0x1000;
const DUMP_TO: usize = 0x1080;

const CDN: &str = "https://cdn.discordapp.com/";
const LINK_MIN: usize = 20;
const LINK_MAX: usize = 512;

/// A CDN link at `(ptr, len)`, the same shape [`crate::hooks::avatar::string_at`] reads.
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

/// Every `(pointer, length)`-shaped word pair in `window` that reads as a Discord CDN link,
/// paired with the byte offset (from `state`) the pointer word sat at.
fn find_links(mem: &dyn Memory, window: &[u8]) -> Vec<(usize, String)> {
    let word = |i: usize| -> u64 {
        let mut w = [0u8; 8];
        w.copy_from_slice(&window[i..i + 8]);
        u64::from_le_bytes(w)
    };
    (0..window.len() / 8 - 1)
        .filter_map(|i| {
            let (ptr, len) = (word(i * 8) as usize, word(i * 8 + 8) as usize);
            string_at(mem, ptr, len).map(|link| (i * 8, link))
        })
        .collect()
}

pub struct BannerProbe<M> {
    memory: M,
    log: LogFn,
    /// The last user id probed, so a redraw of the same profile logs only once.
    last_user: AtomicU64,
}

impl<M: Memory + Send + Sync + 'static> BannerProbe<M> {
    pub fn new(memory: M, log: LogFn) -> BannerProbe<M> {
        BannerProbe {
            memory,
            log,
            last_user: AtomicU64::new(0),
        }
    }
}

impl<M: Memory + Send + Sync + 'static> ViewHook for BannerProbe<M> {
    fn before(&self, call: &RenderCall) {
        let mut id_bytes = [0u8; 8];
        if !self.memory.read(call.state + USER_ID_OFFSET, &mut id_bytes) {
            return;
        }
        let user = u64::from_le_bytes(id_bytes);
        if user == 0 || self.last_user.swap(user, Ordering::Relaxed) == user {
            return;
        }
        let mut window = vec![0u8; SCAN_LEN];
        if !self.memory.read(call.state, &mut window) {
            (self.log)(&format!(
                "banner-probe user={user}: state window unreadable"
            ));
            return;
        }
        let tag = i32::from_le_bytes(window[0x1028..0x102c].try_into().unwrap_or_default());
        let hex: String = window[DUMP_FROM..DUMP_TO]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let links = find_links(&self.memory, &window);
        (self.log)(&format!(
            "banner-probe user={user} tag@0x1028={tag} hex[{DUMP_FROM:#x}..{DUMP_TO:#x}]={hex} links={links:?}"
        ));
    }
}
