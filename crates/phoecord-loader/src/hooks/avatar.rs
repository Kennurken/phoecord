//! ViewIcons' click on a profile picture (task 2.4.16), on the view-render wrap of 2.3.10.
//!
//! Vencord makes the avatar in a user's profile clickable: a click opens it full size. Phoenix
//! draws every avatar with one component, `mana_gpui::components::avatar::Avatar`; the hook sits
//! on the closure GPUI's cached component path calls to render one ([`View::Avatar`], signature
//! `avatar_render`), whose arguments are a render's: `out`, the avatar's cell, window and cx.
//!
//! * **Before the render** the avatar is still in its cell (`RefCell<Option<Avatar>>`: the borrow
//!   flag, then the avatar at [`AVATAR_AT`]). Its size is a byte at [`SIZE_AT`], an index into
//!   the client's table of sides ([`SIDES`]); only avatars of [`MIN_SIDE`] or more are taken
//!   (the profile's and the popout's; chat and the member list draw them at 32 to 40). The
//!   picture's link is found by looking through the avatar for a string that is a link of
//!   Discord's CDN to a user's (or a member's) avatar ([`find_link`]).
//! * **After the render** the element it wrote to `out` is put in a `div` that takes the click
//!   ([`Builders::clickable`]).
//! * **A click** runs ViewIcons' user menu entry ("View Avatar", "View Server Avatar"), which
//!   opens its image window, through the same menu runner as the profile's buttons
//!   ([`crate::hooks::profile::ProfileMenu`]); without one the full-size link opens in the
//!   browser.
//!
//! Static RE on 0.1.0.2208 (the closure, the cell's layout, the size byte and its table, read
//! from `Avatar`'s render); the link's place in the avatar is not known, hence the search. Not
//! run on Phoenix (2.5.1): the size threshold, the link search and the layout of the wrapped
//! avatar all need a live look.

use crate::found::View;
use crate::hooks::abi::Memory;
use crate::hooks::element::{Builders, Click, ElementError, intern};
use crate::hooks::guard::LogFn;
use crate::hooks::profile::ProfileMenu;
use crate::hooks::view_wrap::{RenderCall, ViewHook, ViewHooks};
use crate::ui::actions::Actions;
use crate::ui::profile::Kind;
use phoecord_transport::menu::MenuClick;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// The click keys of the avatars: past the chat bar's.
pub const AVATAR_KEYS: usize = crate::hooks::click::ROUTED_KEYS + (4 << 20);

/// Where the avatar starts in its cell (after the `RefCell`'s borrow flag), 0.1.0.2208.
pub const AVATAR_AT: usize = 8;
/// The avatar's size, 0.1.0.2208: `0x170` bytes after its first word.
pub const AVATAR_LEN: usize = 0x178;
/// The avatar's size byte, from the avatar's start, 0.1.0.2208 (`cmp byte [rdx+0x176], 0xd` in
/// its render; 0.1.0.2498 has it at `+0x179`: other builds' are decoded from their code,
/// [`layout`]).
pub const SIZE_AT: usize = 0x176;
/// The most avatar bytes [`find_link`] reads: its buffer.
const AVATAR_MAX: usize = 0x200;

/// The avatar's length and its size byte on the running build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub len: usize,
    pub size_at: usize,
}

/// 0.1.0.2208's ([`AVATAR_LEN`], [`SIZE_AT`]), read statically from its render.
pub const LAYOUT_2208: Layout = Layout {
    len: AVATAR_LEN,
    size_at: SIZE_AT,
};

/// The avatar decoded from the running build's code (`phoecord_sigs::table::elements::avatar_layout`:
/// `+0x179` on 0.1.0.2498, `+0x17a` on 2.0.101321, `+0x17b` on 2.0.101329, `0x180` bytes on each),
/// when it is plausible for [`find_link`]'s buffer.
pub fn decoded() -> Option<Layout> {
    let avatar = *crate::structural::layouts()?.avatar.as_ref().ok()?;
    (avatar.at == AVATAR_AT && avatar.len <= AVATAR_MAX && avatar.size_at < avatar.len).then_some(
        Layout {
            len: avatar.len,
            size_at: avatar.size_at,
        },
    )
}

/// The layout the hook reads: the decoded one, else 0.1.0.2208's.
pub fn layout() -> Layout {
    decoded().unwrap_or(LAYOUT_2208)
}

/// The sides in pixels the size byte picks from, as the client's render reads them.
pub const SIDES: [u16; 16] = [
    16, 20, 24, 32, 40, 44, 48, 56, 72, 80, 96, 120, 152, 30, 60, 100,
];
/// The smallest side taken: the popout's avatar (80); the profile's is larger.
pub const MIN_SIDE: u16 = 80;

