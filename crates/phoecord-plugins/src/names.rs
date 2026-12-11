//! What a user is called, and how their name is coloured, on each server (task 2.3.13): the
//! model the name plugins fill and the loader's name surfaces read.
//!
//! [`Names`] keeps, from the gateway only, each user's `username` and `global_name`, each
//! member's server nickname and roles, each server's roles (colour and position) and its owner.
//! [`ShowMeYourName`](crate::show_me_your_name) and [`ForceOwnerCrown`](crate::force_owner_crown)
//! both feed [`shared_names`] while either is on, so it is filled once whichever are on. Role
//! colours are kept for RoleColorEverywhere (task 3.2.3, after v1.0). The model only reads; ShowMeYourName rewrites the
//! nicknames the client is sent, after it has read the payload. Each nickname it writes is kept
//! ([`Names::mark_ours`]) and never read back as the user's own, so the model keeps the real one
//! whichever plugin reads the payload after it.
//!
//! Bounded: at most [`USERS`] users and [`MEMBERS`] memberships; the oldest go first. A new
//! session (`READY`) starts over.

use crate::state::{Bounded, Members, dispatch_data, is_one_of};
use phoecord_core::Val;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

/// The most users kept.
pub const USERS: usize = 20_000;
/// The most (server, user) memberships kept.
pub const MEMBERS: usize = 40_000;

/// The dispatches [`Names::observe`] reads.
pub const EVENTS: &[&str] = &[
    "READY",
    "READY_SUPPLEMENTAL",
    "GUILD_CREATE",
    "GUILD_UPDATE",
    "GUILD_DELETE",
    "GUILD_ROLE_CREATE",
    "GUILD_ROLE_UPDATE",
    "GUILD_ROLE_DELETE",
    "GUILD_MEMBER_ADD",
    "GUILD_MEMBER_UPDATE",
    "GUILD_MEMBER_REMOVE",
    "GUILD_MEMBERS_CHUNK",
    "GUILD_MEMBER_LIST_UPDATE",
    "MESSAGE_CREATE",
    "MESSAGE_UPDATE",
    "TYPING_START",
    "VOICE_STATE_UPDATE",
    "PRESENCE_UPDATE",
    "RELATIONSHIP_ADD",
];

/// Where a name is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    /// A message's author, above the message.
    Chat,
    /// A row of a server's member list.
    MemberList,
    /// An `@mention` inside a message.
    Mention,
    /// The header of a direct message.
    DmHeader,
}

/// A user's own names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct User {
    pub username: String,
    /// The display name set on the account; `None` when there is none.
    pub global_name: Option<String>,
}

/// What a user is called in one place: their own names and, on a server, their nickname there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Who {
    pub user: User,
    pub nick: Option<String>,
}

