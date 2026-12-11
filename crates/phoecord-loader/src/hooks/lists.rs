//! The channel and server lists (task 2.3.19): the order PinDMs and BetterFolders give the DM
//! list and the rail, and PinDMs' pin on a DM row. What is reordered and why there is in
//! [`crate::ui::lists`]; the addresses are in the private recon note
//! `re-2-3-19-list-ids-2026-12-05.md` (live probe runs 4 to 12 on 0.1.0.2208).
//!
//! # The rail
//!
//! A detour on the `to_vec` the rail's sync makes of the shared rail items
//! ([`crate::hooks::found::RailItemsClone`], `(out, ptr, len)`): it calls the original with a
//! reordered byte copy of the items instead, so the rows are built in that order. The shared
//! items are never written. The sync is that function's only caller.
//!
//! The rail builds its rows from the client's first frames and not again until its data changes,
//! while the worker's hooks go in about a second later (seen live). So in an in-process launch,
//! with PinDMs or BetterFolders on in the config, both detours are placed from `DllMain`
//! ([`early_install`]) and pass the client's answer through until the worker checks the build's
//! signatures and turns them on ([`enable`]). Through the proxy they are placed by the worker and
//! the rail's order shows from its next change. Dragging a server while the rail is reordered
//! may save the order as shown to the account (seen live), so BetterFolders is off by default
//! and its description says so. Since P.5 the plugin also gives the client its settings with
//! the folders first and puts the account's own mix back into the settings PATCH
//! (`phoecord_plugins::better_folders`), so this reorder finds nothing to move; the warning
//! stays until that is checked live (2.5.1).
//!
//! # The DM list
//!
//! A detour on the function that returns the DM list's channel ids
//! ([`crate::hooks::found::DmListIds`], `(state, cx) -> &[u64]`, returned in `rax:rdx`): it calls
//! the original and returns a reordered copy, kept alive in a [`DmCache`]. Every row reads its id
//! from that slice by index, so the rows follow it. An exit stub in module assembly, with its own
//! unwind info, carries the 16-byte return, which a Rust function cannot declare.
//!
//! # The pin, or the categories
//!
//! On the view-render wrap of `DmRowView` ([`crate::found::View::DmRow`]): a pinned DM's row gets
//! a pin glyph pinned at its right. The row is pinned when a pinned channel id is among the
//! words of its state ([`crate::ui::lists::DM_ROW_STATE`]); its element is at [`DM_ELEMENT`].
//!
//! With PinDMs' `categoryHeaders` on (the default), the glyph gives way to Vencord's sections:
//! the first listed DM of each category gets the category's header above it
//! ([`crate::ui::lists::dm_header`], [`Composed::above`]), and the DMs of a collapsed category are
//! left out ([`Composed::hide`]: the row's root keeps no child, so it takes no height in a list
//! that lays its rows out by their content). A click on a header (keys from [`DM_HEADER_KEYS`])
//! collapses or opens the category, or opens its dialog: applied to the shared pins at once and
//! sent to the plugin as the user-menu entry it stands for ([`route_headers`]), then the row is
//! drawn again. **Not seen on a running Phoenix** (2.5.1): whether the DM list lays its rows out
//! by their content (GPUI's `list`) or gives every row the first one's height (`uniform_list`)
//! is not known; in the second case the setting turns the headers off.
//!
//! Each detour catches a panic and then leaves the client's own answer. Checked live on
//! 0.1.0.2208 (in-process, test account): the rail's folders first from the first frame, "Pin
//! DM" from a DM row's menu, pinned DMs first with the pin. The element offset of the DM row
//! (static) holds: the pin is drawn there.

use crate::found::View;
use crate::hooks::abi::Memory;
use crate::hooks::element::{Builders, Composed, Placement};
use crate::hooks::kit_draw::KitDraw;
use crate::hooks::view_wrap::{RenderCall, ViewHook, ViewHooks};
use crate::ui::kit::{Node, Size, Tone};
use crate::ui::lists::{
    DM_ROW_CHANNEL, DM_ROW_STATE, KEY_EDIT, KEY_TOGGLE, On, dm_chip, dm_header, dm_mark,
    header_click,
};
use phoecord_plugins::pin_dms::{MENU_COLLAPSE, MENU_EDIT, MENU_EXPAND, Pins};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// The click keys of PinDMs' category headers: a base of their own.
pub const DM_HEADER_KEYS: usize = crate::hooks::click::ROUTED_KEYS + (11 << 20);

/// The entity whose render drew a pinned DM's row last, 0 before the first: what a header click
/// asks to draw again.
static DM_ROW: AtomicU64 = AtomicU64::new(0);