const CDN: &str = "https://cdn.discordapp.com/";
/// The shortest and longest link the search reads.
const LINK_MIN: usize = 40;
const LINK_MAX: usize = 512;

/// The picture a click opens.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Picture {
    pub user: u64,
    /// The server of a member's own avatar.
    pub guild: Option<u64>,
    pub kind: Kind,
    /// The link at full size, for the browser.
    pub full: String,
}

impl Picture {
    /// The plugin menu entry that opens it.
    pub fn menu(&self) -> (&'static str, &'static str, MenuClick) {
        let entry = match self.kind {
            Kind::ServerAvatar => phoecord_plugins::view_icons::MENU_SERVER_AVATAR,
            // The user menu has one banner entry; a member's own banner opens through it too.
            Kind::Banner | Kind::ServerBanner => phoecord_plugins::view_icons::MENU_BANNER,
            _ => phoecord_plugins::view_icons::MENU_AVATAR,
        };
        let click = MenuClick::User {
            user_id: self.user,
            guild_id: self.guild,
            channel_id: None,
        };
        ("view_icons", entry, click)
    }
}

/// The user's (or member's) avatar or banner `link` is of: `…/avatars/{user}/{hash}…`,
/// `…/guilds/{guild}/users/{user}/avatars/{hash}…`, `…/banners/{user}/{hash}…` or
/// `…/guilds/{guild}/users/{user}/banners/{hash}…` on Discord's CDN. Other pictures (a default
/// avatar, a decoration, an icon) are `None`.
pub fn picture_of(link: &str) -> Option<Picture> {
    let path = link.strip_prefix(CDN)?;
    if link.chars().any(|c| c.is_control() || c == ' ') {
        return None;
    }
    let (path, _query) = path.split_once('?').unwrap_or((path, ""));
    let parts: Vec<&str> = path.split('/').collect();
    let (user, guild, kind) = match parts.as_slice() {
        ["avatars", user, hash] if !hash.is_empty() => (*user, None, Kind::Avatar),
        ["guilds", guild, "users", user, "avatars", hash] if !hash.is_empty() => {
            (*user, Some(guild.parse().ok()?), Kind::ServerAvatar)
        }
        ["banners", user, hash] if !hash.is_empty() => (*user, None, Kind::Banner),
        ["guilds", guild, "users", user, "banners", hash] if !hash.is_empty() => {
            (*user, Some(guild.parse().ok()?), Kind::ServerBanner)
        }
        _ => return None,
    };
    let full = format!(
        "{CDN}{path}?size={}",
        phoecord_plugins::view_icons::FULL_SIZE
    );
    Some(Picture {
        user: user.parse().ok()?,
        guild,
        kind,
        full,
    })
}

/// A string the avatar points at, as `(pointer, length)` at `word`: its bytes there or, for an
/// `Arc<str>`, 16 bytes on.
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

/// The first avatar link the avatar at `avatar` points at: each word followed by a length is
/// tried as a string.
pub fn find_link(mem: &dyn Memory, avatar: usize) -> Option<Picture> {
    find_link_in(mem, avatar, layout().len, |kind| {
        matches!(kind, Kind::Avatar | Kind::ServerAvatar)
    })
}

/// The first link of a picture `keep` takes among the `len` bytes at `at` (at most
/// [`AVATAR_MAX`]): each word followed by a length is tried as a string.
pub fn find_link_in(
    mem: &dyn Memory,
    at: usize,
    len: usize,
    keep: impl Fn(Kind) -> bool,
) -> Option<Picture> {
    let len = len.min(AVATAR_MAX);
    let mut buffer = [0u8; AVATAR_MAX];
    let words = &mut buffer[..len];
    if !mem.read(at, words) {
        return None;
    }
    let word = |i: usize| {
        let mut w = [0u8; 8];
        w.copy_from_slice(&words[i * 8..i * 8 + 8]);
        u64::from_le_bytes(w) as usize
    };
    (0..len / 8 - 1).find_map(|i| {
        let link = string_at(mem, word(i), word(i + 1))?;
        picture_of(&link).filter(|picture| keep(picture.kind))
    })
}

