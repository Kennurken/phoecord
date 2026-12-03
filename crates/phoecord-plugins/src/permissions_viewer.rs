//! PermissionsViewer: what a user, a channel or a server's roles are allowed to do (Vencord:
//! PermissionsViewer).
//!
//! Adapted from Vencord `src/plugins/permissionsViewer/` (`index.tsx`, `utils.ts`,
//! `components/UserPermissions.tsx`, `components/RolesAndUsersPermissions.tsx`; GPL-3.0-or-later,
//! Copyright (c) 2023 Vendicated and contributors; authors Nuckyz, Ven), and from the permission
//! rules Discord documents. Servers, roles, channels and their overwrites come from `READY` and the
//! guild, role, channel and thread events; a member's roles from every member object the client
//! receives (member events and lists, messages, voice states, typing) and from the answer to
//! `GET /users/{id}/profile`. Traffic is never changed.
//!
//! # For a UI (task 2.4.9)
//!
//! [`Permissions`] answers the plugin's three views and one question:
//!
//! * [`Permissions::user`]: the popout ("Granted by": each permission the member has, with the
//!   role that gives it) and the roles behind it, which are also the modal's list;
//! * [`Permissions::roles`]: a server's roles, each with every permission allowed or denied;
//! * [`Permissions::channel`]: a channel's overwrites, each with what it allows and denies;
//! * [`Permissions::effective`]: what a member can actually do in a server or a channel, by
//!   Discord's rules (owner, administrator, overwrites). A timeout is not counted.
//!
//! A permission is its bit number; [`permission_id`] names it. The built-in plugin fills
//! [`shared_permissions`], and only while it is on. A member whose roles nothing has told is
//! unknown (`None`), never "no roles". At most 20 000 members are kept, yours always.
//!
//! Setting (`[plugins.permissions_viewer]`): `permissionsSortOrder` (`0` the highest role that
//! gives a permission is named, `1` the lowest), as in Vencord.
//!
//! # Windows (task 2.4.10)
//!
//! Where the host draws modals, Vencord's menu entries open the views as one: "Permissions" in a
//! user's menu (the popout: owner, "granted by" and the roles), "Server Permissions" in a server's
//! (each role and what it allows) and "Channel Permissions" in a channel's (each overwrite, what
//! it allows and denies). A permission is named from Discord's id (`MANAGE_MESSAGES` is "Manage
//! Messages"). Elsewhere, or for what is not known yet, a notification says so.
//!
//! Not ported: the button beside the roles, role icons, and Vencord's request for the members
//! named by a channel's overwrites (the plugin sends nothing).

use crate::state::{Bounded, Members, Users, dispatch_data, is_one_of, patch_text};
use phoecord_core::modal::{MAX_PARTS, MAX_TEXT};
use phoecord_core::route::query_pairs;
use phoecord_core::{
    Event, EventKind, Host, Manifest, MenuEntry, MenuKind, Modal, ModalButton, ModalItem, Plugin,
    UiEvent, Val, Verdict,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

const PLUGIN_ID: &str = "permissions_viewer";
const EVENTS: &[&str] = &[
    "READY",
    "READY_SUPPLEMENTAL",
    "GUILD_CREATE",
    "GUILD_UPDATE",
    "GUILD_DELETE",
    "GUILD_ROLE_CREATE",
    "GUILD_ROLE_UPDATE",
    "GUILD_ROLE_DELETE",
    "CHANNEL_CREATE",
    "CHANNEL_UPDATE",
    "CHANNEL_DELETE",
    "THREAD_CREATE",
    "THREAD_UPDATE",
    "THREAD_DELETE",
    "THREAD_LIST_SYNC",
    "GUILD_MEMBER_ADD",
    "GUILD_MEMBER_UPDATE",
    "GUILD_MEMBER_REMOVE",
    "GUILD_MEMBERS_CHUNK",
    "GUILD_MEMBER_LIST_UPDATE",
    "MESSAGE_CREATE",
    "TYPING_START",
    "VOICE_STATE_UPDATE",
];
const MEMBERS: usize = 20_000;

/// Discord's permission bits and their names.
const NAMES: &[(u8, &str)] = &[
    (0, "CREATE_INSTANT_INVITE"),
    (1, "KICK_MEMBERS"),
    (2, "BAN_MEMBERS"),
    (3, "ADMINISTRATOR"),
    (4, "MANAGE_CHANNELS"),
    (5, "MANAGE_GUILD"),
    (6, "ADD_REACTIONS"),
    (7, "VIEW_AUDIT_LOG"),
    (8, "PRIORITY_SPEAKER"),
    (9, "STREAM"),
    (10, "VIEW_CHANNEL"),
    (11, "SEND_MESSAGES"),
    (12, "SEND_TTS_MESSAGES"),
    (13, "MANAGE_MESSAGES"),
    (14, "EMBED_LINKS"),
    (15, "ATTACH_FILES"),
    (16, "READ_MESSAGE_HISTORY"),
    (17, "MENTION_EVERYONE"),
    (18, "USE_EXTERNAL_EMOJIS"),
    (19, "VIEW_GUILD_INSIGHTS"),
    (20, "CONNECT"),
    (21, "SPEAK"),
    (22, "MUTE_MEMBERS"),
    (23, "DEAFEN_MEMBERS"),
    (24, "MOVE_MEMBERS"),
    (25, "USE_VAD"),
    (26, "CHANGE_NICKNAME"),
    (27, "MANAGE_NICKNAMES"),
    (28, "MANAGE_ROLES"),
    (29, "MANAGE_WEBHOOKS"),
    (30, "MANAGE_GUILD_EXPRESSIONS"),
    (31, "USE_APPLICATION_COMMANDS"),
    (32, "REQUEST_TO_SPEAK"),
    (33, "MANAGE_EVENTS"),
    (34, "MANAGE_THREADS"),
    (35, "CREATE_PUBLIC_THREADS"),
    (36, "CREATE_PRIVATE_THREADS"),
    (37, "USE_EXTERNAL_STICKERS"),
    (38, "SEND_MESSAGES_IN_THREADS"),
    (39, "USE_EMBEDDED_ACTIVITIES"),
    (40, "MODERATE_MEMBERS"),
    (41, "VIEW_CREATOR_MONETIZATION_ANALYTICS"),
    (42, "USE_SOUNDBOARD"),
    (43, "CREATE_GUILD_EXPRESSIONS"),
    (44, "CREATE_EVENTS"),
    (45, "USE_EXTERNAL_SOUNDS"),
    (46, "SEND_VOICE_MESSAGES"),
    (48, "SET_VOICE_CHANNEL_STATUS"),
    (49, "SEND_POLLS"),
    (50, "USE_EXTERNAL_APPS"),
    (51, "PIN_MESSAGES"),
    (52, "BYPASS_SLOWMODE"),
];

const ADMINISTRATOR: u64 = 1 << 3;
const VIEW_CHANNEL: u64 = 1 << 10;
/// Channel types of threads, which take their parent's overwrites.
const THREAD_TYPES: [i64; 3] = [10, 11, 12];

/// Discord's name of a permission bit, `None` for one newer than this table.
pub fn permission_id(bit: u8) -> Option<&'static str> {
    NAMES
        .iter()
        .find(|(known, _)| *known == bit)
        .map(|(_, name)| *name)
}

