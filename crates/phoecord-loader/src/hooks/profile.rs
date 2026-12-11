//! The profile surface on the running Phoenix (task 2.3.14): the [`ProfileClient`] of
//! [`crate::ui::profile::ProfileHook`].
//!
//! * **Whose profile:** the view keeps the viewed user's id at [`USER_ID_OFFSET`]. A read that
//!   fails turns the surface off for the rest of the run; a value that is no snowflake leaves
//!   that one view without the sections (said once), and the others are still drawn. Checked
//!   live on the profile panel beside a DM (the owner, 2026-11-29) and on the member popout
//!   (ken, 2026-12-04); the full-profile modal was not checked.
//! * **The facts:** what [`Seen`] kept of the client's own profile answers (linked accounts and
//!   the server asked for) and what the plugins' [`Models`] know (platforms, picture links,
//!   permissions), so only an in-process launch has any.
//! * **Drawing:** a text element for each of the sections' [`lines`], through the shared
//!   [`Builders::append`]; strings are kept by [`intern`]. Unstyled, and nothing is clickable.
//!   With the UI kit (2.4.9) the sections are styled and their buttons clickable; in an
//!   in-process launch PermissionsViewer's roles button and ViewIcons' picture buttons run the
//!   plugins' user menu entries ([`KitShared::set_menu`], 2.4.16), so their windows open.
//!
//! * **Where:** the popout and the panel beside a DM are built, inside `ProfileView`'s render, as
//!   `div`s that are then turned into elements. [`install_card`] redirects those two calls, and
//!   the sections are pushed into the frame just before. Without it they follow the whole view,
//!   which on a popout is outside the popout (seen live on 0.1.0.2498).
//!   A frame is still outside the card, so the sections are first offered to the card's body
//!   (`profile-body`). The render appends the card's footer (the "View Full Profile" button, the
//!   message box) to that `div` with one call, `(out, body, footer)`, which is redirected too,
//!   and the sections go in before the footer. Found by [`footer_call`]: the last child push
//!   before the call to the preview's body.

// The card redirect (`install_card`) is Windows x64 only; its helpers stay for the tests.
#![cfg_attr(
    not(all(windows, target_arch = "x86_64")),
    allow(dead_code, unused_imports)
)]