/// The picture of the avatar whose cell `state` points at, when it is drawn at [`MIN_SIDE`] or
/// more and links a user's avatar.
pub fn read(mem: &dyn Memory, state: usize) -> Option<Picture> {
    let cell = mem.word(state)?;
    // A borrowed cell is the client's business; an empty one has no avatar.
    if mem.word(cell)? != 0 || mem.word(cell + AVATAR_AT)? as u64 == u64::MAX - 1 {
        return None;
    }
    let avatar = cell + AVATAR_AT;
    let mut size = [0u8; 1];
    if !mem.read(avatar + layout().size_at, &mut size) {
        return None;
    }
    let side = *SIDES.get(usize::from(size[0]))?;
    if side < MIN_SIDE {
        return None;
    }
    find_link(mem, avatar)
}

/// Live-run trace (test branch only): group DM icons seen, and the cap.
static ICONS_TRACED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Logs the first avatars whose bytes hold a `channel-icons/` link (a group DM's icon), with
/// the size byte, the cell's first word and the link's offset.
fn trace_channel_icon(mem: &dyn Memory, log: &LogFn, state: usize) {
    if ICONS_TRACED.load(Ordering::Relaxed) >= 6 {
        return;
    }
    let Some(cell) = mem.word(state) else { return };
    let avatar = cell + AVATAR_AT;
    let len = layout().len.min(AVATAR_MAX);
    for i in 0..len / 8 - 1 {
        let (Some(ptr), Some(n)) = (mem.word(avatar + i * 8), mem.word(avatar + i * 8 + 8)) else {
            continue;
        };
        let Some(link) = string_at(mem, ptr, n) else { continue };
        if !link.contains("channel-icons/") {
            continue;
        }
        let mut size = [0u8; 1];
        let read = mem.read(avatar + layout().size_at, &mut size);
        ICONS_TRACED.fetch_add(1, Ordering::Relaxed);
        log(&format!(
            "avatar trace: channel icon at +{:#x}, size byte {:?}, flag {:x?}: {link}",
            i * 8,
            read.then_some(size[0]),
            mem.word(cell),
        ));
        return;
    }
}

thread_local! {
    /// The picture `before` read, for the `after` of the same render.
    static PENDING: RefCell<Option<Picture>> = const { RefCell::new(None) };
}

/// The click keys and what each opens, shared by the draws and the clicks.
#[derive(Default)]
pub struct AvatarClicks {
    actions: Mutex<Actions<Picture>>,
    menu: std::sync::OnceLock<ProfileMenu>,
}

impl AvatarClicks {
    pub fn new() -> Arc<AvatarClicks> {
        Arc::default()
    }

    /// Runs ViewIcons' menu entries through `menu` from now on. The first one set stays.
    pub fn set_menu(&self, menu: ProfileMenu) {
        let _ = self.menu.set(menu);
    }

    pub(crate) fn key(&self, picture: &Picture) -> usize {
        self.actions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .key(picture)
    }

    /// The click of `key` (less [`AVATAR_KEYS`]): the plugin's window, else the browser.
    pub fn press(&self, key: usize, open: &dyn Fn(&str)) {
        let picture = self
            .actions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .cloned();
        let Some(picture) = picture else { return };
        match self.menu.get() {
            Some(menu) => {
                let (plugin, entry, click) = picture.menu();
                menu(plugin, entry, click);
            }
            None => open(&picture.full),
        }
    }

    /// Routes the avatars' clicks here.
    pub fn route(self: &Arc<AvatarClicks>) -> bool {
        let clicks = self.clone();
        crate::hooks::click::route(AVATAR_KEYS, move |key, _app| {
            clicks.press(key, &|url| {
                crate::hooks::profile::open_url(url);
            });
        })
    }
}

/// The avatar surface.
pub struct AvatarHook<M> {
    memory: M,
    builders: Builders,
    clicks: Arc<AvatarClicks>,
    log: LogFn,
    off: AtomicBool,
}

impl<M: Memory + Send + Sync + 'static> AvatarHook<M> {
    /// # Safety
    /// `builders` must be the client's own functions (with the click functions), and the hook
    /// may run only around the avatar's render closure, on the thread that draws it, with the
    /// [`RenderCall`] of that call.
    pub unsafe fn new(
        memory: M,
        builders: Builders,
        clicks: Arc<AvatarClicks>,
        log: LogFn,
    ) -> AvatarHook<M> {
        AvatarHook {
            memory,
            builders,
            clicks,
            log,
            off: AtomicBool::new(false),
        }
    }
}