/// The bits of the named permissions, lowest first.
pub fn known_bits() -> impl Iterator<Item = u8> {
    NAMES.iter().map(|(bit, _)| *bit)
}

/// The set bits of `mask`, lowest first.
fn bits_of(mask: u64) -> impl Iterator<Item = u8> {
    (0..64u8).filter(move |bit| mask & (1 << bit) != 0)
}

/// A permission set: a decimal string on the API, a number in ETF.
fn mask(v: Option<&Val>) -> u64 {
    v.and_then(Val::snowflake).unwrap_or(0)
}

/// Whether the highest or the lowest role that gives a permission is the one named.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortOrder {
    #[default]
    HighestRole,
    LowestRole,
}

impl SortOrder {
    pub fn read(host: &dyn Host) -> SortOrder {
        match host
            .setting("permissionsSortOrder")
            .and_then(|v| v.as_i64())
        {
            Some(1) => SortOrder::LowestRole,
            _ => SortOrder::HighestRole,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HolderKind {
    /// The server's owner, who has everything.
    Owner,
    Role,
    /// A member's own overwrite in a channel.
    Member,
}

/// What a holder says about one permission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Allowed,
    Denied,
}

/// One entry of the modal's list: a role, the owner or a member, with what it says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Holder {
    pub kind: HolderKind,
    /// The role's or user's id; the owner's is the user's.
    pub id: u64,
    /// `None` when not known (a member never seen); the owner has none.
    pub name: Option<String>,
    /// `0xRRGGBB`, `0` for no colour of its own.
    pub color: u32,
    /// By bit, lowest first. A role says allowed or denied about every named permission; an
    /// overwrite only about those it changes.
    pub permissions: Vec<(u8, Access)>,
}

/// One "granted by" chip of a member's popout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Granted {
    pub bit: u8,
    /// The index in [`UserPermissions::holders`] of who gives it.
    pub by: usize,
}

/// A member's permissions in a server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserPermissions {
    /// The server's owner: the popout says so above the permissions.
    pub owner: bool,
    /// The owner (if it is them), then their roles with `@everyone`, highest first.
    pub holders: Vec<Holder>,
    /// Each permission some role of theirs has, once, in the order the popout shows them: by the
    /// position of the role named, highest first.
    pub granted: Vec<Granted>,
}

#[derive(Clone, Debug, Default)]
struct Role {
    name: String,
    color: u32,
    position: i64,
    permissions: u64,
}

#[derive(Clone, Copy, Debug)]
struct Overwrite {
    id: u64,
    member: bool,
    allow: u64,
    deny: u64,
}

#[derive(Clone, Debug, Default)]
struct Channel {
    guild: u64,
    kind: i64,
    parent: Option<u64>,
    name: Option<String>,
    overwrites: Vec<Overwrite>,
}

#[derive(Default)]
struct Guild {
    owner: Option<u64>,
    roles: HashMap<u64, Role>,
}

struct State {
    sort: SortOrder,
    me: Option<u64>,
    guilds: HashMap<u64, Guild>,
    channels: HashMap<u64, Channel>,
    /// A member's role ids, without `@everyone`.
    members: Bounded<(u64, u64), Vec<u64>>,
    /// Yours, by server: never pushed out by other members.
    mine: HashMap<u64, Vec<u64>>,
    nicks: Bounded<(u64, u64), String>,
    users: Users,
}

impl Default for State {
    fn default() -> Self {
        State {
            sort: SortOrder::default(),
            me: None,
            guilds: HashMap::new(),
            channels: HashMap::new(),
            members: Bounded::new(MEMBERS),
            mine: HashMap::new(),
            nicks: Bounded::new(MEMBERS),
            users: Users::default(),
        }
    }
}

impl State {
    fn role(&mut self, guild: u64, r: &Val) {
        let Some(id) = r.id_at(&["id"]) else { return };
        let role = Role {
            name: r.str_at(&["name"]).unwrap_or_default().to_string(),
            color: r
                .at(&["colors", "primary_color"])
                .or_else(|| r.get("color"))
                .and_then(Val::as_i64)
                .and_then(|c| u32::try_from(c).ok())
                .unwrap_or(0),
            position: r.get("position").and_then(Val::as_i64).unwrap_or(0),
            permissions: mask(r.get("permissions")),
        };
        self.guilds.entry(guild).or_default().roles.insert(id, role);
    }

    /// A whole channel or thread, or an update of one.
    fn channel(&mut self, guild: u64, c: &Val) {
        let Some(id) = c.id_at(&["id"]) else { return };
        let channel = self.channels.entry(id).or_default();
        channel.guild = guild;
        if let Some(kind) = c.get("type").and_then(Val::as_i64) {
            channel.kind = kind;
        }
        if c.get("parent_id").is_some() {
            channel.parent = c.id_at(&["parent_id"]);
        }
        patch_text(&mut channel.name, c, "name");
        if let Some(list) = c.get("permission_overwrites") {
            channel.overwrites = list
                .as_list()
                .iter()
                .filter_map(|o| {
                    // 0 or "role", 1 or "member".
                    let kind = o.get("type")?;
                    Some(Overwrite {
                        id: o.id_at(&["id"])?,
                        member: kind.as_i64() == Some(1) || kind.as_str() == Some("member"),
                        allow: mask(o.get("allow")),
                        deny: mask(o.get("deny")),
                    })
                })
                .collect();
        }
    }

