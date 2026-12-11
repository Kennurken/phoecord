//! PermissionsViewer's button beside the client's own role pills (P.1), on the view-render wrap of
//! 2.3.10.
//!
//! Vencord puts a shield button after the roles of a member's profile; a click opens the member's
//! permissions. Phoenix builds the roles section of a profile with one function, the builder that
//! loads "Collapse Roles" ([`View::ProfileRoles`], signature `profile_roles_render`). It is no view
//! render but has a render's first arguments: `out`, then the `ProfileView` being drawn.
//!
//! * **Whose roles:** the `ProfileView` keeps the viewed user's id where the running build's
//!   layout says (`view_layout::current().profile_user`: `0x1018` on 0.1.0.2208, checked live on
//!   the member popout; `0x10a0` on 0.1.0.2498); a value that is no snowflake draws nothing. The server is the one the
//!   client's profile request named ([`crate::hooks::profile::seen`]); without one, nothing.
//! * **Drawing:** the builder writes the section's `AnyElement` (three words) and a flag byte at
//!   `+0x18` to `out`. After it, the section and a "🛡" button go into a row `div`, written over
//!   the three words; the flag stays as the builder left it.
//! * **A click** runs PermissionsViewer's user menu entry ("View Permissions"), which opens the
//!   member's window, through the profile's menu runner, on a thread of its own.
//!
//! Static RE on 0.1.0.2498 (the builder at 0x14215c8f2, its caller passing the `ProfileView`
//! that the profile header also reads at `+0x2ce1`, the output's layout). Not run on Phoenix
//! (2.5.1): the row's look beside the section wants a live look.

use crate::found::View;
use crate::hooks::abi::Memory;
use crate::hooks::element::{Block, Builders, Child, Click, ElementError, intern};
use crate::hooks::guard::LogFn;
use crate::hooks::profile::{ProfileMenu, is_snowflake};
use crate::hooks::style::{Align, Direction, Edges, Style};
use crate::hooks::view_wrap::{RenderCall, ViewHook, ViewHooks};
use crate::ui::actions::Actions;
use phoecord_transport::menu::MenuClick;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

/// The click keys of the buttons.
pub const ROLE_KEYS: usize = crate::hooks::click::ROUTED_KEYS + (8 << 20);
/// The button's text: Vencord's shield.
pub const LABEL: &str = "🛡";
/// The words of the section's element the builder writes; its flag byte follows them.
const ELEMENT_WORDS: usize = 3;

/// The member whose permissions a button opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Member {
    pub user: u64,
    pub guild: u64,
}

impl Member {
    /// PermissionsViewer's user menu entry for this member.
    pub fn menu(self) -> (&'static str, &'static str, MenuClick) {
        (
            "permissions_viewer",
            phoecord_plugins::permissions_viewer::MENU_USER,
            MenuClick::User {
                user_id: self.user,
                guild_id: Some(self.guild),
                channel_id: None,
            },
        )
    }
}

/// The member whose profile `view` (a `ProfileView`) shows, its id at `user_at` in the view (the
/// running build's, `view_layout::current().profile_user`; 0 when not decoded), with the server
/// `guild_of` names for that user, when the id is a snowflake at `now_ms`.
pub fn member(
    mem: &dyn Memory,
    view: usize,
    user_at: usize,
    now_ms: u64,
    guild_of: impl Fn(u64) -> Option<u64>,
) -> Option<Member> {
    if user_at == 0 {
        return None;
    }
    let user = mem.word(view.checked_add(user_at)?)? as u64;
    if !is_snowflake(user, now_ms) {
        return None;
    }
    Some(Member {
        user,
        guild: guild_of(user)?,
    })
}