impl<M: Memory + Send + Sync + 'static> ViewHook for AvatarHook<M> {
    fn before(&self, call: &RenderCall) {
        let picture = if self.off.load(Ordering::Acquire) || self.builders.clicks.is_none() {
            None
        } else {
            read(&self.memory, call.state)
        };
        trace_channel_icon(&self.memory, &self.log, call.state);
        PENDING.with(|p| *p.borrow_mut() = picture);
    }

    fn after(&self, call: &RenderCall) {
        let Some(picture) = PENDING.with(|p| p.borrow_mut().take()) else {
            return;
        };
        let key = self.clicks.key(&picture);
        let Some(id) = intern(&format!("phoecord-avatar-{key}")) else {
            return;
        };
        let click = Click {
            id,
            key: AVATAR_KEYS + key,
        };
        // SAFETY: what `new` requires: the client's builders, right after the avatar's render
        // wrote its element to `out`, on the UI thread.
        let done = unsafe { self.builders.clickable(&self.memory, call.out, click) };
        if let Err(e) = done
            && !self.off.swap(true, Ordering::AcqRel)
        {
            let why = match e {
                ElementError::Unreadable => "the render's output cannot be read",
                ElementError::NotAnElement => "the render's output is not an element",
                ElementError::NoText => "no text element",
            };
            (self.log)(&format!("avatar clicks: off ({why})"));
        }
    }
}