use crate::found::View;
use crate::hooks::abi::Memory;
#[cfg(all(windows, target_arch = "x86_64"))]
use crate::hooks::context_menu::redirect_call;
#[cfg(all(windows, target_arch = "x86_64"))]
use crate::hooks::detour::ProcessMemory;
use crate::hooks::element::{Builders, Child, ElementError, Two, intern};
use crate::hooks::guard::LogFn;
use crate::hooks::view_wrap::{RenderCall, ViewHook, ViewHooks};
use crate::log::Logger;
use crate::ui::kit::{Axis, Node, Surface};
use crate::ui::profile::{Facts, Models, ProfileClient, ProfileHook, Section, Seen, lines};
use crate::ui::profile_ui::{self, ProfileAction, ProfileState};
use phoecord_i18n::{Args, Localizer};
use phoecord_transport::config::Config;
use phoecord_transport::menu::MenuClick;
use std::cell::Cell;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Offset in `ProfileView` (render's `self`, [`RenderCall::state`]) of the viewed user's id, a
/// `u64`. Phoenix 0.1.0.2208: on the panel beside a DM the id is at `0x260` and four more
/// places, `0x1018` among them (private recon note `re-2-3-10-render-abi-2026-11-29.md`, "Live
/// read"); on the member popout only at `0x1018` (ken, 2026-12-04, equal to the client's "Copy
/// User ID"; `0x260` held no snowflake there, which had turned the surface off).
/// This is 0.1.0.2208's; the running build's is `view_layout::current().profile_user`
/// (`+0x10a0` on 0.1.0.2498, read live 2026-12-07).
pub const USER_ID_OFFSET: usize = 0x1018;

/// Whether `id` can be a user's id at `now_ms` (Unix milliseconds): its time is after the first
/// day of Discord's epoch and not in the future. Pointers and small numbers are neither.
pub fn is_snowflake(id: u64, now_ms: u64) -> bool {
    /// Discord's epoch, 2015-01-01, in Unix milliseconds.
    const EPOCH_MS: u64 = 1_420_070_400_000;
    const DAY_MS: u64 = 86_400_000;
    let age = id >> 22;
    age >= DAY_MS && EPOCH_MS + age <= now_ms.saturating_add(DAY_MS)
}

/// What the client's profile answers said, filled once the surface asked for it.
static SEEN: OnceLock<Arc<Mutex<Seen>>> = OnceLock::new();

/// The process's [`Seen`]; from the first call on, [`observe_response`] fills it.
pub fn seen() -> Arc<Mutex<Seen>> {
    SEEN.get_or_init(Arc::default).clone()
}

/// One REST answer on its way to the client. Without the profile surface nothing is kept.
pub fn observe_response(method: &str, url: &str, status: u16, body: &[u8]) {
    if let Some(seen) = SEEN.get() {
        seen.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .observe(method, url, status, body);
    }
}

/// Asks for the profile answer of a user and keeps it in [`seen`]: on the proxy transport the
/// client's answers go through the proxy, so the loader never sees them itself. Called on the UI
/// thread: it must hand the work to another thread.
pub type ProfileFetch = Box<dyn Fn(u64) + Send + Sync>;

/// How long one open profile goes on asking for its answer, and how often.
const ASK_FOR: Duration = Duration::from_secs(5);
const ASK_AGAIN: Duration = Duration::from_millis(500);
/// When a user whose answer never came is asked for again, and one whose answer is held is
/// refreshed: a profile left open is drawn over and over.
const RETRY_AFTER: Duration = Duration::from_secs(30);
const REFRESH_AFTER: Duration = Duration::from_secs(300);

/// When a user's answer was first and last asked for.
#[derive(Clone, Copy)]
struct Asked {
    first: Instant,
    last: Instant,
}

/// Whether a view of a user whose answer was asked for at `asked` goes on waiting for it (so
/// the view is drawn again), and whether to ask again now. A held answer is asked for again only
/// after [`REFRESH_AFTER`].
fn ask(asked: &mut Option<Asked>, now: Instant, known: bool) -> (bool, bool) {
    let stale = if known { REFRESH_AFTER } else { RETRY_AFTER };
    let a = match asked {
        Some(a) if now.duration_since(a.last) < stale => a,
        _ => {
            *asked = Some(Asked {
                first: now,
                last: now,
            });
            return (!known, true);
        }
    };
    let waiting = !known && now.duration_since(a.first) < ASK_FOR;
    let again = waiting && now.duration_since(a.last) >= ASK_AGAIN;
    if again {
        a.last = now;
    }
    (waiting, again)
}

thread_local! {
    /// The `ProfileView` render running on this thread whose frame is not made yet.
    static RENDERING: Cell<Option<RenderCall>> = const { Cell::new(None) };
}

/// What the redirected calls draw with and then call.
static CARD: OnceLock<Card> = OnceLock::new();

struct Card {
    /// The profile hook, given the frame as the render's `out`.
    hook: Box<dyn ViewHook>,
    /// The same, given the card's body.
    body: Box<dyn ViewHook>,
    /// The client's `into_any_element`, which the redirected calls were for.
    into_any: Two,
}

/// The string each frame is named by, next to the call that turns it into an element
/// (0.1.0.2498: `panel-frame` `0xd8` bytes before it, `popout-frame` `0x134`).
const FRAMES: [&[u8]; 2] = [b"panel-frame", b"popout-frame"];
/// How far before the call the frame's name is looked for.
const NAMED_WITHIN: usize = 0x200;
/// More call sites than this are not the frames'.
const MOST_SITES: usize = 4;

/// The call that appends the card's footer to its body: `fn(out, body, &footer) -> out`, the
/// footer an optional element.
type BodyEnd = unsafe extern "C-unwind" fn(usize, usize, usize) -> usize;

/// The client's footer-appending function, once its call is redirected.
static BODY: OnceLock<BodyEnd> = OnceLock::new();

/// How that function starts (0.1.0.2498): it pushes an optional child into `body + 0x40`, a
/// `Div`'s children. `push rbp, rsi; sub rsp, 0x58; lea rbp, [rsp+0x50]; mov [rbp], -2;
/// mov rsi, rcx; movups xmm0, [r8]; movups xmm1, [r8+0x10]; movaps [rbp-0x20], xmm1;
/// movaps [rbp-0x30], xmm0; mov [rbp-8], rdx; lea rcx, [rdx+0x40]; lea rdx, [rbp-0x30];
/// call`. Many calls in the client start so, which is why [`footer_call`] looks only in the
/// profile's render.
const CHILD_PUSH: [u8; 52] = [
    0x55, 0x56, 0x48, 0x83, 0xEC, 0x58, 0x48, 0x8D, 0x6C, 0x24, 0x50, 0x48, 0xC7, 0x45, 0x00, 0xFE,
    0xFF, 0xFF, 0xFF, 0x48, 0x89, 0xCE, 0x41, 0x0F, 0x10, 0x00, 0x41, 0x0F, 0x10, 0x48, 0x10, 0x0F,
    0x29, 0x4D, 0xE0, 0x0F, 0x29, 0x45, 0xD0, 0x48, 0x89, 0x55, 0xF8, 0x48, 0x8D, 0x4A, 0x40, 0x48,
    0x8D, 0x55, 0xD0, 0xE8,
];
/// The id of the card's body.
const BODY_NAME: &[u8] = b"profile-body";
/// The id of the body of a profile being previewed, which the function the render calls right
/// after the footer names.
const PREVIEW_NAME: &[u8] = b"preview-body";
/// How far into that function its name is looked for (0.1.0.2498: `0x25`).
const PREVIEW_WITHIN: usize = 0x80;
/// How far before a frame's call the body's name is looked for (0.1.0.2498: `0x2550`).
const BODY_WITHIN: usize = 0x4000;

/// The call that appends the card's footer: after the `lea` of [`BODY_NAME`] and before
/// `frame`, a frame's call, the last call to a function starting with [`CHILD_PUSH`] before the
/// first call to the preview's body. `code` starts at address `at`; `named`, `pushes` and
/// `previews` say what is at an address.
fn footer_call(
    code: &[u8],
    at: usize,
    frame: usize,
    named: &dyn Fn(usize, &[u8]) -> bool,
    pushes: &dyn Fn(usize) -> bool,
    previews: &dyn Fn(usize) -> bool,
) -> Option<usize> {
    let end = frame.checked_sub(at)?.min(code.len());
    let from = end.saturating_sub(BODY_WITHIN);
    let window = &code[from..end];
    let name = window.windows(7).enumerate().position(|(i, w)| {
        // `lea r64, [rip + rel32]`
        matches!(w[0], 0x48 | 0x4C)
            && w[1] == 0x8D
            && w[2] & 0xC7 == 0x05
            && named(relative(at + from + i + 7, &w[3..]), BODY_NAME)
    })?;
    let mut pushed = None;
    for (i, w) in window[name..].windows(5).enumerate() {
        if w[0] != 0xE8 {
            continue;
        }
        let site = at + from + name + i;
        let target = relative(site + 5, &w[1..]);
        if pushes(target) {
            pushed = Some(site);
        } else if previews(target) {
            return pushed;
        }
    }
    None
}

/// Marks the render a redirected call belongs to.
struct CardMark {
    /// A render that made no frame was reported (once).
    none_said: AtomicBool,
    log: LogFn,
}

impl ViewHook for CardMark {
    fn before(&self, call: &RenderCall) {
        RENDERING.set(Some(*call));
    }

    fn after(&self, _call: &RenderCall) {
        if RENDERING.take().is_some() && !self.none_said.swap(true, Ordering::AcqRel) {
            (self.log)("profile surface: a profile view was drawn without a popout or panel frame");
        }
    }
}

/// The address a `call rel32` or a `lea reg, [rip + rel32]` ending at `end` points to.
fn relative(end: usize, rel: &[u8]) -> usize {
    let rel = i32::from_le_bytes([rel[0], rel[1], rel[2], rel[3]]);
    end.wrapping_add_signed(rel as isize)
}

/// The calls to `into_any` in `code` (which starts at address `at`) that turn a profile's frame
/// into an element: those with a `lea` of a frame's name before them, with no other such call in
/// between. `named` says whether the string at an address starts with the name.
fn frame_calls(
    code: &[u8],
    at: usize,
    into_any: usize,
    named: &dyn Fn(usize, &[u8]) -> bool,
) -> Vec<usize> {
    let calls: Vec<usize> = code
        .windows(5)
        .enumerate()
        .filter(|(i, w)| w[0] == 0xE8 && relative(at + i + 5, &w[1..]) == into_any)
        .map(|(i, _)| i)
        .collect();
    let mut found = Vec::new();
    let mut previous = 0;
    for call in calls {
        let from = call.saturating_sub(NAMED_WITHIN).max(previous);
        previous = call + 5;
        let names_a_frame = code[from..call].windows(7).enumerate().any(|(i, w)| {
            // `lea r64, [rip + rel32]`
            matches!(w[0], 0x48 | 0x4C) && w[1] == 0x8D && w[2] & 0xC7 == 0x05 && {
                let target = relative(at + from + i + 7, &w[3..]);
                FRAMES.iter().any(|name| named(target, name))
            }
        });
        if names_a_frame {
            found.push(at + call);
        }
    }
    found
}

/// What a redirected call runs: the frame gets the sections, then becomes an element.
///
/// # Safety
/// Called only from a call [`install_card`] redirected, with that call's arguments.
#[cfg(all(windows, target_arch = "x86_64"))]
unsafe extern "C-unwind" fn card_into_any(out: usize, div: usize) {
    let Some(card) = CARD.get() else {
        // Not reached: `CARD` is set before the first call is redirected.
        return;
    };
    if let Some(call) = RENDERING.take() {
        let frame = RenderCall { out: div, ..call };
        // A panic must not unwind into the client's render.
        let drawn = std::panic::catch_unwind(AssertUnwindSafe(|| card.hook.after(&frame)));
        if drawn.is_err() {
            Logger::from_env().log("profile surface: a draw into a profile frame failed");
        }
    }
    // SAFETY: the client's own call, with its arguments.
    unsafe { (card.into_any)(out, div) }
}

/// What the redirected body call runs: the body gets the sections, then its footer. The frame
/// call that follows finds no mark and adds nothing.
///
/// # Safety
/// Called only from the call [`install_card`] redirected, with that call's arguments.
#[cfg(all(windows, target_arch = "x86_64"))]
unsafe extern "C-unwind" fn card_body(out: usize, body: usize, footer: usize) -> usize {
    // `BODY` is set before the call is redirected.
    let Some(&end) = BODY.get() else {
        return out;
    };
    if let Some(card) = CARD.get()
        && let Some(call) = RENDERING.take()
    {
        let frame = RenderCall { out: body, ..call };
        // A panic must not unwind into the client's render.
        let drawn = std::panic::catch_unwind(AssertUnwindSafe(|| card.body.after(&frame)));
        if drawn.is_err() {
            Logger::from_env().log("profile surface: a draw into a profile's body failed");
        }
    }
    // SAFETY: the client's own call, with its arguments.
    unsafe { end(out, body, footer) }
}

/// Puts the surface inside the profile's frames: redirects the calls that turn them into
/// elements, and says how many. When they cannot be found nothing is changed and `client` is
/// registered to draw after the view.
///
/// # Safety
/// `code` must be the client's code at address `at`, `into_any` the address of its
/// `into_any_element` of a `div`, and `client`'s builders that client's own.
#[cfg(all(windows, target_arch = "x86_64"))]
pub unsafe fn install_card<M: Memory + Send + Sync + 'static>(
    hooks: &mut ViewHooks,
    code: &[u8],
    at: usize,
    into_any: usize,
    client: PhoenixProfile<M>,
) {
    let log = client.log.clone();
    let named = |address: usize, name: &[u8]| {
        let mut read = [0u8; 16];
        ProcessMemory.read(address, &mut read[..name.len()]) && read.starts_with(name)
    };
    let sites = if client.kit.is_some() {
        frame_calls(code, at, into_any, &named)
    } else {
        Vec::new()
    };
    if sites.is_empty() || sites.len() > MOST_SITES || CARD.get().is_some() {
        log(&format!(
            "profile surface: sections go after the view ({} calls look like a profile's frame)",
            sites.len()
        ));
        crate::ui::profile::register(hooks, client);
        return;
    }
    // SAFETY: the caller's contract: this is the client's function.
    let into_any: Two = unsafe { std::mem::transmute(into_any) };
    // Set before the first redirect; without a mark the redirected calls only pass on.
    let pushes = |address: usize| {
        let mut read = [0u8; CHILD_PUSH.len()];
        ProcessMemory.read(address, &mut read) && read == CHILD_PUSH
    };
    let previews = |address: usize| {
        let mut read = [0u8; PREVIEW_WITHIN];
        ProcessMemory.read(address, &mut read)
            && read.windows(7).enumerate().any(|(i, w)| {
                matches!(w[0], 0x48 | 0x4C)
                    && w[1] == 0x8D
                    && w[2] & 0xC7 == 0x05
                    && named(relative(address + i + 7, &w[3..]), PREVIEW_NAME)
            })
    };
    let body = sites
        .iter()
        .min()
        .and_then(|&frame| footer_call(code, at, frame, &named, &pushes, &previews));
    let client = Arc::new(client.into_card());
    let _ = CARD.set(Card {
        hook: Box::new(ProfileHook(Placed::frame(client.clone()))),
        body: Box::new(ProfileHook(Placed::body(client))),
        into_any,
    });
    let mut redirected = 0;
    for site in sites {
        // SAFETY: `site` is a `call rel32` to `into_any`, and `card_into_any` has its signature.
        match unsafe { redirect_call(site, card_into_any as *const () as usize) } {
            Ok(_) => redirected += 1,
            Err(e) => log(&format!("profile surface: a frame is left ({e})")),
        }
    }
    log(&format!(
        "profile surface: sections go into the profile's frames ({redirected} calls)"
    ));
    match body {
        Some(site) => {
            let mut word = [0u8; 4];
            // The old target is kept before the call is redirected to the wrapper that needs it.
            if ProcessMemory.read(site + 1, &mut word) {
                // SAFETY: `pushes` matched the target: the client's `(out, body, &footer)`.
                let end: BodyEnd = unsafe { std::mem::transmute(relative(site + 5, &word)) };
                let _ = BODY.set(end);
                // SAFETY: `site` is a `call rel32` to that function, and `card_body` has its
                // signature.
                match unsafe { redirect_call(site, card_body as *const () as usize) } {
                    Ok(_) => log("profile surface: sections go into the card's body"),
                    Err(e) => log(&format!("profile surface: the body is left ({e})")),
                }
            }
        }
        None => log("profile surface: sections stay below the card (no footer call)"),
    }
    hooks.add(
        View::Profile,
        CardMark {
            none_said: AtomicBool::new(false),
            log,
        },
    );
}