    /// A server from `READY`, `GUILD_CREATE` or `GUILD_UPDATE`.
    fn guild(&mut self, g: &Val) {
        let Some(id) = g.id_at(&["id"]) else { return };
        let owner = g
            .id_at(&["properties", "owner_id"])
            .or_else(|| g.id_at(&["owner_id"]));
        // An unavailable server says nothing about itself.
        if owner.is_none() && g.get("roles").is_none() {
            return;
        }
        let guild = self.guilds.entry(id).or_default();
        guild.owner = owner.or(guild.owner);
        if let Some(roles) = g.get("roles") {
            guild.roles.clear();
            for r in roles.as_list() {
                self.role(id, r);
            }
        }
        for list in ["channels", "threads"] {
            for c in g.get(list).map(Val::as_list).unwrap_or(&[]) {
                self.channel(id, c);
            }
        }
    }

    fn forget_guild(&mut self, id: u64) {
        self.guilds.remove(&id);
        self.channels.retain(|_, c| c.guild != id);
        self.members.retain(|&(guild, _)| guild != id);
        self.nicks.retain(|&(guild, _)| guild != id);
        self.mine.remove(&id);
    }

    /// A member object; one without `roles` says nothing about them.
    fn member(&mut self, guild: u64, user: u64, m: &Val) {
        if let Some(u) = m.get("user") {
            self.users.learn(u);
        }
        if let Some(nick) = m.get("nick") {
            if let Some(nick) = nick.as_str() {
                self.nicks.insert((guild, user), nick.to_string());
            } else {
                self.nicks.remove(&(guild, user));
            }
        }
        let Some(roles) = m.get("roles") else { return };
        let roles: Vec<u64> = roles.as_list().iter().filter_map(Val::snowflake).collect();
        if self.me == Some(user) {
            self.mine.insert(guild, roles);
        } else {
            self.members.insert((guild, user), roles);
        }
    }

    fn observe(&mut self, name: &str, d: &Val, me: Option<u64>) {
        if name == "READY" {
            // A new session: what the old one said no longer holds.
            *self = State {
                sort: self.sort,
                me: d.id_at(&["user", "id"]),
                ..State::default()
            };
        }
        self.me = me.or(self.me);
        self.users.observe(name, d);
        let list = |key| d.get(key).map(Val::as_list).unwrap_or(&[]);
        let guild_id = d.id_at(&["guild_id"]);
        match name {
            "READY" => {
                for g in list("guilds") {
                    self.guild(g);
                }
            }
            "GUILD_CREATE" | "GUILD_UPDATE" => self.guild(d),
            "GUILD_DELETE" => {
                // `unavailable: true` is an outage, not a leave.
                if d.get("unavailable").and_then(Val::as_bool) != Some(true)
                    && let Some(id) = d.id_at(&["id"])
                {
                    self.forget_guild(id);
                }
            }
            "GUILD_ROLE_CREATE" | "GUILD_ROLE_UPDATE" => {
                if let (Some(guild), Some(role)) = (guild_id, d.get("role")) {
                    self.role(guild, role);
                }
            }
            "GUILD_ROLE_DELETE" => {
                if let (Some(guild), Some(role)) = (guild_id, d.id_at(&["role_id"]))
                    && let Some(guild) = self.guilds.get_mut(&guild)
                {
                    guild.roles.remove(&role);
                }
            }
            "CHANNEL_CREATE" | "CHANNEL_UPDATE" | "THREAD_CREATE" | "THREAD_UPDATE" => {
                if let Some(guild) = guild_id {
                    self.channel(guild, d);
                }
            }
            "CHANNEL_DELETE" | "THREAD_DELETE" => {
                if let Some(id) = d.id_at(&["id"]) {
                    self.channels.remove(&id);
                }
            }
            "THREAD_LIST_SYNC" => {
                if let Some(guild) = guild_id {
                    for c in list("threads") {
                        self.channel(guild, c);
                    }
                }
            }
            "GUILD_MEMBER_REMOVE" => {
                if let (Some(guild), Some(user)) = (guild_id, d.id_at(&["user", "id"])) {
                    self.members.remove(&(guild, user));
                    self.nicks.remove(&(guild, user));
                }
            }
            "MESSAGE_CREATE" => {
                for m in list("mentions") {
                    self.users.learn(m);
                }
            }
            _ => {}
        }
        Members::each(name, d, |guild, user, m| self.member(guild, user, m));
    }

    fn member_roles(&self, guild: u64, user: u64) -> Option<&Vec<u64>> {
        if self.me == Some(user) {
            self.mine.get(&guild)
        } else {
            self.members.get(&(guild, user))
        }
    }

    /// The server's roles among `wanted`, highest first; equal positions go by id, as Discord
    /// orders them.
    fn sorted_roles(&self, guild: u64, wanted: impl Fn(u64) -> bool) -> Vec<(u64, &Role)> {
        let mut roles: Vec<(u64, &Role)> = self
            .guilds
            .get(&guild)
            .into_iter()
            .flat_map(|g| g.roles.iter())
            .map(|(&id, role)| (id, role))
            .filter(|&(id, _)| wanted(id))
            .collect();
        roles.sort_by_key(|&(id, role)| (std::cmp::Reverse(role.position), id));
        roles
    }

    fn user_name(&self, guild: u64, user: u64) -> Option<String> {
        self.nicks
            .get(&(guild, user))
            .map(String::as_str)
            .or_else(|| self.users.name(user))
            .map(str::to_string)
    }
}