/// The server the client's profile request for `user` named.
fn profile_guild(user: u64) -> Option<u64> {
    crate::hooks::profile::seen()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .facts(user)?
        .guild
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// The click keys and the members they open, shared by the draws and the clicks.
#[derive(Default)]
pub struct RoleClicks {
    actions: Mutex<Actions<Member>>,
    menu: OnceLock<ProfileMenu>,
}

impl RoleClicks {
    pub fn new() -> Arc<RoleClicks> {
        Arc::default()
    }

    /// Runs PermissionsViewer's entry through `menu` from now on. The first one set stays.
    pub fn set_menu(&self, menu: ProfileMenu) {
        let _ = self.menu.set(menu);
    }

    pub fn has_menu(&self) -> bool {
        self.menu.get().is_some()
    }

    fn key(&self, member: &Member) -> usize {
        self.actions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .key(member)
    }

    /// The click of `key` (less [`ROLE_KEYS`]).
    pub fn press(&self, key: usize) {
        let member = self
            .actions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .copied();
        if let (Some(member), Some(menu)) = (member, self.menu.get()) {
            let (plugin, entry, click) = member.menu();
            menu(plugin, entry, click);
        }
    }

    /// Routes the buttons' clicks here.
    pub fn route(self: &Arc<RoleClicks>) -> bool {
        let clicks = self.clone();
        crate::hooks::click::route(ROLE_KEYS, move |key, _app| clicks.press(key))
    }
}

/// The button surface.
pub struct RoleButton<M> {
    memory: M,
    builders: Builders,
    clicks: Arc<RoleClicks>,
    log: LogFn,
    off: AtomicBool,
}

impl<M: Memory + Send + Sync + 'static> RoleButton<M> {
    /// # Safety
    /// `builders` must be the client's own functions (with the text, style, layout and click
    /// functions), and the hook may run only around the roles section's builder, on the thread
    /// that draws it, with the [`RenderCall`] of that call.
    pub unsafe fn new(
        memory: M,
        builders: Builders,
        clicks: Arc<RoleClicks>,
        log: LogFn,
    ) -> RoleButton<M> {
        RoleButton {
            memory,
            builders,
            clicks,
            log,
            off: AtomicBool::new(false),
        }
    }

    fn turn_off(&self, why: &str) {
        if !self.off.swap(true, Ordering::AcqRel) {
            (self.log)(&format!("role pills button: off ({why})"));
        }
    }

    /// The section's element at `out`, as a [`Child::Ready`] (its fourth word zero).
    fn section(&self, out: usize) -> Result<[usize; 4], ElementError> {
        let mut words = [0usize; 4];
        for (i, word) in words.iter_mut().take(ELEMENT_WORDS).enumerate() {
            *word = self
                .memory
                .word(out + 8 * i)
                .ok_or(ElementError::Unreadable)?;
        }
        if words[..ELEMENT_WORDS].contains(&0) {
            return Err(ElementError::NotAnElement);
        }
        Ok(words)
    }

    /// # Safety
    /// As [`RoleButton::new`], right after the builder wrote `out`.
    unsafe fn draw(&self, out: usize, member: Member) -> Result<(), ElementError> {
        let section = self.section(out)?;
        let key = self.clicks.key(&member);
        let Some(id) = intern(&format!("phoecord-role-perms-{key}")) else {
            return Ok(());
        };
        let button = Block {
            style: Style {
                padding: Some(Edges {
                    top: 2.0,
                    right: 6.0,
                    bottom: 2.0,
                    left: 6.0,
                }),
                radius: Some(4.0),
                ..Style::default()
            },
            click: Some(Click {
                id,
                key: ROLE_KEYS + key,
            }),
            children: &[Child::Text(LABEL)],
            ..Block::default()
        };
        // SAFETY: forwarded from the caller's contract.
        let button = unsafe { self.builders.block(&button)? };
        if !button.clickable {
            return Ok(());
        }
        let row = Block {
            style: Style {
                flex: Some(Direction::Row),
                align: Some(Align::Start),
                gap: Some(6.0),
                ..Style::default()
            },
            children: &[Child::Ready(section), button.element],
            ..Block::default()
        };
        // SAFETY: forwarded from the caller's contract; the section is moved into the row once.
        let row = unsafe { self.builders.block(&row)? };
        let Child::Ready(words) = row.element else {
            return Err(ElementError::NotAnElement);
        };
        // SAFETY: `out` holds the section's three words the builder wrote and its caller owns;
        // the section now lives in the row, so they are written over without being dropped. The
        // flag byte past them is left alone.
        unsafe { (out as *mut [usize; ELEMENT_WORDS]).write([words[0], words[1], words[2]]) };
        Ok(())
    }
}

impl<M: Memory + Send + Sync + 'static> ViewHook for RoleButton<M> {
    fn after(&self, call: &RenderCall) {
        if self.off.load(Ordering::Acquire) || !self.clicks.has_menu() {
            return;
        }
        let Some(member) = member(
            &self.memory,
            call.state,
            crate::hooks::view_layout::current().profile_user,
            now_ms(),
            profile_guild,
        ) else {
            return;
        };
        // SAFETY: what `new` requires, right after the builder wrote `out`.
        if let Err(e) = unsafe { self.draw(call.out, member) } {
            self.turn_off(match e {
                ElementError::Unreadable => "the section cannot be read",
                ElementError::NotAnElement => "the section is not an element",
                ElementError::NoText => "no text element",
            });
        }
    }
}