/// Turns every row that wraps into a column, so that nothing is wider than one chip.
fn narrow(node: &mut Node) {
    if let Node::Box(boxed) = node {
        if boxed.wrap {
            boxed.wrap = false;
            boxed.axis = Axis::Column;
        }
        boxed.children.iter_mut().for_each(narrow);
    }
}

/// Where in a profile the sections are drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// After the view, or in its frame: a panel of its own, below the card.
    Outside,
    /// In the card's body, as part of the profile.
    Body,
}

/// The surface drawing at one [`Place`].
struct Placed<M> {
    client: Arc<PhoenixProfile<M>>,
    place: Place,
}

impl<M> Placed<M> {
    fn frame(client: Arc<PhoenixProfile<M>>) -> Placed<M> {
        Placed {
            client,
            place: Place::Outside,
        }
    }

    fn body(client: Arc<PhoenixProfile<M>>) -> Placed<M> {
        Placed {
            client,
            place: Place::Body,
        }
    }
}

impl<M: Memory + Send + Sync + 'static> ProfileClient for Placed<M> {
    fn facts(&self, call: &RenderCall) -> Option<Facts> {
        self.client.facts(call)
    }

    fn text(&self, key: &str, args: &[(&str, &str)]) -> String {
        self.client.text(key, args)
    }

    fn enabled(&self, plugin: &str) -> bool {
        self.client.enabled(plugin)
    }

    fn append(&self, call: &RenderCall, sections: &[Section]) {
        self.client.append(call, sections);
    }

    fn append_facts(&self, call: &RenderCall, facts: &Facts, sections: &[Section]) {
        self.client.draw_at(self.place, call, facts, sections);
    }
}