/// The entities of the pinned DM rows drawn so far (a few dozen at most): what a change of the
/// categories asks to draw again, since a row is only rendered when something marks it dirty.
static DM_ROWS: std::sync::Mutex<Vec<u64>> = std::sync::Mutex::new(Vec::new());
/// The pins' version the rows were last asked to draw again for.
static REPAINTED: AtomicU64 = AtomicU64::new(0);
const MAX_ROWS: usize = 256;

/// How long after a click on a dialog or a header the store is re-read fast ([`FAST_EVERY`]).
const FAST_FOR: std::time::Duration = std::time::Duration::from_secs(4);
/// How often the store is re-read while a click's change may be on its way, and otherwise.
pub const FAST_EVERY: std::time::Duration = std::time::Duration::from_millis(100);
pub const SLOW_EVERY: std::time::Duration = std::time::Duration::from_secs(1);
/// When the fast re-reads end, in [`std::time::Instant`] terms since [`started`]; 0 for none.
static FAST_UNTIL_MS: AtomicU64 = AtomicU64::new(0);

fn started() -> std::time::Instant {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    *START.get_or_init(std::time::Instant::now)
}

/// A click that may change PinDMs' categories on the plugin's side (a dialog's Delete or Save, a
/// header's ✎): the loader re-reads the plugin's store every 100 ms for a few seconds instead of
/// every second, so its copy follows at once (a deleted category's DMs came back 5 to 10 s late
/// in a collapsed list, seen live 2026-12-11).
pub fn expect_change() {
    let until = started().elapsed() + FAST_FOR;
    FAST_UNTIL_MS.fetch_max(until.as_millis() as u64, Ordering::AcqRel);
}

/// How long the store's reader sleeps before the next read.
pub fn read_every() -> std::time::Duration {
    if (started().elapsed().as_millis() as u64) < FAST_UNTIL_MS.load(Ordering::Acquire) {
        FAST_EVERY
    } else {
        SLOW_EVERY
    }
}

fn remember_row(entity: u64) {
    let mut rows = DM_ROWS.lock().unwrap_or_else(|e| e.into_inner());
    if !rows.contains(&entity) && rows.len() < MAX_ROWS {
        rows.push(entity);
    }
}

/// Marks the DM rows dirty when PinDMs' categories changed since the last time (a dialog's Save
/// is applied by the plugin on its own thread, after the click): without it the list shows the
/// old names until something else repaints it. `true` when it asked.
///
/// # Safety
/// On the client's UI thread with its own `app`, outside a draw.
pub unsafe fn repaint_if_changed(app: usize) -> bool {
    let version = phoecord_plugins::pin_dms::shared_pins().version();
    if REPAINTED.swap(version, Ordering::AcqRel) == version {
        return false;
    }
    // Taken: a row that is still pinned when it draws again registers itself again.
    let rows: Vec<u64> = std::mem::take(&mut *DM_ROWS.lock().unwrap_or_else(|e| e.into_inner()));
    for entity in rows {
        // SAFETY: the caller's contract; ids the client gave PhoeCord's renders.
        unsafe { crate::hooks::frames::notify(app, entity) };
    }
    true
}

/// Where the element sits in what `DmRowView`'s render leaves in `out`: `+0x40`, as for the
/// member row (`hooks::member_row::MEMBER_ELEMENT`, live) and the root view. All three renders
/// end in the same call (`0x6427030` on 0.1.0.2208, static) that builds `out`.
pub const DM_ELEMENT: usize = 0x40;

/// At the row's right, clear of the close button the client shows on hover.
const AT: Placement = Placement {
    top: 2.0,
    right: 28.0,
    from_bottom: false,
    from_left: false,
};

/// The DM row's channel id at 0.1.0.2208's offset, if it reads.
pub fn dm_row_channel(mem: &dyn Memory, state: usize) -> Option<u64> {
    let at = state.checked_add(DM_ROW_CHANNEL)?;
    mem.word(at).map(|w| w as u64).filter(|&id| id != 0)
}

/// The pinned channel id the DM row's state holds, if any.
pub fn pinned_row(mem: &dyn Memory, state: usize, pinned: &[u64]) -> Option<u64> {
    if pinned.is_empty() {
        return None;
    }
    (0..DM_ROW_STATE)
        .step_by(8)
        .filter_map(|off| mem.word(state.checked_add(off)?))
        .map(|w| w as u64)
        .find(|id| *id != 0 && pinned.contains(id))
}

/// PinDMs' pin, or its category sections, on a DM row.
pub struct DmPinHook<M> {
    memory: M,
    builders: Builders,
    pins: Arc<Pins>,
    on: On,
    /// Draw the categories' headers and collapse them (PinDMs' `categoryHeaders`, at start).
    headers: bool,
}