/// Registers the surface on [`View::Avatar`].
///
/// # Safety
/// As [`AvatarHook::new`].
pub unsafe fn add<M: Memory + Send + Sync + 'static>(
    hooks: &mut ViewHooks,
    memory: M,
    builders: Builders,
    clicks: Arc<AvatarClicks>,
    log: LogFn,
) {
    // SAFETY: forwarded from the caller's contract.
    let hook = unsafe { AvatarHook::new(memory, builders, clicks, log) };
    hooks.add(View::Avatar, hook);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::element::stand_in;
    use std::collections::HashMap;

    const USER: u64 = 715_548_813_896_581_222;
    const LINK: &str = "https://cdn.discordapp.com/avatars/715548813896581222/a_0f9e.webp?size=160";

    /// Byte-addressed memory of a test.
    #[derive(Default)]
    struct Bytes(HashMap<usize, u8>);

    impl Bytes {
        fn put(&mut self, at: usize, bytes: &[u8]) {
            for (i, b) in bytes.iter().enumerate() {
                self.0.insert(at + i, *b);
            }
        }
        fn put_word(&mut self, at: usize, w: u64) {
            self.put(at, &w.to_le_bytes());
        }
    }

    impl Memory for Bytes {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            buf.iter_mut().enumerate().all(|(i, b)| {
                self.0.get(&(addr + i)).is_some_and(|v| {
                    *b = *v;
                    true
                })
            })
        }
    }

    const STATE: usize = 0x1000;
    const CELL: usize = 0x2000;
    const TEXT: usize = 0x9000;

    /// A cell holding an avatar of size index `size` whose link is at word `slot`, as an
    /// `Arc<str>` (`arc`) or a plain string.
    fn avatar(size: u8, slot: usize, link: &str, arc: bool) -> Bytes {
        let mut m = Bytes::default();
        m.put_word(STATE, CELL as u64);
        m.put_word(CELL, 0);
        let avatar = CELL + AVATAR_AT;
        m.put(avatar, &[0u8; AVATAR_LEN]);
        m.put(avatar + SIZE_AT, &[size]);
        m.put_word(avatar + slot * 8, TEXT as u64);
        m.put_word(avatar + slot * 8 + 8, link.len() as u64);
        let at = if arc { TEXT + 16 } else { TEXT };
        m.put(TEXT, &[0u8; 16]);
        m.put(at, link.as_bytes());
        m
    }

    #[test]
    fn a_users_and_a_members_avatar_link_name_their_picture() {
        let p = picture_of(LINK).unwrap();
        assert_eq!((p.user, p.guild, p.kind), (USER, None, Kind::Avatar));
        assert_eq!(
            p.full,
            "https://cdn.discordapp.com/avatars/715548813896581222/a_0f9e.webp?size=4096"
        );
        let member =
            picture_of("https://cdn.discordapp.com/guilds/3/users/7/avatars/ab.png").unwrap();
        assert_eq!((member.user, member.guild), (7, Some(3)));
        assert_eq!(
            member.menu(),
            (
                "view_icons",
                "view_server_avatar",
                MenuClick::User {
                    user_id: 7,
                    guild_id: Some(3),
                    channel_id: None
                }
            )
        );
        for other in [
            "https://cdn.discordapp.com/embed/avatars/1.png",
            "https://cdn.discordapp.com/avatar-decoration-presets/a.png",
            "https://cdn.discordapp.com/icons/3/ab.png",
            "https://evil.example/avatars/1/ab.png",
            "https://cdn.discordapp.com/avatars/x/ab.png",
            "https://cdn.discordapp.com/avatars/1/ab.png\n",
        ] {
            assert_eq!(picture_of(other), None, "{other}");
        }
    }

    #[test]
    fn a_large_avatar_is_read_wherever_its_link_is() {
        for (slot, arc) in [(3, false), (20, true), (AVATAR_LEN / 8 - 3, false)] {
            let m = avatar(11, slot, LINK, arc);
            assert_eq!(read(&m, STATE).map(|p| p.user), Some(USER), "{slot} {arc}");
        }
    }

    #[test]
    fn small_borrowed_empty_or_linkless_avatars_are_left_alone() {
        // 40 px, as in chat.
        assert_eq!(read(&avatar(4, 3, LINK, false), STATE), None);
        // Not a size the table has.
        assert_eq!(read(&avatar(200, 3, LINK, false), STATE), None);
        let mut borrowed = avatar(11, 3, LINK, false);
        borrowed.put_word(CELL, u64::MAX);
        assert_eq!(read(&borrowed, STATE), None);
        let mut empty = avatar(11, 3, LINK, false);
        empty.put_word(CELL + AVATAR_AT, u64::MAX - 1);
        assert_eq!(read(&empty, STATE), None);
        let default = "https://cdn.discordapp.com/embed/avatars/1.png?size=160&x=yyyyyy";
        assert_eq!(read(&avatar(11, 3, default, false), STATE), None);
        assert_eq!(read(&Bytes::default(), STATE), None);
    }

    #[test]
    fn a_click_runs_the_plugins_entry_or_opens_the_browser() {
        let picture = picture_of(LINK).unwrap();
        let clicks = AvatarClicks::new();
        let key = clicks.key(&picture);
        let opened = Mutex::new(Vec::<String>::new());
        let open = |url: &str| opened.lock().unwrap().push(url.into());
        clicks.press(key, &open);
        clicks.press(key + 1, &open);
        assert_eq!(*opened.lock().unwrap(), vec![picture.full.clone()]);
        let ran = Arc::new(Mutex::new(Vec::new()));
        let sink = ran.clone();
        clicks.set_menu(Box::new(move |plugin, entry, click| {
            sink.lock().unwrap().push((plugin, entry, click));
        }));
        clicks.press(key, &open);
        assert_eq!(opened.lock().unwrap().len(), 1);
        assert_eq!(ran.lock().unwrap()[0].1, "view_avatar");
    }

    fn call(out: usize) -> RenderCall {
        RenderCall {
            view: View::Avatar,
            out,
            state: STATE,
            window: 0,
            cx: 0,
        }
    }

    #[test]
    fn a_large_avatar_is_wrapped_in_a_clickable_div_and_a_small_one_is_not() {
        let log: LogFn = Arc::new(|_| {});
        let original = [0x11usize, 0x22, 0x33, 0];
        for (size, wrapped) in [(11u8, true), (4, false)] {
            let mut out = original;
            let at = (&raw mut out) as usize;
            let mut m = avatar(size, 3, LINK, false);
            for (i, w) in original.iter().enumerate() {
                m.put_word(at + 8 * i, *w as u64);
            }
            // SAFETY: the stand-in builders over buffers of this test.
            let hook =
                unsafe { AvatarHook::new(m, stand_in::BUILDERS, AvatarClicks::new(), log.clone()) };
            stand_in::take();
            hook.before(&call(at));
            hook.after(&call(at));
            let calls = stand_in::take();
            assert_eq!(out != original, wrapped, "size {size}");
            if wrapped {
                // The client's element is moved into the new `div`.
                assert!(calls.iter().any(|c| matches!(
                    c,
                    stand_in::Call::Push {
                        child: [0x11, 0x22, 0x33, 0],
                        ..
                    }
                )));
            } else {
                assert!(calls.is_empty());
            }
        }
    }

    #[test]
    fn an_output_that_is_no_element_turns_the_surface_off_once() {
        let said = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = said.clone();
        let log: LogFn = Arc::new(move |l: &str| sink.lock().unwrap().push(l.into()));
        let m = avatar(11, 3, LINK, false);
        // SAFETY: the stand-in builders; `out` is not readable, so nothing is called.
        let hook = unsafe { AvatarHook::new(m, stand_in::BUILDERS, AvatarClicks::new(), log) };
        for _ in 0..2 {
            hook.before(&call(0xdead_0000));
            hook.after(&call(0xdead_0000));
        }
        assert_eq!(said.lock().unwrap().len(), 1);
        assert!(hook.off.load(Ordering::Acquire));
    }
}