/// The profile surface's view of the running client.
pub struct PhoenixProfile<M> {
    memory: M,
    builders: Builders,
    seen: Arc<Mutex<Seen>>,
    models: Models,
    config: Config,
    strings: Localizer,
    log: LogFn,
    off: AtomicBool,
    /// A view without a user id was reported (once).
    no_id_said: AtomicBool,
    /// The UI kit's drawing (2.4.9), when the style functions are found.
    kit: Option<Kit>,
    /// On the proxy transport: where the answers come from.
    fetch: Option<ProfileFetch>,
    asked: Mutex<std::collections::HashMap<u64, Option<Asked>>>,
    /// The sections go into the frames ([`install_card`]), not after the view.
    card: bool,
    /// The first sections pushed into a frame were reported.
    pushed_said: AtomicBool,
}

/// What the profile draws with the UI kit.
pub struct Kit {
    /// With layout, and clicks when found.
    pub builders: Builders,
    pub frames: Option<crate::hooks::frames::Frames>,
    pub shared: Arc<KitShared>,
}

/// Runs a plugin's menu entry for a click on the profile: `(plugin, entry, the menu's ids)`.
/// Called on the UI thread: it must hand the work to another thread.
pub type ProfileMenu = Box<dyn Fn(&'static str, &'static str, MenuClick) + Send + Sync>;

/// What the draws and the clicks share.
pub struct KitShared {
    inner: Mutex<KitInner>,
    /// Where a click runs a plugin's menu entry; unset, the pictures open in the browser.
    menu: OnceLock<ProfileMenu>,
}

struct KitInner {
    motions: crate::ui::motion::Motions,
    actions: crate::ui::actions::Actions<ProfileAction>,
    state: ProfileState,
    /// The view entity of the last profile drawn, by user.
    entities: std::collections::HashMap<u64, u64>,
}

impl KitShared {
    pub fn new(frames: bool) -> Arc<KitShared> {
        Arc::new(KitShared {
            inner: Mutex::new(KitInner {
                motions: crate::ui::motion::Motions::new(frames),
                actions: crate::ui::actions::Actions::default(),
                state: ProfileState::default(),
                entities: std::collections::HashMap::new(),
            }),
            menu: OnceLock::new(),
        })
    }

    /// Runs plugins' menu entries through `menu` from now on. The first one set stays.
    pub fn set_menu(&self, menu: ProfileMenu) {
        let _ = self.menu.set(menu);
    }