impl<M: Memory + Send + Sync + 'static> DmPinHook<M> {
    /// # Safety
    /// `builders` must be the client's own functions (or stand-ins with their effects), and the
    /// hook's `after` may run only right after `DmRowView`'s render, on the thread that drew it,
    /// with the [`RenderCall`] of that render.
    pub unsafe fn new(
        memory: M,
        builders: Builders,
        pins: Arc<Pins>,
        on: On,
        headers: bool,
    ) -> Self {
        DmPinHook {
            memory,
            builders,
            pins,
            on,
            headers,
        }
    }

    /// The category's header above the row, the row left out when its category is collapsed.
    fn section(&self, call: &RenderCall, channel: u64) {
        let Some(row) = self.pins.row(channel) else {
            return;
        };
        if let Some(entity) = crate::hooks::frames::entity_of(&self.memory, call.cx) {
            DM_ROW.store(entity, Ordering::Release);
            remember_row(entity);
        }
        if row.header.is_none() && !row.hidden {
            return;
        }
        let kit = KitDraw {
            builders: &self.builders,
            key_base: DM_HEADER_KEYS,
        };
        // A DM row has a fixed height: a header line above an open category's first DM pushed
        // its content onto the next row (seen live, 2026-12-11). So an open category's header
        // is a chip pinned over the right of the row, which moves nothing; a collapsed one
        // replaces its (hidden) first row with the header line.
        let chip = row.header.as_ref().filter(|_| !row.hidden);
        let line = row.header.as_ref().filter(|_| row.hidden);
        let node = match (chip, line) {
            (Some(h), _) => Some(dm_chip(row.index, h)),
            (_, Some(h)) => Some(dm_header(row.index, h)),
            _ => None,
        };
        // SAFETY: what `new` requires of the builders and of when this runs.
        let header = node.and_then(|n| unsafe { kit.draw(&n) });
        // A header that could not be drawn keeps its DMs shown: nothing is hidden without one.
        if row.header.is_some() && header.is_none() {
            return;
        }
        let made: Vec<_> = header.into_iter().collect();
        let composed = if chip.is_some() {
            Composed {
                pinned: Some((&made, AT)),
                ..Composed::default()
            }
        } else {
            Composed {
                above: &made,
                hide: row.hidden,
                ..Composed::default()
            }
        };
        let Some(out) = call.out.checked_add(DM_ELEMENT) else {
            return;
        };
        // SAFETY: as above. A refusal leaves the row as the client drew it.
        let _ = unsafe { self.builders.compose(&self.memory, out, &composed) };
    }
}

impl<M: Memory + Send + Sync + 'static> ViewHook for DmPinHook<M> {
    fn after(&self, call: &RenderCall) {
        let pinned = self.pins.pinned();
        let Some(channel) = pinned_row(&self.memory, call.state, &pinned) else {
            return;
        };
        if self.headers && self.on.pin_dms {
            return self.section(call, channel);
        }
        let Some(glyph) = dm_mark(channel, &pinned, self.on) else {
            return;
        };
        let kit = KitDraw {
            builders: &self.builders,
            // Nothing here is clickable; keep it clear of the routed ranges.
            key_base: 0,
        };
        // SAFETY: what `new` requires of the builders and of when this runs.
        let Some(pinned) = (unsafe { kit.draw(&Node::text(glyph, Tone::Text, Size::Caption)) })
        else {
            return;
        };
        let children = [pinned];
        let composed = Composed {
            pinned: Some((&children, AT)),
            ..Composed::default()
        };
        let Some(out) = call.out.checked_add(DM_ELEMENT) else {
            return;
        };
        // SAFETY: as above. A refusal leaves the row as the client drew it.
        let _ = unsafe { self.builders.compose(&self.memory, out, &composed) };
    }
}

/// Registers the pin, or the category sections, on [`View::DmRow`].
///
/// # Safety
/// As [`DmPinHook::new`].
pub unsafe fn add<M: Memory + Send + Sync + 'static>(
    hooks: &mut ViewHooks,
    memory: M,
    builders: Builders,
    pins: Arc<Pins>,
    on: On,
    headers: bool,
) {
    // SAFETY: forwarded from the caller's contract.
    let hook = unsafe { DmPinHook::new(memory, builders, pins, on, headers) };
    hooks.add(View::DmRow, hook);
}

/// What a click on a category's header does: the user-menu entry it stands for and the channel
/// it names (the category's first listed DM); `None` for a category that is gone or empty.
pub fn header_action(pins: &Pins, key: usize) -> Option<(&'static str, u64)> {
    let (index, action) = header_click(key);
    let channel = pins.header_channel(index)?;
    let collapsed = pins.categories().get(index)?.collapsed;
    match action {
        KEY_TOGGLE if collapsed => Some((MENU_EXPAND, channel)),
        KEY_TOGGLE => Some((MENU_COLLAPSE, channel)),
        KEY_EDIT => Some((MENU_EDIT, channel)),
        _ => None,
    }
}

