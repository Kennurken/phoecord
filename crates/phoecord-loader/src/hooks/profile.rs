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
//! **Not run on Phoenix** (2.5.1).

use crate::hooks::abi::Memory;
use crate::hooks::element::{Builders, Child, ElementError, intern};
use crate::hooks::guard::LogFn;
use crate::hooks::view_wrap::RenderCall;
use crate::ui::profile::{Facts, Models, ProfileClient, Section, Seen, lines};
use crate::ui::profile_ui::{self, ProfileAction, ProfileState};
use phoecord_i18n::{Args, Localizer};
use phoecord_transport::config::Config;
use phoecord_transport::menu::MenuClick;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

/// Offset in `ProfileView` (render's `self`, [`RenderCall::state`]) of the viewed user's id, a
/// `u64`. Phoenix 0.1.0.2208: on the panel beside a DM the id is at `0x260` and four more
/// places, `0x1018` among them (private recon note `re-2-3-10-render-abi-2026-11-29.md`, "Live
/// read"); on the member popout only at `0x1018` (ken, 2026-12-04, equal to the client's "Copy
/// User ID"; `0x260` held no snowflake there, which had turned the surface off).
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
            ProfileAction::Expand { plugin, user } => {
                let mut inner = self.lock();
                inner.state.toggle(plugin, user);
                inner.entities.get(&user).copied()
            }
            ProfileAction::Picture { .. } | ProfileAction::ViewPermissions { .. } => {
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

/// Opens `url` in the default browser: an `https` link without spaces or control characters
/// only (a picture of Discord's CDN, as ViewIcons gives them). `false` when refused.
pub fn open_url(url: &str) -> bool {
    if !url.starts_with("https://") || url.chars().any(|c| c.is_control() || c == ' ') {
        return false;
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let (verb, target) = (wide("open"), wide(url));
        // SAFETY: both strings are NUL-terminated and live through the call; no window owns it.
        let done = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                target.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        done as usize > 32
    }
    #[cfg(not(windows))]
    {
        false
    }
}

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
        }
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
        if !self.memory.read(call.state + USER_ID_OFFSET, &mut id) {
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
        let mut facts = self
            .seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .facts(id)
            .unwrap_or_default();
        self.models.fill(&mut facts, id);
        (facts != Facts::default()).then_some(facts)
    }

    fn text(&self, key: &str, args: &[(&str, &str)]) -> String {
        let mut values = Args::new();
        for (name, value) in args {
            values.set(name.to_string(), value.to_string());
        }
        self.strings.t_args(key, &values)
    }

    fn enabled(&self, plugin: &str) -> bool {
        self.config.is_enabled(plugin)
    }

    fn append_facts(&self, call: &RenderCall, facts: &Facts, sections: &[Section]) {
        let Some(kit) = &self.kit else {
            return self.append(call, sections);
        };
        let Some(user) = self
            .memory
            .word(call.state + USER_ID_OFFSET)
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
            };
            let nodes = profile_ui::nodes(user, facts, sections, state, &mut ctx);
            (nodes, motions.moving(now))
        };
        let draw = crate::hooks::kit_draw::KitDraw {
            builders: &kit.builders,
            key_base: PROFILE_KEYS,
        };
        let all = crate::ui::kit::Node::column(12.0, nodes);
        // SAFETY: `new`'s contract: the builders are the client's own, and this runs from the
        // wrap of `ProfileView`'s render, right after it, on the UI thread.
        let Some(child) = (unsafe { draw.draw(&all) }) else {
            return;
        };
        // SAFETY: as above.
        if let Err(e) = unsafe { kit.builders.append(&self.memory, call.out, &[child]) } {
            self.turn_off(match e {
                ElementError::Unreadable => "the render's output cannot be read",
                ElementError::NotAnElement => "the render's output is not an element",
                ElementError::NoText => "the client's text element is not found",
            });
            return;
        }
        if moving && let Some(frames) = kit.frames {
            // SAFETY: the client's own functions, with this render's window and context.
            let _ = unsafe { frames.request(&self.memory, call.window, call.cx) };
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::found::View;
    use crate::hooks::element::stand_in;
    use crate::hooks::view_wrap::ViewHook;
    use crate::ui::profile::{ProfileHook, Row};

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
        let roles = ProfileAction::ViewPermissions { user: 7, guild: 3 };
        let opened = Mutex::new(Vec::<String>::new());
        let open = |url: &str| opened.lock().unwrap().push(url.into());
        // No menu: the picture opens in the browser, the roles button does nothing.
        let shared = KitShared::new(false);
        let (pk, rk) = {
            let mut inner = shared.lock();
            (inner.actions.key(&picture), inner.actions.key(&roles))
        };
        assert_eq!(shared.press(pk, &open), None);
        assert_eq!(shared.press(rk, &open), None);
        assert_eq!(opened.lock().unwrap().len(), 1);
        // With a menu both run their plugin's entry, and nothing opens in the browser.
        let ran = Arc::new(Mutex::new(Vec::new()));
        let sink = ran.clone();
        shared.set_menu(Box::new(move |plugin, entry, click| {
            sink.lock().unwrap().push((plugin, entry, click));
        }));
        assert!(shared.has_menu());
        shared.press(pk, &open);
        shared.press(rk, &open);
        assert_eq!(opened.lock().unwrap().len(), 1);
        let ran = ran.lock().unwrap();
        let user = MenuClick::User {
            user_id: 7,
            guild_id: Some(3),
            channel_id: None,
        };
        assert_eq!(
            *ran,
            [
                ("view_icons", "view_avatar", user),
                ("permissions_viewer", "user_permissions", user)
            ]
        );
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
}