    /// Whether a click can run a plugin's menu entry.
    pub fn has_menu(&self) -> bool {
        self.menu.get().is_some()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, KitInner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The click of `key` (less [`PROFILE_KEYS`]): acts, and returns the view entity to notify.
    pub fn press(&self, key: usize, open: &dyn Fn(&str)) -> Option<u64> {
        let action = self.lock().actions.get(key).cloned()?;
        match action {
            ProfileAction::OpenUrl(url) => {
                open(&url);
                None
            }
            ProfileAction::CopyText(text) => {
                crate::ui::clipboard::copy_text(&text);
                None
            }
            ProfileAction::Expand { plugin, user } => {
                let mut inner = self.lock();
                inner.state.toggle(plugin, user);
                inner.entities.get(&user).copied()
            }
            ProfileAction::Picture { .. } => {
                match (profile_ui::menu_of(&action), self.menu.get()) {
                    (Some((plugin, entry, click)), Some(menu)) => menu(plugin, entry, click),
                    // Without the plugins in the client a picture still opens in the browser.
                    _ => {
                        if let ProfileAction::Picture { url, .. } = &action {
                            open(url);
                        }
                    }
                }
                None
            }
        }
    }

    /// Routes the profile keys' clicks here.
    pub fn route(self: &Arc<KitShared>) -> bool {
        let shared = self.clone();
        crate::hooks::click::route(PROFILE_KEYS, move |key, app| {
            if let Some(entity) = shared.press(key, &|url| {
                open_url(url);
            }) {
                // SAFETY: a click runs on the UI thread with the client's own app, outside a
                // draw.
                unsafe { crate::hooks::frames::notify(app, entity) };
            }
        })
    }
}

/// The click keys of the profile: past the message rows'.
pub const PROFILE_KEYS: usize = crate::hooks::click::ROUTED_KEYS + (1 << 20);

pub use crate::shell::{may_open, may_open_app, open_app_url, open_url};

impl<M: Memory + Send + Sync + 'static> PhoenixProfile<M> {
    /// `config` decides which plugins are on and `lang` the strings, both as at start.
    ///
    /// # Safety
    /// `builders` must be the client's own functions, and the surface registered only on
    /// `ProfileView`'s render in that client.
    pub unsafe fn new(
        memory: M,
        builders: Builders,
        seen: Arc<Mutex<Seen>>,
        models: Models,
        config: Config,
        lang: &str,
        log: LogFn,
    ) -> PhoenixProfile<M> {
        PhoenixProfile {
            memory,
            builders,
            seen,
            models,
            config,
            strings: Localizer::new(lang),
            log,
            off: AtomicBool::new(false),
            no_id_said: AtomicBool::new(false),
            kit: None,
            fetch: None,
            asked: Mutex::default(),
            card: false,
            pushed_said: AtomicBool::new(false),
        }
    }

    /// Draws into the frames ([`install_card`]) from now on.
    fn into_card(mut self) -> PhoenixProfile<M> {
        self.card = true;
        self
    }

    /// Asks `fetch` for the answers [`seen`] does not hold.
    pub fn with_fetch(mut self, fetch: ProfileFetch) -> PhoenixProfile<M> {
        self.fetch = Some(fetch);
        self
    }

    /// Draws with the UI kit from now on.
    pub fn with_kit(mut self, kit: Kit) -> PhoenixProfile<M> {
        self.kit = Some(kit);
        self
    }
}

impl<M> PhoenixProfile<M> {
    /// Turns the surface off for the rest of the run, saying why the first time.
    fn turn_off(&self, why: &str) {
        if !self.off.swap(true, Ordering::AcqRel) {
            (self.log)(&format!("profile surface: off ({why})"));
        }
    }
}

impl<M: Memory + Send + Sync + 'static> ProfileClient for PhoenixProfile<M> {
    fn facts(&self, call: &RenderCall) -> Option<Facts> {
        if self.off.load(Ordering::Acquire) {
            return None;
        }
        let mut id = [0u8; 8];
        if !self.memory.read(
            call.state + crate::hooks::view_layout::current().profile_user,
            &mut id,
        ) {
            self.turn_off("the view's user id cannot be read");
            return None;
        }
        let id = u64::from_le_bytes(id);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        if !is_snowflake(id, now) {
            // One kind of profile view laid out otherwise must not take the others' sections.
            if !self.no_id_said.swap(true, Ordering::AcqRel) {
                (self.log)(
                    "profile surface: a view holds no user id where it is expected; it is left as it is",
                );
            }
            return None;
        }
        let seen = self
            .seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .facts(id);
        if let Some(fetch) = &self.fetch {
            let (waiting, again) = ask(
                self.asked
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .entry(id)
                    .or_default(),
                Instant::now(),
                seen.is_some(),
            );
            if again {
                fetch(id);
            }
            if waiting && let Some(frames) = self.kit.as_ref().and_then(|k| k.frames) {
                // SAFETY: the client's own functions, with this render's window and context.
                let _ = unsafe { frames.request(&self.memory, call.window, call.cx) };
            }
        }
        let mut facts = seen.unwrap_or_default();
        self.models.fill(&mut facts, id);
        (facts != Facts::default()).then_some(facts)
    }

    fn text(&self, key: &str, args: &[(&str, &str)]) -> String {
        let mut values = Args::new();
        for (name, value) in args {
            // A count is a number, so the string picks its plural form.
            match (*name, value.parse::<u32>()) {
                ("count", Ok(n)) => values.set(name.to_string(), n),
                _ => values.set(name.to_string(), value.to_string()),
            }
        }
        self.strings.t_args(key, &values)
    }

    fn enabled(&self, plugin: &str) -> bool {
        // The setting a plugin's profile section also needs, on by default.
        let gate = match plugin {
            "user_voice_show" => Some("showInUserProfileModal"),
            _ => None,
        };
        self.config.is_enabled(plugin)
            && gate.is_none_or(|key| {
                self.config
                    .plugins
                    .get(plugin)
                    .and_then(|t| t.get(key))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true)
            })
    }

    fn append_facts(&self, call: &RenderCall, facts: &Facts, sections: &[Section]) {
        self.draw_at(Place::Outside, call, facts, sections);
    }

    fn append(&self, call: &RenderCall, sections: &[Section]) {
        // A line the full store has no room for is left out.
        let children: Vec<Child> = lines(sections)
            .iter()
            .filter_map(|line| intern(line))
            .map(Child::Text)
            .collect();
        // SAFETY: `new`'s contract: the builders are the client's own, and this runs from the
        // wrap of `ProfileView`'s render, right after it, on the UI thread.
        if let Err(e) = unsafe { self.builders.append(&self.memory, call.out, &children) } {
            self.turn_off(match e {
                ElementError::Unreadable => "the render's output cannot be read",
                ElementError::NotAnElement => "the render's output is not an element",
                ElementError::NoText => "the client's text element is not found",
            });
        }
    }
}