impl Who {
    /// The name Discord shows: the nickname, else the display name, else the username.
    pub fn shown(&self) -> &str {
        self.nick
            .as_deref()
            .or(self.user.global_name.as_deref())
            .unwrap_or(&self.user.username)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Role {
    /// `0xRRGGBB`; `0` is no colour of its own.
    color: u32,
    position: i64,
}

#[derive(Debug, Default)]
struct Server {
    owner: Option<u64>,
    roles: HashMap<u64, Role>,
}

#[derive(Clone, Debug, Default)]
struct Member {
    nick: Option<String>,
    /// `None` until a member object with `roles` was seen.
    roles: Option<Vec<u64>>,
}

struct State {
    users: Bounded<u64, User>,
    /// Each user's avatar hash, for the typing line's avatars (TypingTweaks, 2.3.15).
    avatars: Bounded<u64, String>,
    members: Bounded<(u64, u64), Member>,
    servers: HashMap<u64, Server>,
    /// The signed-in user (`READY`'s `user`): a server the REST list calls `owner: true` is theirs.
    me: Option<u64>,
    /// The nicknames ShowMeYourName wrote into the traffic, by [`ours`]: not the users' own.
    ours: Bounded<u64, ()>,
}

impl Default for State {
    fn default() -> Self {
        State {
            users: Bounded::new(USERS),
            avatars: Bounded::new(USERS),
            members: Bounded::new(MEMBERS),
            servers: HashMap::new(),
            me: None,
            ours: Bounded::new(USERS),
        }
    }
}

impl State {
    fn user(&mut self, u: &Val) {
        let Some(id) = u.id_at(&["id"]) else { return };
        let Some(username) = u.str_at(&["username"]).filter(|s| !s.is_empty()) else {
            return;
        };
        let global_name = u
            .str_at(&["global_name"])
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        match u.str_at(&["avatar"]).filter(|h| plausible_hash(h)) {
            Some(hash) => self.avatars.insert(id, hash.to_string()),
            // `null`: the default avatar. A user object without the field says nothing.
            None if u.get("avatar").is_some() => {
                self.avatars.remove(&id);
            }
            None => {}
        }
        self.users.insert(
            id,
            User {
                username: username.to_string(),
                global_name,
            },
        );
    }

    fn member(&mut self, guild: u64, user: u64, m: &Val) {
        if let Some(u) = m.get("user") {
            self.user(u);
        }
        let entry = self.members.or_default((guild, user));
        if let Some(nick) = m.get("nick") {
            let nick = nick.as_str().filter(|s| !s.is_empty());
            // A nickname ShowMeYourName wrote says nothing new: keep the real one.
            if nick.is_none_or(|n| self.ours.get(&ours(n)).is_none()) {
                entry.nick = nick.map(str::to_string);
            }
        }
        if let Some(roles) = m.get("roles") {
            entry.roles = Some(roles.as_list().iter().filter_map(Val::snowflake).collect());
        }
    }

    fn role(&mut self, guild: u64, r: &Val) {
        let Some(id) = r.id_at(&["id"]) else { return };
        let color = r
            .at(&["colors", "primary_color"])
            .or_else(|| r.get("color"))
            .and_then(Val::as_i64)
            .and_then(|c| u32::try_from(c).ok())
            .unwrap_or(0);
        let position = r.get("position").and_then(Val::as_i64).unwrap_or(0);
        self.servers
            .entry(guild)
            .or_default()
            .roles
            .insert(id, Role { color, position });
    }

    /// A server from `READY`, `GUILD_CREATE`, `GUILD_UPDATE` or a REST answer. The owner is
    /// `properties.owner_id` (the new object shape), `owner_id` (the old one and REST's), a
    /// `guild` wrapper around either, or, in `GET /users/@me/guilds`, `owner: true` (the signed-in
    /// user).
    fn server(&mut self, g: &Val) {
        if let Some(inner) = g.get("guild").filter(|inner| inner.get("id").is_some()) {
            return self.server(inner);
        }
        let Some(id) = g.id_at(&["id"]) else { return };
        let owner = g
            .id_at(&["properties", "owner_id"])
            .or_else(|| g.id_at(&["owner_id"]))
            .or_else(|| {
                (g.get("owner").and_then(Val::as_bool) == Some(true))
                    .then_some(self.me)
                    .flatten()
            });
        // An unavailable server says nothing about itself.
        if owner.is_none() && g.get("roles").is_none() {
            return;
        }
        let server = self.servers.entry(id).or_default();
        server.owner = owner.or(server.owner);
        if let Some(roles) = g.get("roles") {
            server.roles.clear();
            for r in roles.as_list() {
                self.role(id, r);
            }
        }
    }

    /// Learns the owner of `id` from a REST answer, creating the server's entry.
    fn owner_only(&mut self, id: u64, owner: u64) {
        self.servers.entry(id).or_default().owner = Some(owner);
    }

    fn forget_server(&mut self, id: u64) {
        self.servers.remove(&id);
        self.members.retain(|&(guild, _)| guild != id);
    }

    fn observe(&mut self, name: &str, d: &Val) {
        if name == "READY" {
            *self = State::default();
            if let Some(u) = d.get("user") {
                self.user(u);
                self.me = u.id_at(&["id"]);
            }
            for u in d.get("users").map(Val::as_list).unwrap_or(&[]) {
                self.user(u);
            }
            for r in d.get("relationships").map(Val::as_list).unwrap_or(&[]) {
                if let Some(u) = r.get("user") {
                    self.user(u);
                }
            }
        }
        match name {
            "READY" | "READY_SUPPLEMENTAL" => {
                for g in d.get("guilds").map(Val::as_list).unwrap_or(&[]) {
                    self.server(g);
                }
            }
            "GUILD_CREATE" | "GUILD_UPDATE" => self.server(d),
            "GUILD_DELETE" => {
                // `unavailable` is an outage, not a leave: keep what is known.
                if d.get("unavailable").and_then(Val::as_bool) != Some(true)
                    && let Some(id) = d.id_at(&["id"])
                {
                    self.forget_server(id);
                }
            }
            "GUILD_ROLE_CREATE" | "GUILD_ROLE_UPDATE" => {
                if let (Some(guild), Some(role)) = (d.id_at(&["guild_id"]), d.get("role")) {
                    self.role(guild, role);
                }
            }
            "GUILD_ROLE_DELETE" => {
                if let (Some(guild), Some(role)) = (d.id_at(&["guild_id"]), d.id_at(&["role_id"]))
                    && let Some(server) = self.servers.get_mut(&guild)
                {
                    server.roles.remove(&role);
                }
            }
            "GUILD_MEMBER_REMOVE" => {
                if let (Some(guild), Some(user)) =
                    (d.id_at(&["guild_id"]), d.id_at(&["user", "id"]))
                {
                    self.members.remove(&(guild, user));
                }
            }
            "MESSAGE_CREATE" | "MESSAGE_UPDATE" => {
                if let Some(u) = d.get("author") {
                    self.user(u);
                }
                // A mention in a server carries the member too.
                let guild = d.id_at(&["guild_id"]);
                for m in d.get("mentions").map(Val::as_list).unwrap_or(&[]) {
                    self.user(m);
                    if let (Some(guild), Some(user), Some(member)) =
                        (guild, m.id_at(&["id"]), m.get("member"))
                    {
                        self.member(guild, user, member);
                    }
                }
            }
            "PRESENCE_UPDATE" | "RELATIONSHIP_ADD" => {
                // A presence's user is often only an id; `user` learns nothing then.
                if let Some(u) = d.get("user") {
                    self.user(u);
                }
            }
            _ => {}
        }
        Members::each(name, d, |guild, user, m| self.member(guild, user, m));
    }
}

/// The settings of the name plugins, as each last read its own; `None` before it ran.
#[derive(Clone, Copy, Debug, Default)]
struct Options {
    show_me_your_name: Option<crate::show_me_your_name::Options>,
}

/// The names, nicknames, role colours and owners the gateway told, and the name plugins'
/// settings.
#[derive(Default)]
pub struct Names {
    state: Mutex<State>,
    options: Mutex<Options>,
}

impl Names {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn options(&self) -> MutexGuard<'_, Options> {
        self.options.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// ShowMeYourName's settings, as it last read them; `None` before it ran.
    pub fn show_me_your_name(&self) -> Option<crate::show_me_your_name::Options> {
        self.options().show_me_your_name
    }

    pub(crate) fn set_show_me_your_name(&self, options: crate::show_me_your_name::Options) {
        self.options().show_me_your_name = Some(options);
    }

    /// Reads one dispatch (`payload` as the gateway sent it, or its `d`).
    pub fn observe(&self, name: &str, payload: &Val) {
        if is_one_of(name, EVENTS) {
            self.lock().observe(name, dispatch_data(payload));
        }
    }

    /// What `user` is called, on server `guild` (its nickname there) or anywhere (`None`).
    /// `None` when the user was never seen.
    pub fn who(&self, guild: Option<u64>, user: u64) -> Option<Who> {
        let state = self.lock();
        let own = state.users.get(&user)?.clone();
        let nick = guild
            .and_then(|g| state.members.get(&(g, user)))
            .and_then(|m| m.nick.clone());
        Some(Who { user: own, nick })
    }

    /// `user`'s avatar hash (`a_` first when animated); `None` for the default avatar or a user
    /// never seen.
    pub fn avatar(&self, user: u64) -> Option<String> {
        self.lock().avatars.get(&user).cloned()
    }

    /// The colour of `user`'s highest role on `guild` that has one, as `0xRRGGBB`; `None` when
    /// none of their roles has a colour, or their roles are not known.
    pub fn role_color(&self, guild: u64, user: u64) -> Option<u32> {
        let state = self.lock();
        let roles = state.members.get(&(guild, user))?.roles.as_ref()?;
        let server = state.servers.get(&guild)?;
        roles
            .iter()
            .filter_map(|id| server.roles.get(id).map(|r| (r.position, *id, r.color)))
            .filter(|&(_, _, color)| color != 0)
            // Highest position first; equal positions: the lower id is higher, as Discord sorts.
            .max_by_key(|&(position, id, _)| (position, std::cmp::Reverse(id)))
            .map(|(_, _, color)| color)
    }

    /// Keeps `nick` as one ShowMeYourName wrote into the traffic, so it is never read back as a
    /// user's own nickname.
    pub(crate) fn mark_ours(&self, nick: &str) {
        self.lock().ours.insert(ours(nick), ());
    }

    /// `user`'s own nickname on `guild` (`Some(None)`: none); `None` when that membership is not
    /// known.
    pub(crate) fn real_nick(&self, guild: u64, user: u64) -> Option<Option<String>> {
        self.lock()
            .members
            .get(&(guild, user))
            .map(|m| m.nick.clone())
    }

    /// Whether `nick` is one ShowMeYourName wrote.
    pub(crate) fn is_ours(&self, nick: &str) -> bool {
        self.lock().ours.get(&ours(nick)).is_some()
    }

    /// Records `owner` as the owner of `guild`, as told by something other than a gateway event
    /// the model reads (the proxy's answer to the loader, which cannot read REST answers).
    pub fn set_owner(&self, guild: u64, owner: u64) {
        self.lock().owner_only(guild, owner);
    }

    /// Whether `user` owns server `guild`; `false` when the owner is not known.
    pub fn is_owner(&self, guild: u64, user: u64) -> bool {
        self.owner(guild) == Some(user)
    }

    /// Who owns server `guild`, when the gateway (or a REST answer) has said so.
    pub fn owner(&self, guild: u64) -> Option<u64> {
        self.lock().servers.get(&guild).and_then(|s| s.owner)
    }

    /// Why [`Names::owner`] is `None` for `guild`, for `loader.log`: whether the server was seen
    /// at all.
    pub fn owner_missing(&self, guild: u64) -> &'static str {
        match self.lock().servers.get(&guild) {
            None => "the server was never in READY or a GUILD_CREATE the model read",
            Some(_) => "the server was seen, but its object has no owner_id",
        }
    }

    /// Whether [`Names::observe_rest`] reads this REST answer: a server (`GET /guilds/{id}`) or the
    /// signed-in user's servers (`GET /users/@me/guilds`).
    pub fn reads_rest(method: &str, route: &str) -> bool {
        method == "GET" && (guild_route(route).is_some() || is_my_guilds(route))
    }

    /// Reads a REST answer for [`Names::reads_rest`]: the last resort for a server whose owner the
    /// gateway never told.
    pub fn observe_rest(&self, method: &str, route: &str, body: &Val) {
        if method != "GET" {
            return;
        }
        let mut state = self.lock();
        if let Some(id) = guild_route(route) {
            if let Some(owner) = body.id_at(&["owner_id"]) {
                state.owner_only(id, owner);
            }
        } else if is_my_guilds(route) {
            for g in body.as_list() {
                let (Some(id), Some(me)) = (g.id_at(&["id"]), state.me) else {
                    continue;
                };
                if let Some(owner) = g.id_at(&["owner_id"]) {
                    state.owner_only(id, owner);
                } else if g.get("owner").and_then(Val::as_bool) == Some(true) {
                    state.owner_only(id, me);
                }
            }
        }
    }
}

/// `/guilds/{id}` (a query is already cut off): the server's id.
fn guild_route(route: &str) -> Option<u64> {
    route
        .split('?')
        .next()?
        .trim_end_matches('/')
        .strip_prefix("/guilds/")?
        .parse()
        .ok()
}

fn is_my_guilds(route: &str) -> bool {
    route
        .split('?')
        .next()
        .is_some_and(|r| r.trim_end_matches('/') == "/users/@me/guilds")
}

/// The key a nickname ShowMeYourName wrote is kept by.
fn ours(nick: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    nick.hash(&mut h);
    h.finish()
}

/// An avatar hash as Discord writes one: 32 hex digits, `a_` first when animated. Anything else
/// is never put into a CDN address.
fn plausible_hash(hash: &str) -> bool {
    let hex = hash.strip_prefix("a_").unwrap_or(hash);
    hex.len() == 32 && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The model the built-in name plugins fill, which the loader's name surfaces read.
pub fn shared_names() -> Arc<Names> {
    static SHARED: OnceLock<Arc<Names>> = OnceLock::new();
    SHARED.get_or_init(Arc::default).clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::j;

    const G: u64 = 100_000_000_000_000_001;
    const ALICE: u64 = 200_000_000_000_000_001;
    const BOB: u64 = 200_000_000_000_000_002;

    fn ready() -> Val {
        j(&format!(
            r#"{{"user":{{"id":"{ALICE}","username":"alice","global_name":"Alice"}},
               "guilds":[{{"id":"{G}","properties":{{"owner_id":"{BOB}"}},
                 "roles":[{{"id":"{G}","color":0,"position":0}},
                          {{"id":"301","color":16711680,"position":2}},
                          {{"id":"302","colors":{{"primary_color":255}},"position":5}},
                          {{"id":"303","color":0,"position":9}}],
                 "members":[{{"user":{{"id":"{BOB}","username":"bob","global_name":null}},
                              "nick":"Bobby","roles":["301","302","303"]}}]}}]}}"#
        ))
    }