/// Registers the surface on [`View::ProfileRoles`].
///
/// # Safety
/// As [`RoleButton::new`].
pub unsafe fn add<M: Memory + Send + Sync + 'static>(
    hooks: &mut ViewHooks,
    memory: M,
    builders: Builders,
    clicks: Arc<RoleClicks>,
    log: LogFn,
) {
    // SAFETY: forwarded from the caller's contract.
    let hook = unsafe { RoleButton::new(memory, builders, clicks, log) };
    hooks.add(View::ProfileRoles, hook);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::profile::USER_ID_OFFSET;
    use std::collections::HashMap;

    /// 2026-12-10 in Unix milliseconds.
    const NOW: u64 = 1_796_860_800_000;
    const USER: u64 = 715_548_813_896_581_222;
    const VIEW: usize = 0x10_000;

    #[derive(Default)]
    struct Bytes(HashMap<usize, u8>);

    impl Memory for Bytes {
        fn read(&self, at: usize, out: &mut [u8]) -> bool {
            for (i, b) in out.iter_mut().enumerate() {
                match self.0.get(&(at + i)) {
                    Some(v) => *b = *v,
                    None => return false,
                }
            }
            true
        }
    }

    fn view(user: u64) -> Bytes {
        let mut mem = Bytes::default();
        for (i, b) in user.to_le_bytes().into_iter().enumerate() {
            mem.0.insert(VIEW + USER_ID_OFFSET + i, b);
        }
        mem
    }

    #[test]
    fn the_member_is_the_viewed_user_in_the_profile_server() {
        let got = member(&view(USER), VIEW, USER_ID_OFFSET, NOW, |u| {
            (u == USER).then_some(3)
        });
        assert_eq!(
            got,
            Some(Member {
                user: USER,
                guild: 3
            })
        );
    }

    #[test]
    fn no_snowflake_or_no_server_draws_nothing() {
        assert_eq!(
            member(&view(42), VIEW, USER_ID_OFFSET, NOW, |_| Some(3)),
            None
        );
        assert_eq!(
            member(&view(USER), VIEW, USER_ID_OFFSET, NOW, |_| None),
            None
        );
        assert_eq!(
            member(&Bytes::default(), VIEW, USER_ID_OFFSET, NOW, |_| Some(3)),
            None
        );
        // A build whose profile layout was not decoded reads nothing.
        assert_eq!(member(&view(USER), VIEW, 0, NOW, |_| Some(3)), None);
    }

    #[test]
    fn a_click_runs_permissions_viewers_user_entry() {
        let (plugin, entry, click) = Member {
            user: USER,
            guild: 3,
        }
        .menu();
        assert_eq!(plugin, "permissions_viewer");
        assert_eq!(entry, phoecord_plugins::permissions_viewer::MENU_USER);
        assert_eq!(
            click,
            MenuClick::User {
                user_id: USER,
                guild_id: Some(3),
                channel_id: None,
            }
        );
    }

    #[test]
    fn clicks_go_to_the_menu_once_it_is_set() {
        let clicks = RoleClicks::new();
        let member = Member {
            user: USER,
            guild: 3,
        };
        let key = clicks.key(&member);
        clicks.press(key);
        let ran = Arc::new(Mutex::new(Vec::new()));
        let seen = ran.clone();
        clicks.set_menu(Box::new(move |plugin, entry, click| {
            seen.lock().unwrap().push((plugin, entry, click));
        }));
        assert!(clicks.has_menu());
        clicks.press(key);
        clicks.press(key + 1);
        assert_eq!(ran.lock().unwrap().len(), 1);
    }

    #[test]
    fn the_keys_are_their_own() {
        for other in [
            crate::hooks::avatar::AVATAR_KEYS,
            crate::hooks::profile::PROFILE_KEYS,
            crate::hooks::message_click::ROW_CLICK_KEYS,
            crate::hooks::server_list::RAIL_KEYS,
            crate::hooks::spotify_player::SPOTIFY_KEYS,
        ] {
            assert_ne!(ROLE_KEYS, other);
        }
    }
}