fn role_holder(id: u64, role: &Role) -> Holder {
    Holder {
        kind: HolderKind::Role,
        id,
        name: Some(role.name.clone()),
        color: role.color,
        permissions: known_bits()
            .map(|bit| {
                let verdict = if role.permissions & (1 << bit) != 0 {
                    Access::Allowed
                } else {
                    Access::Denied
                };
                (bit, verdict)
            })
            .collect(),
    }
}

/// Servers, roles, channels and members' roles: the model a UI reads.
#[derive(Default)]
pub struct Permissions(Mutex<State>);

impl Permissions {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A member's popout, in the order the `permissionsSortOrder` setting asks for; `None` when
    /// the server or the member's roles are not known.
    pub fn user(&self, guild: u64, user: u64) -> Option<UserPermissions> {
        let state = self.lock();
        let owner = state.guilds.get(&guild)?.owner == Some(user);
        let theirs = state.member_roles(guild, user)?;
        // The server's id is its `@everyone` role.
        let roles = state.sorted_roles(guild, |id| id == guild || theirs.contains(&id));
        let first = usize::from(owner);
        let mut holders = Vec::with_capacity(roles.len() + first);
        if owner {
            holders.push(Holder {
                kind: HolderKind::Owner,
                id: user,
                name: None,
                color: 0,
                permissions: known_bits().map(|b| (b, Access::Allowed)).collect(),
            });
        }
        holders.extend(roles.iter().map(|&(id, role)| role_holder(id, role)));
        let mut search: Vec<usize> = (0..roles.len()).collect();
        if state.sort == SortOrder::LowestRole {
            search.reverse();
        }
        let every = roles
            .iter()
            .fold(0, |all, (_, role)| all | role.permissions);
        let mut granted: Vec<Granted> = bits_of(every)
            .filter_map(|bit| {
                let by = search
                    .iter()
                    .find(|&&i| roles[i].1.permissions & (1 << bit) != 0)?;
                Some(Granted {
                    bit,
                    by: by + first,
                })
            })
            .collect();
        // Highest role first whatever was asked, as Vencord does.
        granted.sort_by_key(|g| g.by);
        Some(UserPermissions {
            owner,
            holders,
            granted,
        })
    }

    /// A server's roles, highest first.
    pub fn roles(&self, guild: u64) -> Vec<Holder> {
        let state = self.lock();
        state
            .sorted_roles(guild, |_| true)
            .into_iter()
            .map(|(id, role)| role_holder(id, role))
            .collect()
    }

    /// A channel's overwrites: roles highest first, then members.
    pub fn channel(&self, channel: u64) -> Vec<Holder> {
        let state = self.lock();
        let Some(c) = state.channels.get(&channel) else {
            return Vec::new();
        };
        let role = |id| state.guilds.get(&c.guild).and_then(|g| g.roles.get(&id));
        let mut overwrites: Vec<&Overwrite> = c.overwrites.iter().collect();
        overwrites.sort_by_key(|o| {
            let position = (!o.member).then(|| role(o.id).map_or(0, |r| r.position));
            (o.member, std::cmp::Reverse(position), o.id)
        });
        overwrites
            .into_iter()
            .map(|o| {
                let (kind, name, color) = if o.member {
                    (HolderKind::Member, state.user_name(c.guild, o.id), 0)
                } else {
                    let r = role(o.id);
                    (
                        HolderKind::Role,
                        r.map(|r| r.name.clone()),
                        r.map_or(0, |r| r.color),
                    )
                };
                Holder {
                    kind,
                    id: o.id,
                    name,
                    color,
                    permissions: bits_of(o.allow | o.deny)
                        .map(|bit| {
                            let verdict = if o.allow & (1 << bit) != 0 {
                                Access::Allowed
                            } else {
                                Access::Denied
                            };
                            (bit, verdict)
                        })
                        .collect(),
                }
            })
            .collect()
    }

    /// What `user` can do in the server, or in `channel` of it, as a bit mask. `None` when the
    /// server, the member's roles or the channel are not known.
    pub fn effective(&self, guild: u64, user: u64, channel: Option<u64>) -> Option<u64> {
        let state = self.lock();
        let g = state.guilds.get(&guild)?;
        let everything = known_bits().fold(0, |all, bit| all | 1u64 << bit);
        if g.owner == Some(user) {
            return Some(everything);
        }
        let theirs = state.member_roles(guild, user)?;
        let mut allowed = std::iter::once(&guild)
            .chain(theirs)
            .filter_map(|id| g.roles.get(id))
            .fold(0, |all, role| all | role.permissions);
        if allowed & ADMINISTRATOR != 0 {
            return Some(everything);
        }
        let Some(channel) = channel else {
            return Some(allowed);
        };
        let mut c = state.channels.get(&channel)?;
        if THREAD_TYPES.contains(&c.kind) {
            c = state.channels.get(&c.parent?)?;
        }
        if c.guild != guild {
            return None;
        }
        // `@everyone`'s overwrite, then all their roles' together, then their own.
        let apply = |allowed: &mut u64, (deny, allow): (u64, u64)| {
            *allowed = (*allowed & !deny) | allow;
        };
        let sum = |wanted: &dyn Fn(&Overwrite) -> bool| {
            c.overwrites
                .iter()
                .filter(|o| wanted(o))
                .fold((0, 0), |(deny, allow), o| (deny | o.deny, allow | o.allow))
        };
        apply(&mut allowed, sum(&|o| !o.member && o.id == guild));
        apply(
            &mut allowed,
            sum(&|o| !o.member && o.id != guild && theirs.contains(&o.id)),
        );
        apply(&mut allowed, sum(&|o| o.member && o.id == user));
        // Without seeing the channel nothing can be done in it.
        Some(if allowed & VIEW_CHANNEL == 0 {
            0
        } else {
            allowed
        })
    }
}

/// The model the built-in plugin fills, which a UI hook in the same process reads.
pub fn shared_permissions() -> Arc<Permissions> {
    static SHARED: OnceLock<Arc<Permissions>> = OnceLock::new();
    SHARED.get_or_init(Arc::default).clone()
}

/// `GET /users/{id}/profile`.
fn profile_user(method: &str, route: &str) -> Option<u64> {
    (method == "GET")
        .then(|| {
            route
                .trim_end_matches('/')
                .strip_prefix("/users/")?
                .strip_suffix("/profile")?
                .parse()
                .ok()
        })
        .flatten()
}