    #[test]
    fn ready_gives_names_nicknames_the_highest_coloured_role_and_the_owner() {
        let names = Names::default();
        names.observe("READY", &ready());

        let bob = names.who(Some(G), BOB).unwrap();
        assert_eq!(bob.user.username, "bob");
        assert_eq!(bob.user.global_name, None);
        assert_eq!(bob.nick.as_deref(), Some("Bobby"));
        assert_eq!(bob.shown(), "Bobby");
        assert_eq!(names.who(None, BOB).unwrap().shown(), "bob");
        assert_eq!(names.who(None, ALICE).unwrap().shown(), "Alice");

        // 303 is higher but has no colour; 302 (blue) is above 301 (red).
        assert_eq!(names.role_color(G, BOB), Some(0x0000ff));
        assert_eq!(names.role_color(G, ALICE), None, "roles not known");
        assert!(names.is_owner(G, BOB));
        assert!(!names.is_owner(G, ALICE));
    }

    #[test]
    fn member_and_role_updates_apply_and_a_left_server_is_forgotten() {
        let names = Names::default();
        names.observe("READY", &ready());
        names.observe(
            "GUILD_MEMBER_UPDATE",
            &j(&format!(
                r#"{{"guild_id":"{G}","user":{{"id":"{BOB}","username":"bob"}},"nick":null,"roles":["301"]}}"#
            )),
        );
        assert_eq!(names.who(Some(G), BOB).unwrap().nick, None);
        assert_eq!(names.role_color(G, BOB), Some(0xff0000));

        names.observe(
            "GUILD_ROLE_UPDATE",
            &j(&format!(
                r#"{{"guild_id":"{G}","role":{{"id":"301","color":65280,"position":2}}}}"#
            )),
        );
        assert_eq!(names.role_color(G, BOB), Some(0x00ff00));
        names.observe(
            "GUILD_ROLE_DELETE",
            &j(&format!(r#"{{"guild_id":"{G}","role_id":"301"}}"#)),
        );
        assert_eq!(names.role_color(G, BOB), None);

        names.observe(
            "GUILD_DELETE",
            &j(&format!(r#"{{"id":"{G}","unavailable":true}}"#)),
        );
        assert!(names.is_owner(G, BOB), "an outage keeps the server");
        names.observe("GUILD_DELETE", &j(&format!(r#"{{"id":"{G}"}}"#)));
        assert!(!names.is_owner(G, BOB));
        assert_eq!(names.who(Some(G), BOB).unwrap().nick, None);
    }

    #[test]
    fn a_mention_in_a_server_message_teaches_the_member() {
        let names = Names::default();
        names.observe(
            "MESSAGE_CREATE",
            &j(&format!(
                r#"{{"guild_id":"{G}","author":{{"id":"{ALICE}","username":"alice"}},
                   "mentions":[{{"id":"{BOB}","username":"bob","member":{{"nick":"B","roles":[]}}}}]}}"#
            )),
        );
        assert_eq!(names.who(Some(G), ALICE).unwrap().shown(), "alice");
        assert_eq!(names.who(Some(G), BOB).unwrap().shown(), "B");
    }

    #[test]
    fn an_avatar_hash_is_kept_only_when_it_looks_like_one() {
        let names = Names::default();
        let hash = "0123456789abcdef0123456789abcdef";
        let user = |avatar: &str| {
            j(&format!(
                r#"{{"guild_id":"{G}","author":{{"id":"{ALICE}","username":"alice","avatar":{avatar}}}}}"#
            ))
        };
        names.observe("MESSAGE_CREATE", &user(&format!(r#""a_{hash}""#)));
        assert_eq!(names.avatar(ALICE), Some(format!("a_{hash}")));
        names.observe("MESSAGE_CREATE", &user(r#""../../evil""#));
        assert_eq!(names.avatar(ALICE), None, "not a hash: dropped, never kept");
        names.observe("MESSAGE_CREATE", &user(&format!(r#""{hash}""#)));
        names.observe("MESSAGE_CREATE", &user("null"));
        assert_eq!(names.avatar(ALICE), None, "null is the default avatar");
        assert_eq!(names.avatar(BOB), None);
    }

    #[test]
    fn a_new_session_starts_over() {
        let names = Names::default();
        names.observe("READY", &ready());
        names.observe(
            "READY",
            &j(&format!(
                r#"{{"user":{{"id":"{ALICE}","username":"alice"}}}}"#
            )),
        );
        assert!(names.who(None, BOB).is_none());
        assert!(!names.is_owner(G, BOB));
    }

    #[test]
    fn every_name_plugin_asks_for_the_gateway_and_its_events() {
        use phoecord_core::{EventKind, Plugin};
        let model = Arc::new(Names::default());
        let plugins: [Box<dyn Plugin>; 2] = [
            Box::new(crate::show_me_your_name::ShowMeYourName::with_model(
                model.clone(),
            )),
            Box::new(crate::force_owner_crown::ForceOwnerCrown::with_model(model)),
        ];
        for p in &plugins {
            assert!(
                p.wants_gateway(),
                "{}: else the model stays empty",
                p.manifest().id
            );
            for name in EVENTS {
                assert!(p.wants(&EventKind::Dispatch { name }));
            }
        }
    }
}