impl<M: Memory + Send + Sync + 'static> PhoenixProfile<M> {
    /// The sections drawn with the kit at `place`.
    fn draw_at(&self, place: Place, call: &RenderCall, facts: &Facts, sections: &[Section]) {
        let Some(kit) = &self.kit else {
            return self.append(call, sections);
        };
        let Some(user) = self
            .memory
            .word(call.state + crate::hooks::view_layout::current().profile_user)
            .map(|w| w as u64)
        else {
            return;
        };
        let now = std::time::Instant::now();
        let ui = |key: &str, args: &[(&str, &str)]| self.text(key, args);
        let (nodes, moving) = {
            let mut inner = kit.shared.lock();
            if let Some(entity) = crate::hooks::frames::entity_of(&self.memory, call.cx) {
                inner.entities.insert(user, entity);
            }
            let KitInner {
                motions,
                actions,
                state,
                ..
            } = &mut *inner;
            let mut ctx = profile_ui::Ctx {
                motions,
                actions,
                now,
                ui: &ui,
                clickable: kit.builders.clicks.is_some(),
                menus: kit.shared.has_menu(),
                images: kit.builders.images.is_some(),
                // A popout's panel is opaque and dark: the theme is not behind the sections.
                theme: if place == Place::Outside && self.card {
                    None
                } else {
                    facts.theme
                },
            };
            let nodes = profile_ui::nodes(user, facts, sections, state, &mut ctx);
            (nodes, motions.moving(now))
        };
        let mut all = Node::column(12.0, nodes);
        match place {
            Place::Body => all = all.surface(Surface::Inset),
            // A popout is as wide as its widest part: a row of chips would widen it.
            Place::Outside if self.card => {
                narrow(&mut all);
                all = all.surface(Surface::Floating);
            }
            Place::Outside => {}
        }
        let draw = crate::hooks::kit_draw::KitDraw {
            builders: &kit.builders,
            key_base: PROFILE_KEYS,
        };
        // SAFETY: `new`'s contract: the builders are the client's own, and this runs on the UI
        // thread from `ProfileView`'s render: from its wrap, or from a redirected frame call.
        let Some(child) = (unsafe { draw.draw(&all) }) else {
            return;
        };
        // SAFETY: as above; for a frame `out` is its `div`, not yet an element.
        let added = unsafe {
            if place == Place::Body {
                kit.builders.push_into(call.out, child)
            } else if self.card {
                // The popout's frame is a flex row: without this the panel stands beside it.
                kit.builders.stack_children(call.out);
                kit.builders.push_into(call.out, child)
            } else {
                kit.builders.append(&self.memory, call.out, &[child])
            }
        };
        if let Err(e) = added {
            self.turn_off(match e {
                ElementError::Unreadable => "the render's output cannot be read",
                ElementError::NotAnElement => "the render's output is not an element",
                ElementError::NoText => "the client's text element is not found",
            });
            return;
        }
        if self.card && !self.pushed_said.swap(true, Ordering::AcqRel) {
            (self.log)("profile surface: sections pushed into a profile frame");
        }
        if moving && let Some(frames) = kit.frames {
            // SAFETY: the client's own functions, with this render's window and context.
            let _ = unsafe { frames.request(&self.memory, call.window, call.cx) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::element::stand_in;
    use crate::ui::profile::Row;

    const NOW: u64 = 1_800_000_000_000;
    const USER: u64 = 715_548_813_896_581_222;
    const STATE: usize = 0x5000_0000;

    /// The view's id word at `STATE`, and the render's output wherever the test put it.
    struct Fake {
        id: Option<u64>,
        out: usize,
    }

    impl Memory for Fake {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            let word = if addr == STATE + USER_ID_OFFSET {
                self.id
            } else {
                addr.checked_sub(self.out)
                    .filter(|off| *off < 32 && off % 8 == 0)
                    .map(|off| [0x11, 0x22, 0x33, 0][off / 8])
            };
            match word {
                Some(w) if buf.len() == 8 => {
                    buf.copy_from_slice(&w.to_le_bytes());
                    true
                }
                _ => false,
            }
        }
    }

    fn seen() -> Arc<Mutex<Seen>> {
        let mut seen = Seen::default();
        let body = format!(
            r#"{{"user":{{"id":"{USER}"}},"connected_accounts":[{{"type":"github","name":"me"}}]}}"#
        );
        seen.observe(
            "GET",
            &format!("https://discord.com/api/v9/users/{USER}/profile"),
            200,
            body.as_bytes(),
        );
        Arc::new(Mutex::new(seen))
    }

    fn surface(id: Option<u64>, out: usize, log: &Arc<Mutex<Vec<String>>>) -> PhoenixProfile<Fake> {
        let mut config = Config::default();
        config.set_enabled("show_connections", true).unwrap();
        let sink = log.clone();
        let log: LogFn = Arc::new(move |line: &str| sink.lock().unwrap().push(line.into()));
        // SAFETY: the builders are the stand-ins; nothing is registered in a client.
        unsafe {
            PhoenixProfile::new(
                Fake { id, out },
                stand_in::BUILDERS,
                seen(),
                Models::default(),
                config,
                "ru",
                log,
            )
        }
    }

    fn call(out: usize) -> RenderCall {
        RenderCall {
            view: View::Profile,
            out,
            state: STATE,
            window: 0x20,
            cx: 0x40,
        }
    }

    #[test]
    fn the_footer_call_is_the_last_child_push_before_the_previews_body() {
        // `push` (before the name), `lea rax, [name]`, `push`, `push`, `preview`, `push`.
        let mut code = vec![0u8; 0x40];
        let at = 0x1000;
        let put = |code: &mut Vec<u8>, i: usize, op: &[u8], to: usize| {
            let end = i + op.len() + 4;
            code[i..i + op.len()].copy_from_slice(op);
            let rel = (to as i64 - (at + end) as i64) as i32;
            code[i + op.len()..end].copy_from_slice(&rel.to_le_bytes());
        };
        let (name, push, preview) = (0x9000, 0x7000, 0x8000);
        put(&mut code, 0x00, &[0xE8], push);
        put(&mut code, 0x08, &[0x48, 0x8D, 0x05], name);
        put(&mut code, 0x10, &[0xE8], push);
        put(&mut code, 0x18, &[0xE8], push);
        put(&mut code, 0x20, &[0xE8], preview);
        put(&mut code, 0x28, &[0xE8], push);
        let named = |a: usize, n: &[u8]| a == name && n == BODY_NAME;
        let pushes = |a: usize| a == push;
        let previews = |a: usize| a == preview;
        let call = |frame| footer_call(&code, at, frame, &named, &pushes, &previews);
        assert_eq!(call(at + 0x30), Some(at + 0x18));
        // Nothing without the preview's call before the frame's, and nothing without the name.
        assert_eq!(call(at + 0x20), None);
        assert_eq!(
            footer_call(&code, at, at + 0x30, &|_, _| false, &pushes, &previews),
            None
        );
    }

    #[test]
    fn the_frames_calls_are_those_named_just_before() {
        const AT: usize = 0x1000;
        const INTO_ANY: usize = 0x200;
        let mut code = Vec::new();
        let mut put = |prefix: &[u8], len: usize, to: usize| {
            let start = code.len();
            code.extend_from_slice(prefix);
            let rel = to as i64 - (AT + start + len) as i64;
            code.extend((rel as i32).to_le_bytes());
            AT + start
        };
        let lea = [0x4C, 0x8D, 0x05];
        // The panel's frame, an unnamed call after it, then the popout's.
        put(&lea, 7, 0x9000);
        let panel = put(&[0xE8], 5, INTO_ANY);
        put(&[0xE8], 5, INTO_ANY);
        put(&lea, 7, 0x9100);
        put(&[0xE8], 5, 0x300);
        let popout = put(&[0xE8], 5, INTO_ANY);
        let named = |address: usize, name: &[u8]| {
            (address, name) == (0x9000, b"panel-frame".as_slice())
                || (address, name) == (0x9100, b"popout-frame".as_slice())
        };
        assert_eq!(frame_calls(&code, AT, INTO_ANY, &named), [panel, popout]);
        assert_eq!(frame_calls(&code, AT, 0x400, &named), [0usize; 0]);
    }

    #[test]
    fn a_render_that_makes_no_frame_is_reported_once() {
        let said = Arc::new(Mutex::new(Vec::new()));
        let sink = said.clone();
        let mark = CardMark {
            none_said: AtomicBool::new(false),
            log: Arc::new(move |line: &str| sink.lock().unwrap().push(line.to_string())),
        };
        mark.before(&call(1));
        // A frame takes the mark.
        assert!(RENDERING.take().is_some());
        mark.after(&call(1));
        assert!(said.lock().unwrap().is_empty());
        for _ in 0..2 {
            mark.before(&call(1));
            mark.after(&call(1));
        }
        assert_eq!(said.lock().unwrap().len(), 1);
    }

    #[test]
    fn in_a_frame_a_wrapping_row_becomes_a_column() {
        let chip = |text: &str| Node::pill(text, crate::ui::kit::Tone::Muted);
        let row = Node::row(6.0, vec![chip("a"), chip("b")]).wrap_children();
        let mut all = Node::column(12.0, vec![row]);
        narrow(&mut all);
        let row = all.boxed().unwrap().children[0].boxed().unwrap();
        assert_eq!((row.axis, row.wrap), (Axis::Column, false));
        // A chip's own row stays one.
        assert_eq!(row.children[0].boxed().unwrap().axis, Axis::Row);
    }

    #[test]
    fn a_snowflake_is_neither_a_pointer_nor_from_the_future() {
        assert!(is_snowflake(USER, NOW));
        assert!(is_snowflake(581_491_940_152_049_676, NOW));
        for not in [0, 1, 0x0273_7c79_c390, 0x7fff_ffff_ffff, u64::MAX] {
            assert!(!is_snowflake(not, NOW), "{not:#x}");
        }
    }

    #[test]
    fn the_viewed_users_sections_are_written_after_the_clients_element() {
        use stand_in::Call;
        let mut out = [0x11u64, 0x22, 0x33, 0];
        let at = (&raw mut out) as usize;
        let log = Arc::default();
        stand_in::take();
        ProfileHook(surface(Some(USER), at, &log)).after(&call(at));
        let calls = stand_in::take();
        let written: Vec<&str> = calls
            .iter()
            .filter_map(|c| match c {
                Call::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(written, ["Интеграции", "me · GitHub"]);
        // The client's element first, then the two lines, under one new root.
        let pushed: Vec<[u64; 4]> = calls
            .iter()
            .filter_map(|c| match c {
                Call::Push { child, .. } => Some(*child),
                _ => None,
            })
            .collect();
        assert_eq!(pushed.len(), 3);
        assert_eq!(pushed[0], [0x11, 0x22, 0x33, 0]);
        assert!(pushed[1..].iter().all(|child| child[0] == 0x7E));
        assert!(matches!(calls.last(), Some(Call::IntoAny { out, .. }) if *out == at));
        assert!(log.lock().unwrap().is_empty());
    }

    #[test]
    fn a_user_with_nothing_seen_is_left_alone_and_the_surface_stays_on() {
        let mut out = [0x11u64, 0x22, 0x33, 0];
        let at = (&raw mut out) as usize;
        let log = Arc::default();
        let client = surface(Some(581_491_940_152_049_676), at, &log);
        stand_in::take();
        assert_eq!(client.facts(&call(at)), None);
        assert!(log.lock().unwrap().is_empty());
        assert!(stand_in::take().is_empty());
    }

    #[test]
    fn a_failed_read_turns_the_surface_off() {
        let log = Arc::default();
        let mut client = surface(None, 0, &log);
        assert_eq!(client.facts(&call(0)), None);
        // Even with a good id afterwards it stays off, and says so once.
        client.memory.id = Some(USER);
        assert_eq!(client.facts(&call(0)), None);
        assert_eq!(client.facts(&call(0)), None);
        let lines = log.lock().unwrap();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains("cannot be read"), "{lines:?}");
    }

    #[test]
    fn a_view_without_a_user_id_is_skipped_and_the_next_one_is_still_read() {
        let mut out = [0x11u64, 0x22, 0x33, 0];
        let at = (&raw mut out) as usize;
        let log = Arc::default();
        let mut client = surface(Some(0x0273_7c79_c390), at, &log);
        assert_eq!(client.facts(&call(at)), None);
        assert_eq!(client.facts(&call(at)), None);
        // A view with an id: its facts are looked up (none seen here), and nothing is off.
        client.memory.id = Some(USER);
        assert!(!client.off.load(Ordering::Acquire));
        let lines = log.lock().unwrap();
        assert_eq!(lines.len(), 1, "said once: {lines:?}");
        assert!(lines[0].contains("no user id"), "{lines:?}");
    }

    fn one_section() -> Vec<Section> {
        vec![Section {
            plugin: "show_connections",
            title: "t".into(),
            rows: vec![Row {
                text: "r".into(),
                detail: None,
                action: None,
            }],
        }]
    }

    #[test]
    fn an_output_that_is_no_element_turns_the_surface_off() {
        let log = Arc::default();
        let client = surface(Some(USER), 0x9000, &log);
        stand_in::take();
        // `out` is not where the memory has the element: it cannot be read.
        client.append(&call(0xdead_0000), &one_section());
        assert_eq!(client.facts(&call(0xdead_0000)), None);
        assert!(stand_in::take().is_empty());
        assert_eq!(log.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_button_runs_the_plugins_menu_entry_and_a_picture_falls_back_to_the_browser() {
        let picture = ProfileAction::Picture {
            url: "https://cdn.discordapp.com/avatars/7/a.png?size=4096".into(),
            kind: crate::ui::profile::Kind::Avatar,
            user: 7,
            guild: Some(3),
        };
        let opened = Mutex::new(Vec::<String>::new());
        let open = |url: &str| opened.lock().unwrap().push(url.into());
        // No menu: the picture opens in the browser.
        let shared = KitShared::new(false);
        let pk = shared.lock().actions.key(&picture);
        assert_eq!(shared.press(pk, &open), None);
        assert_eq!(opened.lock().unwrap().len(), 1);
        // With a menu it runs its plugin's entry, and nothing opens in the browser.
        let ran = Arc::new(Mutex::new(Vec::new()));
        let sink = ran.clone();
        shared.set_menu(Box::new(move |plugin, entry, click| {
            sink.lock().unwrap().push((plugin, entry, click));
        }));
        assert!(shared.has_menu());
        shared.press(pk, &open);
        assert_eq!(opened.lock().unwrap().len(), 1);
        let ran = ran.lock().unwrap();
        let user = MenuClick::User {
            user_id: 7,
            guild_id: Some(3),
            channel_id: None,
        };
        assert_eq!(*ran, [("view_icons", "view_avatar", user)]);
    }

    #[test]
    fn the_switches_and_strings_are_the_configs() {
        let client = surface(Some(USER), 0, &Arc::default());
        assert!(client.enabled("show_connections"));
        assert!(!client.enabled("review_db"));
        assert_eq!(client.text("phoenix-profile-reviews", &[]), "Отзывы");
        assert_eq!(
            client.text("phoenix-profile-group-members", &[("count", "3")]),
            "Участников: 3"
        );
    }

    #[test]
    fn the_shared_opener_takes_https_and_the_app_opener_the_apps_schemes() {
        assert!(may_open("https://cdn.discordapp.com/a.png"));
        assert!(!may_open("spotify://track/1"));
        assert!(!may_open("http://example.com"));
        assert!(!may_open("file:///C:/Windows/system32/calc.exe"));
        assert!(!may_open("https://a b"));
        assert!(may_open_app("spotify://track/1"));
        assert!(may_open_app(
            "steam://openurl/https://store.steampowered.com/app/1"
        ));
        assert!(may_open_app("com.epicgames.launcher://store/p/x"));
        assert!(may_open_app("ITUNES://music.apple.com/us/album/a"));
        assert!(!may_open_app("https://open.spotify.com/track/1"));
        assert!(!may_open_app("spotify:"));
        assert!(!may_open_app("steam://open url"));
        assert!(!may_open_app("javascript:alert(1)"));
    }

    #[test]
    fn an_unknown_profile_is_asked_for_again_for_a_while_then_afresh_on_a_later_open() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut asked = None;
        assert_eq!(ask(&mut asked, at(0), false), (true, true));
        assert_eq!(ask(&mut asked, at(100), false), (true, false));
        assert_eq!(ask(&mut asked, at(600), false), (true, true));
        assert_eq!(ask(&mut asked, at(700), true), (false, false));
        assert_eq!(ask(&mut asked, at(4_900), false), (true, true));
        assert_eq!(ask(&mut asked, at(5_100), false), (false, false));
        // A held answer is left alone while the profile is redrawn, and refreshed much later.
        assert_eq!(ask(&mut asked, at(60_000), true), (false, false));
        assert_eq!(ask(&mut asked, at(310_000), true), (false, true));
        // One that never came is tried again after a while.
        assert_eq!(ask(&mut asked, at(320_000), false), (false, false));
        assert_eq!(ask(&mut asked, at(341_000), false), (true, true));
    }
}