/// Routes the headers' clicks: each is applied to `pins` at once (collapse, open) and handed to
/// `send(entry, channel)`, which delivers it to the plugin as that user-menu entry of that
/// channel (on a thread of its own: never the UI thread); then the DM rows are drawn again.
/// `false` when the route could not be made.
pub fn route_headers(
    pins: Arc<Pins>,
    send: impl Fn(&'static str, u64) + Send + Sync + 'static,
) -> bool {
    crate::hooks::click::route(DM_HEADER_KEYS, move |key, app| {
        let Some((entry, channel)) = header_action(&pins, key) else {
            return;
        };
        pins.click_now(entry, 0, None, Some(channel));
        expect_change();
        send(entry, channel);
        if entry == MENU_EDIT {
            // The plugin opens its dialog on another thread: watch the next frames for it.
            let window = crate::hooks::click::last_context().map_or(0, |(w, _)| w);
            // SAFETY: a click handler runs on the client's UI thread, outside a draw, with the
            // window the client passed it.
            unsafe { crate::hooks::modal::watch(window) };
        }
        // SAFETY: as below, a click handler on the UI thread with the client's app.
        if unsafe { repaint_if_changed(app) } {
            return;
        }
        let entity = DM_ROW.load(Ordering::Acquire);
        if entity != 0 {
            // SAFETY: a click handler runs on the client's UI thread with its own app, outside a
            // draw; the id is one the client gave a render.
            unsafe { crate::hooks::frames::notify(app, entity) };
        }
    })
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub use install::{
    early_dm, early_install, early_rail, early_status, enable, prepare_dm_order,
    prepare_rail_order, same_as_placed, settle,
};

#[cfg(all(windows, target_arch = "x86_64"))]
mod install {
    use crate::found::{DM_LIST_IDS, RAIL_ITEMS_CLONE};
    use crate::hook::{HookError, HookSet};
    use crate::hooks::early;
    use crate::signatures::Signature;
    use crate::ui::lists::{DmCache, MAX_ENTRIES, On, RAIL_ITEM, dm_order, rail_order};
    use phoecord_plugins::pin_dms::shared_pins;
    use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
    use std::sync::{Mutex, OnceLock, PoisonError};

    /// Windows x64: the rail items' `to_vec`, `(out, ptr, len) -> out`.
    type CloneFn = unsafe extern "C-unwind" fn(usize, usize, usize) -> usize;

    /// The relocated originals, set before the hook set is installed.
    static RAIL_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
    static DM_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
    /// Which lists are reordered ([`On`] as bits: 1 PinDMs, 2 BetterFolders). Until the worker
    /// sets it, both detours pass the client's answer through.
    static ON: AtomicU8 = AtomicU8::new(0);
    static DM_CACHE: Mutex<Option<DmCache>> = Mutex::new(None);
    /// Which detours went in from `DllMain`, and the signature each was placed by.
    static EARLY_RAIL: AtomicBool = AtomicBool::new(false);
    static EARLY_DM: AtomicBool = AtomicBool::new(false);
    /// What each early detour was placed by, as [`early::placed_by`] gives it.
    static PLACED: OnceLock<Vec<(&'static str, early::Placed)>> = OnceLock::new();
    static STATUS: OnceLock<String> = OnceLock::new();

    fn on() -> On {
        let bits = ON.load(Ordering::Relaxed);
        On {
            pin_dms: bits & 1 != 0,
            better_folders: bits & 2 != 0,
        }
    }

    /// Whether the worker has set [`ON`] through [`enable`] after checking the build.
    static CONFIRMED: AtomicBool = AtomicBool::new(false);

    pub(super) fn set_on(on: On) {
        let bits = u8::from(on.pin_dms) | (u8::from(on.better_folders) << 1);
        ON.store(bits, Ordering::Relaxed);
    }

    /// Sets which lists are reordered, exactly, once the worker has checked where the detours
    /// are: it confirms the ones the early install turned on or turns one off (its signature is
    /// not this build's).
    pub fn enable(on: On) {
        set_on(on);
        CONFIRMED.store(true, Ordering::Release);
    }

    /// Called when the worker is done, whichever way it went: an early order the worker never
    /// confirmed (an unknown build, a client it could not read, a failed install, a panic) is
    /// turned off. Returns whether it turned one off.
    pub fn settle() -> bool {
        if CONFIRMED.load(Ordering::Acquire) || ON.load(Ordering::Relaxed) == 0 {
            return false;
        }
        set_on(On::default());
        true
    }

    /// Places both detours from `DllMain` in an in-process launch and turns on the lists the
    /// config asks for at once: the rail builds its rows from the client's first frames, seconds
    /// before the worker has read anything (seen live), and does not build them again until its
    /// data changes. The worker then confirms each with the hashed build's table ([`enable`]).
    /// Never panics out; what it did is kept for [`early_status`].
    pub fn early_install() {
        let in_process = crate::choice::Launched::from_env()
            .is_some_and(|l| l.mode == crate::choice::Mode::InProcess);
        if !in_process {
            return;
        }
        let on = std::panic::catch_unwind(config_on).unwrap_or_default();
        if !on.pin_dms && !on.better_folders {
            return;
        }
        let line = match std::panic::catch_unwind(try_early) {
            Ok(Ok(placed)) => {
                // Not confirmed yet: [`settle`] turns it off if the worker never does.
                set_on(On {
                    pin_dms: on.pin_dms && early_dm(),
                    better_folders: on.better_folders && early_rail(),
                });
                format!("lists: {placed} placed and on before the client started")
            }
            Ok(Err(e)) => format!("lists: not placed early ({e})"),
            Err(_) => "lists: not placed early (the install panicked)".into(),
        };
        let _ = STATUS.set(line);
    }

    /// Which list plugins the config turns on, read under the loader lock: the path from the
    /// environment only (`PHOECORD_CONFIG`, else `%APPDATA%\phoecord\config.toml`, which is where
    /// `Paths::resolve` puts it on Windows), so no shell call; a plain file read and a parse.
    fn config_on() -> On {
        let path = std::env::var_os("PHOECORD_CONFIG")
            .map(std::path::PathBuf::from)
            .or_else(|| {
                std::env::var_os("APPDATA").map(|d| {
                    std::path::PathBuf::from(d)
                        .join("phoecord")
                        .join("config.toml")
                })
            });
        let Some(config) = path.and_then(|p| phoecord_transport::config::Config::load(&p).ok())
        else {
            return On::default();
        };
        On {
            pin_dms: config.is_enabled("pin_dms"),
            better_folders: config.is_enabled("better_folders"),
        }
    }

    fn try_early() -> Result<String, String> {
        early::with_scan(|base, scan| {
            let mut set = crate::hook::global()
                .lock()
                .map_err(|_| "the hook set is poisoned")?;
            // Whatever goes wrong below, the set is left as it was: a hook prepared here and not
            // installed would be prepared again by the worker on the same target.
            let before = set.len();
            let result = place_early(&mut set, base, scan);
            if let Err(e) = &result
                && let Err(undo) = set.roll_back(before)
            {
                return Err(format!("{e}; and not rolled back ({undo})"));
            }
            result
        })
    }

    fn place_early(
        set: &mut HookSet,
        base: usize,
        scan: &crate::hooks::found::Scan<'_>,
    ) -> Result<String, String> {
        let mut placed = Vec::new();
        let mut names = Vec::new();
        if let Ok(found) = scan.rail_items_clone() {
            // SAFETY: the unique match of the `rail_items_clone` locator in this image, the
            // entry of that `to_vec` (pushes, `sub rsp`, `lea rbp`: no RIP-relative operand).
            unsafe { prepare_rail_order(set, base + found.rva as usize) }
                .map_err(|e| e.to_string())?;
            placed.extend(early::placed_by(scan, RAIL_ITEMS_CLONE).map(|p| (RAIL_ITEMS_CLONE, p)));
            names.push("rail");
        }
        if let Ok(found) = scan.dm_list_ids() {
            // SAFETY: the unique match of the `dm_list_ids` locator in this image, the entry
            // of that function (`sub rsp`, `add rcx`, then a call: relocatable).
            unsafe { prepare_dm_order(set, base + found.rva as usize) }
                .map_err(|e| e.to_string())?;
            placed.extend(early::placed_by(scan, DM_LIST_IDS).map(|p| (DM_LIST_IDS, p)));
            names.push("DM list");
        }
        if names.is_empty() {
            return Err("neither locator matched".into());
        }
        set.install_all().map_err(|e| e.to_string())?;
        EARLY_RAIL.store(names.contains(&"rail"), Ordering::Release);
        EARLY_DM.store(names.contains(&"DM list"), Ordering::Release);
        let _ = PLACED.set(placed);
        Ok(names.join(" and "))
    }

    /// Whether the rail's detour went in from `DllMain`.
    pub fn early_rail() -> bool {
        EARLY_RAIL.load(Ordering::Acquire)
    }

    /// Whether the DM list's detour went in from `DllMain`.
    pub fn early_dm() -> bool {
        EARLY_DM.load(Ordering::Acquire)
    }

    /// What [`early_install`] did.
    pub fn early_status() -> Option<&'static str> {
        STATUS.get().map(String::as_str)
    }

    /// Whether the worker's view of the hashed build (its table and structural results) places
    /// `name` where the early detour went. Compared, not rescanned: the jump changed the first
    /// bytes.
    pub fn same_as_placed(
        sigs: &[Signature],
        structural: Option<&crate::structural::Structural>,
        name: &str,
    ) -> bool {
        let placed = PLACED
            .get()
            .and_then(|p| p.iter().find(|(n, _)| *n == name).map(|(_, p)| p));
        early::same_placement(sigs, structural, name, placed)
    }

    /// Prepares the rail's detour over the items' `to_vec` at `target`; it passes through until
    /// [`enable`].
    ///
    /// # Safety
    /// `target` must be the entry of that `to_vec`, located by its signature, with enough
    /// relocatable bytes at its start.
    pub unsafe fn prepare_rail_order(set: &mut HookSet, target: usize) -> Result<(), HookError> {
        // SAFETY: forwarded from the caller's contract; `rail_clone` has the signature and ABI of
        // the function it covers and passes `out` and a slice of the same items on.
        let hook = unsafe { set.add(target as *const (), rail_clone as CloneFn as *const ()) }?;
        RAIL_ORIGINAL.store(hook.original() as usize, Ordering::Release);
        Ok(())
    }

    /// Prepares the DM list's detour over the ids function at `target`; it passes through until
    /// [`enable`].
    ///
    /// # Safety
    /// `target` must be the entry of that function, located by its signature, with enough
    /// relocatable bytes at its start.
    pub unsafe fn prepare_dm_order(set: &mut HookSet, target: usize) -> Result<(), HookError> {
        // SAFETY: forwarded from the caller's contract; `phoecord_dm_ids_exit` calls the original
        // with the registers it was entered with and returns its 16 bytes, maybe replaced.
        let hook = unsafe { set.add(target as *const (), phoecord_dm_ids_exit as *const ()) }?;
        DM_ORIGINAL.store(hook.original() as usize, Ordering::Release);
        Ok(())
    }

    unsafe extern "C-unwind" fn rail_clone(out: usize, ptr: usize, len: usize) -> usize {
        let copy = if on().better_folders && ptr != 0 && len <= MAX_ENTRIES {
            std::panic::catch_unwind(|| {
                // SAFETY: the client's slice of `len` rail items, alive for this call.
                let items =
                    unsafe { std::slice::from_raw_parts(ptr as *const u8, len * RAIL_ITEM) };
                rail_order(items, on())
            })
            .ok()
            .flatten()
        } else {
            None
        };
        let src = copy.as_ref().map_or(ptr, |c| c.as_ptr() as usize);
        // SAFETY: the trampoline stored before install. `src` is the client's items or a byte
        // copy of the same `len` items, which the clone reads only (bumping each server's `Arc`
        // and copying each folder) and which lives until this returns.
        unsafe {
            let original: CloneFn = std::mem::transmute(RAIL_ORIGINAL.load(Ordering::Acquire));
            original(out, src, len)
        }
    }

    // `phoecord_dm_ids_exit`: calls the original with the registers it was entered with, then
    // lets [`on_dm_ids`] replace the returned `(rax, rdx)` pair. Written as module assembly, not
    // a naked function, so it carries its own unwind info (`.seh_*`): a panic or exception that
    // unwinds through it from the client's original reads its frame right.
    std::arch::global_asm!(
        ".pushsection .text",
        ".p2align 4",
        ".globl phoecord_dm_ids_exit",
        ".def phoecord_dm_ids_exit; .scl 2; .type 32; .endef",
        "phoecord_dm_ids_exit:",
        ".seh_proc phoecord_dm_ids_exit",
        // Entry: rsp = 8 mod 16. 0x38 keeps the calls aligned, with 0x20 of shadow space and the
        // pair at +0x20.
        "sub rsp, 0x38",
        ".seh_stackalloc 0x38",
        ".seh_endprologue",
        "call qword ptr [rip + {original}]",
        "mov qword ptr [rsp + 0x20], rax",
        "mov qword ptr [rsp + 0x28], rdx",
        "lea rcx, [rsp + 0x20]",
        "call {hook}",
        "mov rax, qword ptr [rsp + 0x20]",
        "mov rdx, qword ptr [rsp + 0x28]",
        "add rsp, 0x38",
        "ret",
        ".seh_endproc",
        ".popsection",
        hook = sym on_dm_ids,
        original = sym DM_ORIGINAL,
    );

    // SAFETY: the symbol is defined by the module assembly above, with this (empty) signature as
    // its entry; it is only ever used as a detour address, never called from Rust.
    unsafe extern "C" {
        fn phoecord_dm_ids_exit();
    }

    extern "C" fn on_dm_ids(pair: *mut [usize; 2]) {
        let _ = std::panic::catch_unwind(|| {
            // SAFETY: `pair` is the 16 bytes the naked exit saved on its own stack.
            let [ptr, len] = unsafe { *pair };
            let on = on();
            if !on.pin_dms || ptr == 0 || len == 0 || len > MAX_ENTRIES {
                return;
            }
            // SAFETY: the client's own slice of `len` ids, alive while this call returns.
            let ids = unsafe { std::slice::from_raw_parts(ptr as *const u64, len) };
            let pins = shared_pins();
            let mut cache = DM_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
            let cache = cache.get_or_insert_with(DmCache::default);
            let pinned = pins.pinned();
            let reorder = |ids: &[u64]| {
                // Which pinned DMs the list holds: a category's header goes above the first.
                pins.note_listed(ids);
                dm_order(ids, &pinned, on)
            };
            if let Some(out) = cache.answer(ids, pins.version(), reorder) {
                // SAFETY: as above. The copy has the same ids and lives in the cache.
                unsafe { *pair = [out.as_ptr() as usize, out.len()] };
            }
        });
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        std::arch::global_asm!(
            ".pushsection .text",
            ".globl phoecord_test_pair",
            "phoecord_test_pair:",
            "mov rax, 0x1111",
            "mov rdx, 0x2222",
            "ret",
            ".popsection",
        );
        // SAFETY: defined by the module assembly above; only its address is used.
        unsafe extern "C" {
            fn phoecord_test_pair();
        }

        /// 2.4.25: the exit stub has unwind info, and passes the original's `(rax, rdx)` through
        /// while the DM order is off.
        #[test]
        fn the_dm_exit_stub_unwinds_and_returns_the_pair() {
            use windows_sys::Win32::System::Diagnostics::Debug::RtlLookupFunctionEntry;
            let stub = phoecord_dm_ids_exit as *const () as usize;
            let mut base = 0u64;
            // SAFETY: a lookup in this process's own function tables; no history table.
            let entry =
                unsafe { RtlLookupFunctionEntry(stub as u64 + 4, &mut base, std::ptr::null_mut()) };
            assert!(!entry.is_null(), "the stub has a runtime function entry");

            DM_ORIGINAL.store(phoecord_test_pair as *const () as usize, Ordering::Release);
            let (rax, rdx): (usize, usize);
            // SAFETY: the stub calls `phoecord_test_pair` (two register moves) and `on_dm_ids`,
            // which leaves the pair alone while `ON` is 0; it follows the C ABI.
            unsafe {
                std::arch::asm!(
                    "call {stub}",
                    stub = in(reg) stub,
                    out("rax") rax,
                    out("rdx") rdx,
                    clobber_abi("C"),
                );
            }
            assert_eq!((rax, rdx), (0x1111, 0x2222));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::element::stand_in;
    use std::collections::HashMap;

    const STATE: usize = 0x4000;
    const ORIGINAL: [u64; 4] = [0x11, 0x22, 0x33, 0];
    const WORDS: usize = DM_ELEMENT / 8;
    const PINS: On = On {
        pin_dms: true,
        better_folders: false,
    };

    #[derive(Default)]
    struct Words(HashMap<usize, u64>);
    impl Memory for Words {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            buf.chunks_mut(8).enumerate().all(|(i, chunk)| {
                self.0.get(&(addr + i * 8)).is_some_and(|w| {
                    chunk.copy_from_slice(&w.to_le_bytes()[..chunk.len()]);
                    true
                })
            })
        }
    }

    /// Pins channel 30 through the plugin into a new category, as a click in the menu does.
    fn pins() -> Arc<Pins> {
        use phoecord_core::{Event, Plugin, UiEvent};
        let pins = Arc::new(Pins::default());
        let plugin = phoecord_plugins::pin_dms::PinDms::with_model(pins.clone());
        let mut host = Host;
        plugin.on_event(
            &mut host,
            Event::Ui(UiEvent::UserMenuAction {
                entry: "pin_dm_new",
                user_id: 1,
                guild_id: None,
                channel_id: Some(30),
            }),
        );
        assert_eq!(pins.pinned(), [30]);
        pins
    }

    /// The least host the plugin's click needs.
    struct Host;
    impl phoecord_core::Host for Host {
        fn setting(&self, _: &str) -> Option<phoecord_core::Val> {
            None
        }
        fn kv_get(&self, _: &str) -> Option<phoecord_core::Val> {
            None
        }
        fn kv_set(&mut self, _: &str, _: phoecord_core::Val) {}
        fn self_id(&self) -> Option<u64> {
            None
        }
        fn notify(&mut self, _: &str, _: &str) {}
        fn log(&mut self, _: &str) {}
        fn emit_send(&mut self, _: i64, _: phoecord_core::Val) {}
        fn guild_emojis(&self, _: u64) -> Vec<u64> {
            Vec::new()
        }
        fn channel_guild(&self, _: u64) -> Option<u64> {
            None
        }
    }

    fn run(on: On, channel: u64) -> ([u64; 4], Vec<String>) {
        run_with(on, channel, false, pins())
    }

    fn run_with(on: On, channel: u64, headers: bool, pins: Arc<Pins>) -> ([u64; 4], Vec<String>) {
        let mut out = [0u64; WORDS + 4];
        out[WORDS..].copy_from_slice(&ORIGINAL);
        let at = (&raw mut out) as usize;
        let mut words = Words::default();
        words.0.insert(STATE + 0x60, channel);
        for (i, w) in out.into_iter().enumerate() {
            words.0.insert(at + i * 8, w);
        }
        stand_in::take();
        // SAFETY: the stand-in builders over buffers of this test.
        let hook = unsafe { DmPinHook::new(words, stand_in::BUILDERS, pins, on, headers) };
        hook.after(&RenderCall {
            view: View::DmRow,
            out: at,
            state: STATE,
            window: 0,
            cx: 0,
        });
        assert_eq!(
            out[..WORDS],
            [0u64; WORDS],
            "the words before the element stay"
        );
        let glyphs = stand_in::take()
            .into_iter()
            .filter_map(|c| match c {
                stand_in::Call::Text { text, .. } => Some(text),
                _ => None,
            })
            .collect();
        (out[WORDS..].try_into().unwrap(), glyphs)
    }

    #[test]
    fn a_click_speeds_up_the_stores_re_reads_for_a_while() {
        assert_eq!(read_every(), SLOW_EVERY);
        expect_change();
        assert_eq!(read_every(), FAST_EVERY);
    }

    #[test]
    fn it_registers_on_the_dm_row_only() {
        let mut hooks = ViewHooks::new();
        // SAFETY: stand-in builders, nothing runs the hook.
        unsafe {
            add(
                &mut hooks,
                Words::default(),
                stand_in::BUILDERS,
                pins(),
                PINS,
                true,
            )
        };
        assert_eq!(hooks.views(), [View::DmRow]);
    }

    #[test]
    fn a_pinned_dm_gets_the_pin() {
        let (out, glyphs) = run(PINS, 30);
        assert_ne!(out, ORIGINAL, "the row was composed");
        assert_eq!(glyphs, ["📌"]);
    }

    #[test]
    fn other_dms_and_the_plugin_off_leave_the_row() {
        for (on, channel) in [(PINS, 31), (PINS, 0), (On::default(), 30)] {
            let (out, glyphs) = run(on, channel);
            assert_eq!(out, ORIGINAL);
            assert!(glyphs.is_empty());
        }
    }

    #[test]
    fn a_categorys_first_dm_gets_its_header_and_a_collapsed_ones_rows_go() {
        let pins = pins();
        pins.click_now("pin_dm_to_0", 0, None, Some(31));
        let (out, texts) = run_with(PINS, 30, true, pins.clone());
        assert_ne!(out, ORIGINAL, "the row was composed");
        // The test host answers a string with its key; the chip cuts a long name.
        assert_eq!(texts, ["pin-dms-categ\u{2026}", "\u{25be}", "\u{270e}"]);
        // The second DM of the category: no header, nothing to do while it is open.
        let (out, texts) = run_with(PINS, 31, true, pins.clone());
        assert_eq!((out, texts.len()), (ORIGINAL, 0));
        // A click on the header collapses it: the first row keeps the header, the second goes.
        assert_eq!(header_action(&pins, KEY_TOGGLE), Some((MENU_COLLAPSE, 30)));
        assert_eq!(header_action(&pins, KEY_EDIT), Some((MENU_EDIT, 30)));
        assert!(pins.click_now(MENU_COLLAPSE, 0, None, Some(30)));
        assert_eq!(header_action(&pins, KEY_TOGGLE), Some((MENU_EXPAND, 30)));
        let (_, texts) = run_with(PINS, 30, true, pins.clone());
        assert_eq!(texts[1], "\u{25b8}");
        let (out, texts) = run_with(PINS, 31, true, pins.clone());
        assert_ne!(out, ORIGINAL, "left out");
        assert!(texts.is_empty());
        assert_eq!(
            header_action(&pins, 2 * crate::ui::lists::HEADER_KEYS),
            None
        );
    }

    /// 2.4.25: an order the early install turned on stays on only once the worker confirmed it.
    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn an_early_order_the_worker_never_confirmed_is_turned_off() {
        use super::install::{enable, set_on, settle};
        set_on(PINS);
        assert!(settle(), "not confirmed: turned off");
        assert!(!settle(), "already off");
        enable(PINS);
        assert!(!settle(), "confirmed: kept");
        enable(On::default());
    }
}