const MENU_USER: &str = "user_permissions";
const MENU_SERVER: &str = "server_permissions";
const MENU_CHANNEL: &str = "channel_permissions";
/// The windows' modal id: one window at a time, a new one replaces it.
const WINDOW: &str = "permissions";

/// A permission's readable name: `MANAGE_MESSAGES` is "Manage Messages".
pub fn permission_name(bit: u8) -> String {
    let Some(id) = permission_id(bit) else {
        return format!("#{bit}");
    };
    id.split('_')
        .map(|word| {
            let mut chars = word.chars();
            let first = chars.next().map(|c| c.to_ascii_uppercase());
            first
                .into_iter()
                .chain(chars.map(|c| c.to_ascii_lowercase()))
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn names(bits: impl Iterator<Item = u8>) -> String {
    bits.map(permission_name).collect::<Vec<_>>().join(", ")
}

fn holder_name(host: &dyn Host, holder: &Holder) -> String {
    match (&holder.kind, &holder.name) {
        (HolderKind::Owner, _) => host.t("window-owner", &[]),
        (_, Some(name)) => name.clone(),
        (_, None) => host.t("window-unknown", &[("id", &holder.id.to_string())]),
    }
}

/// Lines as body items, each within [`MAX_TEXT`], at most `room` of them; one more says how many
/// lines did not fit.
fn lines_as_items(host: &dyn Host, lines: &[String], room: usize) -> Vec<ModalItem> {
    let mut items: Vec<ModalItem> = Vec::new();
    let mut chunk = String::new();
    let mut left = lines.len();
    for line in lines {
        let line: String = line.chars().take(MAX_TEXT).collect();
        if !chunk.is_empty() && chunk.chars().count() + 1 + line.chars().count() > MAX_TEXT {
            if items.len() + 1 >= room {
                break;
            }
            items.push(ModalItem::Text(std::mem::take(&mut chunk)));
        }
        if !chunk.is_empty() {
            chunk.push('\n');
        }
        chunk.push_str(&line);
        left -= 1;
    }
    if !chunk.is_empty() {
        items.push(ModalItem::Text(chunk));
    }
    if left > 0 {
        let more = host.t("window-more", &[("count", &left.to_string())]);
        items.push(ModalItem::Muted(more));
    }
    items
}

fn window(host: &dyn Host, title: &str, head: Vec<ModalItem>, lines: &[String]) -> Modal {
    let room = MAX_PARTS - head.len() - 1;
    let mut modal = Modal::new(WINDOW, title.to_string());
    for item in head.into_iter().chain(lines_as_items(host, lines, room)) {
        modal = modal.with(item);
    }
    modal.button(ModalButton::new("close", host.t("window-close", &[])))
}

/// The user window: Vencord's popout and the roles of its modal.
pub fn user_window(host: &dyn Host, user: &UserPermissions) -> Modal {
    let mut head = Vec::new();
    if user.owner {
        head.push(ModalItem::Alert(host.t("window-is-owner", &[])));
    }
    let roles: Vec<String> = user
        .holders
        .iter()
        .filter(|h| h.kind == HolderKind::Role)
        .map(|h| holder_name(host, h))
        .collect();
    head.push(ModalItem::Muted(
        host.t("window-roles", &[("roles", &roles.join(", "))]),
    ));
    let lines: Vec<String> = user
        .granted
        .iter()
        .map(|g| {
            let by = user
                .holders
                .get(g.by)
                .map(|h| holder_name(host, h))
                .unwrap_or_default();
            format!("{} — {by}", permission_name(g.bit))
        })
        .collect();
    window(host, &host.t("menu-user-permissions", &[]), head, &lines)
}

/// Each holder with what it allows and, with `denials` (a channel's overwrites), what it denies:
/// a role denies everything it does not allow, which says nothing.
pub fn holders_window(host: &dyn Host, title: &str, holders: &[Holder], denials: bool) -> Modal {
    let lines: Vec<String> = holders
        .iter()
        .map(|h| {
            let with = |access: Access| {
                names(
                    h.permissions
                        .iter()
                        .filter(|(_, a)| *a == access)
                        .map(|(bit, _)| *bit),
                )
            };
            let (allowed, denied) = (with(Access::Allowed), with(Access::Denied));
            let mut line = holder_name(host, h);
            line.push_str(": ");
            line.push_str(&if allowed.is_empty() {
                "—".to_string()
            } else {
                allowed
            });
            if denials && !denied.is_empty() {
                line.push_str(&host.t("window-denies", &[("list", &denied)]));
            }
            line
        })
        .collect();
    window(host, title, Vec::new(), &lines)
}

pub struct PermissionsViewer {
    manifest: Manifest,
    model: Arc<Permissions>,
}

impl PermissionsViewer {
    pub fn new() -> PermissionsViewer {
        PermissionsViewer::with_model(Arc::default())
    }

    /// The plugin, keeping what it learns in `model`.
    pub fn with_model(model: Arc<Permissions>) -> PermissionsViewer {
        let mut m = Manifest::new(
            PLUGIN_ID,
            "PermissionsViewer",
            env!("CARGO_PKG_VERSION"),
            "What users, channels and roles are allowed to do",
        );
        m.authors = vec!["Cheterin Group".into()];
        m.vencord = Some("PermissionsViewer".into());
        m.menu = vec![
            MenuEntry::new(MENU_USER, "menu-user-permissions").in_menu(MenuKind::User),
            MenuEntry::new(MENU_SERVER, "menu-server-permissions").in_menu(MenuKind::Server),
            MenuEntry::new(MENU_CHANNEL, "menu-channel-permissions").in_menu(MenuKind::Channel),
        ];
        PermissionsViewer { manifest: m, model }
    }
}

impl PermissionsViewer {
    /// A menu entry: its window, or a notification of why there is none.
    fn clicked(&self, host: &mut dyn Host, event: &UiEvent<'_>) {
        let modal = match *event {
            UiEvent::UserMenuAction {
                entry: MENU_USER,
                user_id,
                guild_id: Some(guild),
                ..
            } => self
                .model
                .user(guild, user_id)
                .map(|u| user_window(host, &u)),
            UiEvent::UserMenuAction {
                entry: MENU_USER, ..
            } => {
                let body = host.t("notice-no-server", &[]);
                return host.notify("PermissionsViewer", &body);
            }
            UiEvent::ServerMenuAction {
                entry: MENU_SERVER,
                guild_id,
            } => Some(self.model.roles(guild_id))
                .filter(|roles| !roles.is_empty())
                .map(|roles| {
                    holders_window(host, &host.t("menu-server-permissions", &[]), &roles, false)
                }),
            UiEvent::ChannelMenuAction {
                entry: MENU_CHANNEL,
                channel_id,
                ..
            } => {
                let holders = self.model.channel(channel_id);
                Some(holders_window(
                    host,
                    &host.t("menu-channel-permissions", &[]),
                    &holders,
                    true,
                ))
            }
            _ => return,
        };
        let Some(modal) = modal else {
            let body = host.t("notice-not-known", &[]);
            return host.notify("PermissionsViewer", &body);
        };
        if let Err(e) = host.open_modal(modal) {
            host.log(&format!("permissions_viewer: no window ({e})"));
            let body = host.t("notice-no-window", &[]);
            host.notify("PermissionsViewer", &body);
        }
    }
}

impl Default for PermissionsViewer {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for PermissionsViewer {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn wants(&self, event: &EventKind) -> bool {
        match event {
            EventKind::Dispatch { name } => is_one_of(name, EVENTS),
            EventKind::RestResponse { method, route } => profile_user(method, route).is_some(),
            EventKind::Ui { name } => matches!(
                *name,
                "user_menu_action" | "server_menu_action" | "channel_menu_action"
            ),
            _ => false,
        }
    }

    fn on_event(&self, host: &mut dyn Host, event: Event<'_>) -> Verdict {
        match event {
            Event::Dispatch { name, payload, .. } if is_one_of(name, EVENTS) => {
                let (sort, me) = (SortOrder::read(host), host.self_id());
                let mut state = self.model.lock();
                state.sort = sort;
                state.observe(name, dispatch_data(payload), me);
            }
            Event::RestResponse {
                method,
                route,
                status: 200..=299,
                body,
            } => {
                let Some(user) = profile_user(method, route) else {
                    return Verdict::Pass;
                };
                let guild = host
                    .request_query()
                    .and_then(|query| {
                        query_pairs(&query)
                            .into_iter()
                            .find(|(key, _)| key == "guild_id")?
                            .1
                            .parse()
                            .ok()
                    })
                    .or_else(|| body.id_at(&["guild_member_profile", "guild_id"]));
                if let (Some(guild), Some(member)) = (guild, body.get("guild_member")) {
                    let mut state = self.model.lock();
                    state.sort = SortOrder::read(host);
                    state.me = host.self_id().or(state.me);
                    state.member(guild, user, member);
                    if let Some(u) = body.get("user") {
                        state.users.learn(u);
                    }
                }
            }
            Event::Ui(ui) => self.clicked(host, &ui),
            _ => {}
        }
        Verdict::Pass
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{Cfg, j};
    use phoecord_plugin_runtime::{Chain, Outcome};
    use std::sync::Arc;

    const SEND: u8 = 11;
    const VIEW: u8 = 10;
    const KICK: u8 = 1;
    const BAN: u8 = 2;

    /// The strings of a permission set.
    fn set(bits: &[u8]) -> String {
        bits.iter().fold(0u64, |m, b| m | 1 << b).to_string()
    }

    fn setup() -> (Arc<Permissions>, Chain, Cfg) {
        let model = Arc::new(Permissions::default());
        let chain = Chain::new(vec![Box::new(PermissionsViewer::with_model(model.clone()))]);
        (model, chain, Cfg::default())
    }

    fn feed(chain: &Chain, h: &mut Cfg, name: &str, json: &str) {
        let mut d = j(json);
        let out = chain.dispatch(h, name, &mut d, &mut Vec::new());
        assert_eq!(out, Outcome::Untouched, "{name}");
    }

    /// Server 1, owned by 100. Roles: @everyone (view, send), Mod 20 at position 2 (kick, ban),
    /// Helper 30 at position 1 (kick). Member 5 has both roles; 6 has none.
    fn server(chain: &Chain, h: &mut Cfg) {
        let ready = format!(
            r#"{{"user":{{"id":"9"}},"guilds":[{{"id":"1","properties":{{"owner_id":"100"}},
            "roles":[
              {{"id":"1","name":"@everyone","position":0,"permissions":"{}"}},
              {{"id":"30","name":"Helper","position":1,"color":255,"permissions":"{}"}},
              {{"id":"20","name":"Mod","position":2,"color":16711680,"permissions":"{}"}}],
            "channels":[
              {{"id":"50","type":0,"name":"general","permission_overwrites":[
                 {{"id":"6","type":1,"allow":"{}","deny":"0"}},
                 {{"id":"30","type":0,"allow":"0","deny":"{}"}},
                 {{"id":"1","type":0,"allow":"0","deny":"{}"}},
                 {{"id":"20","type":0,"allow":"{}","deny":"0"}}]}}],
            "threads":[{{"id":"60","type":11,"parent_id":"50"}}]}}],
            "merged_members":[[{{"user_id":"9","roles":["30"]}}]]}}"#,
            set(&[VIEW, SEND]),
            set(&[KICK]),
            set(&[KICK, BAN]),
            set(&[SEND]),
            set(&[BAN]),
            set(&[SEND]),
            set(&[SEND]),
        );
        feed(chain, h, "READY", &ready);
        feed(
            chain,
            h,
            "GUILD_MEMBERS_CHUNK",
            r#"{"guild_id":"1","members":[
            {"user":{"id":"5","username":"ann"},"roles":["30","20"]},
            {"user":{"id":"6","username":"bob"},"nick":"Bobby","roles":[]},
            {"user":{"id":"100","username":"boss"},"roles":[]}]}"#,
        );
    }

    fn named(popout: &UserPermissions) -> Vec<(u8, Option<&str>)> {
        popout
            .granted
            .iter()
            .map(|g| (g.bit, popout.holders[g.by].name.as_deref()))
            .collect()
    }

    fn click(model: &Arc<Permissions>, modals: bool, event: UiEvent<'_>) -> crate::testutil::Rec {
        let plugin = PermissionsViewer::with_model(model.clone());
        assert!(plugin.wants(&EventKind::Ui { name: event.name() }));
        let mut h = crate::testutil::Rec {
            draws_modals: modals,
            ..Default::default()
        };
        assert_eq!(plugin.on_event(&mut h, Event::Ui(event)), Verdict::Pass);
        h
    }

    fn texts(modal: &Modal) -> Vec<String> {
        modal
            .body
            .iter()
            .map(|item| match item {
                ModalItem::Text(t) | ModalItem::Muted(t) | ModalItem::Alert(t) => t.clone(),
                other => format!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn the_menu_entries_open_the_three_windows() {
        let (model, chain, mut h) = setup();
        server(&chain, &mut h);
        let user = |user_id, guild_id| UiEvent::UserMenuAction {
            entry: MENU_USER,
            user_id,
            guild_id,
            channel_id: None,
        };
        let ann = click(&model, true, user(5, Some(1)));
        assert_eq!(
            texts(&ann.modals[0]),
            [
                "Roles: Mod, Helper, @everyone",
                "Kick Members — Mod
Ban Members — Mod
View Channel — @everyone
Send Messages — @everyone",
            ]
        );
        let boss = click(&model, true, user(100, Some(1)));
        assert!(matches!(boss.modals[0].body[0], ModalItem::Alert(_)));
        let roles = click(
            &model,
            true,
            UiEvent::ServerMenuAction {
                entry: MENU_SERVER,
                guild_id: 1,
            },
        );
        assert_eq!(
            texts(&roles.modals[0]),
            ["Mod: Kick Members, Ban Members
Helper: Kick Members
@everyone: View Channel, Send Messages"]
        );
        let channel = click(
            &model,
            true,
            UiEvent::ChannelMenuAction {
                entry: MENU_CHANNEL,
                channel_id: 50,
                guild_id: Some(1),
            },
        );
        assert_eq!(
            texts(&channel.modals[0]),
            ["Mod: Send Messages
Helper: —; denies Ban Members
@everyone: —; denies Send Messages
Bobby: Send Messages"]
        );
        for h in [&ann, &boss, &roles, &channel] {
            assert!(h.notes.is_empty());
            assert_eq!(h.modals[0].check(), Ok(()));
        }
    }

    #[test]
    fn what_is_not_known_or_not_drawable_is_told_in_a_notification() {
        let (model, chain, mut h) = setup();
        server(&chain, &mut h);
        let user = |user_id, guild_id| UiEvent::UserMenuAction {
            entry: MENU_USER,
            user_id,
            guild_id,
            channel_id: None,
        };
        let stranger = click(&model, true, user(77, Some(1)));
        let no_server = click(&model, true, user(5, None));
        let no_modals = click(&model, false, user(5, Some(1)));
        for (h, key) in [
            (stranger, "notice-not-known"),
            (no_server, "notice-no-server"),
            (no_modals, "notice-no-window"),
        ] {
            assert!(h.modals.is_empty());
            assert_eq!(h.notes[0].1, crate::testutil::tr("", key, &[]), "{key}");
        }
    }

    #[test]
    fn a_long_list_is_cut_to_what_a_modal_holds() {
        let lines: Vec<String> = (0..3000)
            .map(|n| format!("line {n} {}", "x".repeat(40)))
            .collect();
        let modal = window(
            &Cfg::default(),
            "t",
            vec![ModalItem::Muted("head".into())],
            &lines,
        );
        assert_eq!(modal.check(), Ok(()));
        assert_eq!(modal.body.len(), MAX_PARTS);
        assert!(matches!(modal.body.last(), Some(ModalItem::Muted(more)) if more.contains("more")));
        assert_eq!(permission_name(3), "Administrator");
        assert_eq!(permission_name(63), "#63");
    }

    #[test]
    fn the_popout_names_the_highest_role_that_gives_each_permission() {
        let (model, chain, mut h) = setup();
        server(&chain, &mut h);
        let popout = model.user(1, 5).unwrap();
        assert!(!popout.owner);
        assert_eq!(
            popout.holders.iter().map(|r| r.id).collect::<Vec<_>>(),
            [20, 30, 1]
        );
        assert_eq!(
            named(&popout),
            [
                (KICK, Some("Mod")),
                (BAN, Some("Mod")),
                (VIEW, Some("@everyone")),
                (SEND, Some("@everyone")),
            ]
        );
        assert_eq!(popout.holders[0].color, 0xff0000);
    }

    #[test]
    fn the_lowest_role_order_changes_who_is_named_not_the_order_shown() {
        let (model, chain, mut h) = setup();
        h.settings
            .insert("permissionsSortOrder".into(), Val::Int(1));
        server(&chain, &mut h);
        assert_eq!(
            named(&model.user(1, 5).unwrap()),
            [
                (BAN, Some("Mod")),
                (KICK, Some("Helper")),
                (VIEW, Some("@everyone")),
                (SEND, Some("@everyone")),
            ]
        );
    }

    #[test]
    fn the_owner_is_listed_first_and_marked() {
        let (model, chain, mut h) = setup();
        server(&chain, &mut h);
        let popout = model.user(1, 100).unwrap();
        assert!(popout.owner);
        assert_eq!(popout.holders[0].kind, HolderKind::Owner);
        assert!(
            popout.holders[0]
                .permissions
                .iter()
                .all(|(_, v)| *v == Access::Allowed)
        );
        // The chips name roles: the owner's own come from @everyone here.
        assert_eq!(
            named(&popout),
            [(VIEW, Some("@everyone")), (SEND, Some("@everyone"))]
        );
    }

    #[test]
    fn an_unknown_member_is_unknown_not_roleless() {
        let (model, chain, mut h) = setup();
        server(&chain, &mut h);
        assert_eq!(model.user(1, 7), None);
        assert_eq!(model.effective(1, 7, None), None);
        assert_eq!(model.user(2, 5), None, "an unknown server");
        feed(
            &chain,
            &mut h,
            "MESSAGE_CREATE",
            r#"{"guild_id":"1","author":{"id":"7"},"member":{"roles":["20"]}}"#,
        );
        assert_eq!(model.user(1, 7).unwrap().holders.len(), 2);
        feed(
            &chain,
            &mut h,
            "GUILD_MEMBER_REMOVE",
            r#"{"guild_id":"1","user":{"id":"7"}}"#,
        );
        assert_eq!(model.user(1, 7), None);
    }

    #[test]
    fn a_role_says_allowed_or_denied_about_every_named_permission() {
        let (model, chain, mut h) = setup();
        server(&chain, &mut h);
        let roles = model.roles(1);
        assert_eq!(
            roles.iter().map(|r| r.name.as_deref()).collect::<Vec<_>>(),
            [Some("Mod"), Some("Helper"), Some("@everyone")]
        );
        assert_eq!(roles[0].permissions.len(), known_bits().count());
        assert!(roles[0].permissions.contains(&(KICK, Access::Allowed)));
        assert!(roles[0].permissions.contains(&(VIEW, Access::Denied)));
    }

    #[test]
    fn a_channels_overwrites_are_roles_highest_first_then_members() {
        let (model, chain, mut h) = setup();
        server(&chain, &mut h);
        let overwrites = model.channel(50);
        assert_eq!(
            overwrites
                .iter()
                .map(|o| (o.kind, o.id, o.name.as_deref()))
                .collect::<Vec<_>>(),
            [
                (HolderKind::Role, 20, Some("Mod")),
                (HolderKind::Role, 30, Some("Helper")),
                (HolderKind::Role, 1, Some("@everyone")),
                (HolderKind::Member, 6, Some("Bobby")),
            ]
        );
        assert_eq!(overwrites[1].permissions, [(BAN, Access::Denied)]);
        assert_eq!(overwrites[0].permissions, [(SEND, Access::Allowed)]);
        assert!(model.channel(51).is_empty());
    }

    #[test]
    fn effective_permissions_follow_discords_order_of_overwrites() {
        let (model, chain, mut h) = setup();
        server(&chain, &mut h);
        let mask = |bits: &[u8]| Some(bits.iter().fold(0u64, |m, b| m | 1 << b));
        assert_eq!(model.effective(1, 5, None), mask(&[KICK, BAN, VIEW, SEND]));
        // @everyone loses send; Helper loses ban and Mod gets send back (roles together).
        assert_eq!(model.effective(1, 5, Some(50)), mask(&[KICK, VIEW, SEND]));
        // 6 has no roles: send is denied for everyone, then allowed for them.
        assert_eq!(model.effective(1, 6, Some(50)), mask(&[VIEW, SEND]));
        // A thread takes its parent's overwrites.
        assert_eq!(model.effective(1, 6, Some(60)), mask(&[VIEW, SEND]));
        assert_eq!(model.effective(1, 6, Some(99)), None);
        // Your own roles came with READY.
        assert_eq!(model.effective(1, 9, None), mask(&[KICK, VIEW, SEND]));
    }

    #[test]
    fn owners_and_administrators_have_everything_and_hidden_channels_nothing() {
        let (model, chain, mut h) = setup();
        server(&chain, &mut h);
        let everything = Some(known_bits().fold(0u64, |m, b| m | 1 << b));
        assert_eq!(model.effective(1, 100, Some(50)), everything);
        let deny_view = format!(
            r#"{{"id":"50","guild_id":"1","permission_overwrites":[{{"id":"1","type":0,"allow":"0","deny":"{}"}}]}}"#,
            set(&[VIEW])
        );
        feed(&chain, &mut h, "CHANNEL_UPDATE", &deny_view);
        assert_eq!(model.effective(1, 5, Some(50)), Some(0));
        let admin = format!(
            r#"{{"guild_id":"1","role":{{"id":"20","name":"Mod","position":2,"permissions":"{}"}}}}"#,
            set(&[3])
        );
        feed(&chain, &mut h, "GUILD_ROLE_UPDATE", &admin);
        assert_eq!(model.effective(1, 5, Some(50)), everything);
    }

    #[test]
    fn the_model_follows_roles_and_the_server_leaving() {
        let (model, chain, mut h) = setup();
        server(&chain, &mut h);
        feed(
            &chain,
            &mut h,
            "GUILD_ROLE_DELETE",
            r#"{"guild_id":"1","role_id":"20"}"#,
        );
        assert_eq!(model.roles(1).len(), 2);
        feed(
            &chain,
            &mut h,
            "GUILD_UPDATE",
            r#"{"id":"1","owner_id":"5"}"#,
        );
        assert!(model.user(1, 5).unwrap().owner);
        feed(
            &chain,
            &mut h,
            "GUILD_DELETE",
            r#"{"id":"1","unavailable":true}"#,
        );
        assert_eq!(model.roles(1).len(), 2, "an outage is not a leave");
        feed(&chain, &mut h, "GUILD_DELETE", r#"{"id":"1"}"#);
        assert!(model.roles(1).is_empty() && model.channel(50).is_empty());
        assert_eq!(model.user(1, 9), None);
    }

    #[test]
    fn the_profile_answer_gives_the_members_roles_in_the_server_asked_for() {
        let (model, chain, mut h) = setup();
        server(&chain, &mut h);
        h.query = Some("guild_id=1".into());
        let mut body = j(r#"{"user":{"id":"8","username":"eve"},"guild_member":{"roles":["30"]}}"#);
        let out = chain.rest_response(&mut h, "GET", "/users/8/profile", 200, &mut body);
        assert_eq!(out, Outcome::Untouched);
        assert_eq!(model.user(1, 8).unwrap().holders.len(), 2);
    }

    #[test]
    fn every_named_permission_is_listed_once() {
        let mut bits: Vec<u8> = known_bits().collect();
        let n = bits.len();
        bits.dedup();
        assert_eq!(bits.len(), n);
        assert_eq!(permission_id(3), Some("ADMINISTRATOR"));
        assert_eq!(permission_id(63), None);
    }
}
