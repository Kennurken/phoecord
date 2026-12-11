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
//! # The roles button and role icons (task 2.4.16)
//!
//! Vencord's shield button beside a member's roles opens their popout; here the profile's
//! PermissionsViewer section has that button (the client's own role list is not reachable), and
//! it runs the user menu entry, so the user window opens. The user window has Vencord's "Role
//! Details" ([`ROLE_DETAILS`]): the member's roles, each with every permission it allows, in a
//! window titled with their name. A role's icon ([`Permissions::role_icon`]) is shown beside its
//! name in the windows: a Unicode emoji in the text, a custom picture from Discord's CDN above
//! the role's line while the window has room for it.
//!
//! # The sort-order switch (P.1)
//!
//! Vencord's popout switches between naming the highest and the lowest role that gives each
//! permission and saves the choice. The user window has that switch ([`SORT_ORDER`]): it flips
//! the order, writes `permissionsSortOrder` through [`Host::set_setting`] and draws the window
//! again. Until the config is applied again (within seconds) the plugin keeps the order it wrote,
//! so a dispatch in between does not undo it; where the host cannot write it, the order still
//! changes until the next start.
//!
//! Not ported: the role and member context menus inside Vencord's modal, and Vencord's request for the members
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

pub const PLUGIN_ID: &str = "permissions_viewer";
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
/// Discord's `SEND_MESSAGES` and `MANAGE_MESSAGES` bits.
pub const SEND_MESSAGES: u8 = 11;
pub const MANAGE_MESSAGES: u8 = 13;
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
    /// The other order.
    pub fn flipped(self) -> SortOrder {
        match self {
            SortOrder::HighestRole => SortOrder::LowestRole,
            SortOrder::LowestRole => SortOrder::HighestRole,
        }
    }

    /// The value of `permissionsSortOrder`.
    pub fn value(self) -> i64 {
        match self {
            SortOrder::HighestRole => 0,
            SortOrder::LowestRole => 1,
        }
    }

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
    /// Which role each permission names (`permissionsSortOrder`).
    pub sort: SortOrder,
}

#[derive(Clone, Debug, Default)]
struct Role {
    name: String,
    color: u32,
    position: i64,
    permissions: u64,
    /// The hash of the role's own picture.
    icon: Option<String>,
    /// The role's Unicode emoji, when it has one instead of a picture.
    emoji: Option<String>,
}

/// A role's icon, as Vencord's role list shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoleIcon {
    /// A Unicode emoji, drawn as text.
    Emoji(String),
    /// The `https` link of the role's own picture ([`role_icon_url`]).
    Image(String),
}

/// The side of a role icon in the windows, in pixels (Vencord: 20).
pub const ROLE_ICON_SIDE: u32 = 20;

/// The CDN link of a role's own picture, at twice [`ROLE_ICON_SIDE`] for sharp edges.
pub fn role_icon_url(role: u64, hash: &str) -> String {
    format!(
        "https://cdn.discordapp.com/role-icons/{role}/{hash}.webp?size={}&quality=lossless",
        ROLE_ICON_SIDE * 2
    )
}

/// A role icon hash as Discord sends it: hex, with an `a_` prefix when animated.
fn is_hash(hash: &str) -> bool {
    let hex = hash.strip_prefix("a_").unwrap_or(hash);
    !hex.is_empty() && hex.len() <= 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())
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
    /// The order the window's switch wrote, until the setting reads it back.
    written: Option<SortOrder>,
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
            written: None,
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
            icon: r
                .str_at(&["icon"])
                .filter(|h| is_hash(h))
                .map(str::to_string),
            emoji: r
                .str_at(&["unicode_emoji"])
                .filter(|e| !e.is_empty() && e.chars().count() <= 16)
                .map(str::to_string),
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
    /// The order the setting says, or the one the switch wrote until the setting says it too.
    fn read_sort(&mut self, setting: SortOrder) {
        if self.written == Some(setting) {
            self.written = None;
        }
        self.sort = self.written.unwrap_or(setting);
    }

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
            sort: state.sort,
        })
    }

    /// A role's icon: its own picture before its emoji, as the client shows it; `None` when it
    /// has neither or is not known.
    pub fn role_icon(&self, guild: u64, role: u64) -> Option<RoleIcon> {
        let state = self.lock();
        let role_of = state.guilds.get(&guild)?.roles.get(&role)?;
        if let Some(hash) = &role_of.icon {
            return Some(RoleIcon::Image(role_icon_url(role, hash)));
        }
        role_of.emoji.clone().map(RoleIcon::Emoji)
    }

    /// A member's name in a server: their nickname, else their user name; `None` when neither
    /// was heard.
    pub fn member_name(&self, guild: u64, user: u64) -> Option<String> {
        self.lock().user_name(guild, user)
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

    /// Whether the dispatch `name` is one the model learns from ([`Permissions::observe_dispatch`]).
    pub fn learns_from(name: &str) -> bool {
        is_one_of(name, EVENTS)
    }

    /// Lets the model learn from a gateway dispatch, for a plugin that needs
    /// [`Permissions::effective`] while PermissionsViewer is off (MessageClickActions, task
    /// 2.4.18). Events the model does not learn from are ignored. Feeding what PermissionsViewer
    /// feeds too is harmless: every event only restates what it carries.
    pub fn observe_dispatch(&self, name: &str, payload: &Val, me: Option<u64>) {
        if Permissions::learns_from(name) {
            self.lock().observe(name, dispatch_data(payload), me);
        }
    }

    /// Whether `user` has permission `bit` in `channel` of `guild` (see
    /// [`Permissions::effective`]); `None` when that is not known.
    pub fn can(&self, guild: u64, user: u64, channel: u64, bit: u8) -> Option<bool> {
        self.effective(guild, user, Some(channel))
            .map(|mask| mask & (1u64 << bit) != 0)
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

/// The user menu entry, which the profile's roles button runs too (2.4.16).
pub const MENU_USER: &str = "user_permissions";
const MENU_SERVER: &str = "server_permissions";
const MENU_CHANNEL: &str = "channel_permissions";
/// The windows' modal id: one window at a time, a new one replaces it.
const WINDOW: &str = "permissions";
/// The user window's "Role Details" button (Vencord's popout): the member's roles window.
pub const ROLE_DETAILS: &str = "roles";
/// The user window's sort-order switch (Vencord's popout header).
pub const SORT_ORDER: &str = "sort";
const WINDOW_CLOSE: &str = "close";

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

/// A holder's role icon, for the windows that show them.
pub type IconOf<'a> = &'a dyn Fn(&Holder) -> Option<RoleIcon>;

fn holder_name(host: &dyn Host, holder: &Holder) -> String {
    match (&holder.kind, &holder.name) {
        (HolderKind::Owner, _) => host.t("window-owner", &[]),
        (_, Some(name)) => name.clone(),
        (_, None) => host.t("window-unknown", &[("id", &holder.id.to_string())]),
    }
}

/// A holder's name with its role's emoji before it, and its role's picture, if any.
fn holder_label(host: &dyn Host, holder: &Holder, icon_of: IconOf<'_>) -> (String, Option<String>) {
    let name = holder_name(host, holder);
    if holder.kind != HolderKind::Role {
        return (name, None);
    }
    match icon_of(holder) {
        Some(RoleIcon::Emoji(emoji)) => (format!("{emoji} {name}"), None),
        Some(RoleIcon::Image(url)) => (name, Some(url)),
        None => (name, None),
    }
}

/// One line of a window, with the picture shown above it (a role's icon).
struct Line {
    text: String,
    picture: Option<String>,
}

/// Lines as body items, each within [`MAX_TEXT`], at most `room` of them; one more says how many
/// lines did not fit. A line's picture comes before it while it leaves room for the line.
fn lines_as_items(host: &dyn Host, lines: &[Line], room: usize) -> Vec<ModalItem> {
    let mut items: Vec<ModalItem> = Vec::new();
    let mut chunk = String::new();
    let mut left = lines.len();
    for Line { text, picture } in lines {
        let line: String = text.chars().take(MAX_TEXT).collect();
        if let Some(url) = picture
            && items.len() + usize::from(!chunk.is_empty()) + 2 <= room
        {
            if !chunk.is_empty() {
                items.push(ModalItem::Text(std::mem::take(&mut chunk)));
            }
            items.push(ModalItem::Image {
                url: url.clone(),
                width: ROLE_ICON_SIDE,
                height: ROLE_ICON_SIDE,
            });
        }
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

#[cfg(test)]
fn window(host: &dyn Host, title: &str, head: Vec<ModalItem>, lines: &[String]) -> Modal {
    let lines: Vec<Line> = lines
        .iter()
        .map(|text| Line {
            text: text.clone(),
            picture: None,
        })
        .collect();
    window_of(host, title, head, &lines)
}

fn window_of(host: &dyn Host, title: &str, head: Vec<ModalItem>, lines: &[Line]) -> Modal {
    let room = MAX_PARTS - head.len() - 1;
    let mut modal = Modal::new(WINDOW, title.to_string());
    for item in head.into_iter().chain(lines_as_items(host, lines, room)) {
        modal = modal.with(item);
    }
    modal.button(ModalButton::new(WINDOW_CLOSE, host.t("window-close", &[])))
}

/// The user window: Vencord's popout and the roles of its modal, with its "Role Details" button
/// ([`ROLE_DETAILS`]).
pub fn user_window(host: &dyn Host, user: &UserPermissions) -> Modal {
    user_window_with_icons(host, user, &|_| None)
}

/// [`user_window`], each role named with its emoji.
pub fn user_window_with_icons(
    host: &dyn Host,
    user: &UserPermissions,
    icon_of: IconOf<'_>,
) -> Modal {
    let mut head = Vec::new();
    if user.owner {
        head.push(ModalItem::Alert(host.t("window-is-owner", &[])));
    }
    let roles: Vec<String> = user
        .holders
        .iter()
        .filter(|h| h.kind == HolderKind::Role)
        .map(|h| holder_label(host, h, icon_of).0)
        .collect();
    head.push(ModalItem::Muted(
        host.t("window-roles", &[("roles", &roles.join(", "))]),
    ));
    let lines: Vec<Line> = user
        .granted
        .iter()
        .map(|g| {
            let by = user
                .holders
                .get(g.by)
                .map(|h| holder_name(host, h))
                .unwrap_or_default();
            Line {
                text: format!("{} — {by}", permission_name(g.bit)),
                picture: None,
            }
        })
        .collect();
    let title = host.t("menu-user-permissions", &[]);
    let details = ModalButton::new(ROLE_DETAILS, host.t("window-role-details", &[])).keep_open();
    let sort_label = match user.sort {
        SortOrder::HighestRole => "window-sort-highest",
        SortOrder::LowestRole => "window-sort-lowest",
    };
    let sort = ModalButton::new(SORT_ORDER, host.t(sort_label, &[])).keep_open();
    let mut modal = window_of(host, &title, head, &lines);
    // The switch and "Role Details" before "Close", as Vencord's popout has them in its header.
    modal.buttons.insert(0, details);
    modal.buttons.insert(0, sort);
    modal
}

/// Each holder with what it allows and, with `denials` (a channel's overwrites), what it denies:
/// a role denies everything it does not allow, which says nothing.
pub fn holders_window(host: &dyn Host, title: &str, holders: &[Holder], denials: bool) -> Modal {
    holders_window_with_icons(host, title, holders, denials, &|_| None)
}

/// [`holders_window`] with each role's icon beside its name (Vencord's role list).
pub fn holders_window_with_icons(
    host: &dyn Host,
    title: &str,
    holders: &[Holder],
    denials: bool,
    icon_of: IconOf<'_>,
) -> Modal {
    let lines: Vec<Line> = holders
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
            let (mut line, picture) = holder_label(host, h, icon_of);
            line.push_str(": ");
            line.push_str(&if allowed.is_empty() {
                "—".to_string()
            } else {
                allowed
            });
            if denials && !denied.is_empty() {
                line.push_str(&host.t("window-denies", &[("list", &denied)]));
            }
            Line {
                text: line,
                picture,
            }
        })
        .collect();
    window_of(host, title, Vec::new(), &lines)
}

pub struct PermissionsViewer {
    manifest: Manifest,
    model: Arc<Permissions>,
    /// The server and the member of the open user window, for its "Role Details".
    window: Mutex<Option<(u64, u64)>>,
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
            MenuEntry::new(MENU_USER, "menu-view-permissions")
                .with_icon("ShieldLock")
                .in_menu(MenuKind::User),
            MenuEntry::new(MENU_SERVER, "menu-view-permissions")
                .with_icon("ShieldLock")
                .in_menu(MenuKind::Server),
            MenuEntry::new(MENU_CHANNEL, "menu-view-permissions")
                .with_icon("ShieldLock")
                .in_menu(MenuKind::Channel),
        ];
        PermissionsViewer {
            manifest: m,
            model,
            window: Mutex::new(None),
        }
    }

    fn window_target(&self) -> MutexGuard<'_, Option<(u64, u64)>> {
        self.window.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A role's icon in `guild`, for the windows.
    fn icon_in(&self, guild: u64) -> impl Fn(&Holder) -> Option<RoleIcon> + '_ {
        move |holder: &Holder| self.model.role_icon(guild, holder.id)
    }

    /// Vencord's sort-order switch: the other order, saved, and the user window drawn in it.
    fn switch_sort(&self, host: &mut dyn Host) {
        let sort = {
            let mut state = self.model.lock();
            let sort = state.sort.flipped();
            state.sort = sort;
            state.written = Some(sort);
            sort
        };
        if let Err(e) = host.set_setting("permissionsSortOrder", Val::Int(sort.value())) {
            host.log(&format!("permissions_viewer: sort order not saved ({e})"));
        }
        let Some((guild, user)) = *self.window_target() else {
            return;
        };
        let Some(found) = self.model.user(guild, user) else {
            return;
        };
        let modal = user_window_with_icons(host, &found, &self.icon_in(guild));
        if let Err(e) = host.open_modal(modal) {
            host.log(&format!("permissions_viewer: no window ({e})"));
        }
    }

    /// Vencord's "Role Details": the member's roles (the owner first), each with what it allows,
    /// titled with their name.
    fn role_details(&self, host: &mut dyn Host) {
        let Some((guild, user)) = *self.window_target() else {
            return;
        };
        let Some(found) = self.model.user(guild, user) else {
            let body = host.t("perm-not-known", &[]);
            return host.notify("PermissionsViewer", &body);
        };
        let name = self
            .model
            .member_name(guild, user)
            .unwrap_or_else(|| host.t("window-unknown", &[("id", &user.to_string())]));
        let title = host.t("window-member-roles", &[("name", &name)]);
        let modal =
            holders_window_with_icons(host, &title, &found.holders, false, &self.icon_in(guild));
        if let Err(e) = host.open_modal(modal) {
            host.log(&format!("permissions_viewer: no window ({e})"));
        }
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
            } => {
                let modal = self
                    .model
                    .user(guild, user_id)
                    .map(|u| user_window_with_icons(host, &u, &self.icon_in(guild)));
                if modal.is_some() {
                    *self.window_target() = Some((guild, user_id));
                }
                modal
            }
            UiEvent::UserMenuAction {
                entry: MENU_USER, ..
            } => {
                let body = host.t("perm-no-server", &[]);
                return host.notify("PermissionsViewer", &body);
            }
            UiEvent::ServerMenuAction {
                entry: MENU_SERVER,
                guild_id,
            } => Some(self.model.roles(guild_id))
                .filter(|roles| !roles.is_empty())
                .map(|roles| {
                    let title = host.t("menu-server-permissions", &[]);
                    holders_window_with_icons(host, &title, &roles, false, &self.icon_in(guild_id))
                }),
            UiEvent::ChannelMenuAction {
                entry: MENU_CHANNEL,
                channel_id,
                guild_id,
            } => {
                let holders = self.model.channel(channel_id);
                let title = host.t("menu-channel-permissions", &[]);
                Some(match guild_id {
                    Some(guild) => holders_window_with_icons(
                        host,
                        &title,
                        &holders,
                        true,
                        &self.icon_in(guild),
                    ),
                    None => holders_window(host, &title, &holders, true),
                })
            }
            _ => return,
        };
        let Some(modal) = modal else {
            let body = host.t("perm-not-known", &[]);
            return host.notify("PermissionsViewer", &body);
        };
        if let Err(e) = host.open_modal(modal) {
            host.log(&format!("permissions_viewer: no window ({e})"));
            let body = host.t("perm-no-window", &[]);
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

    fn wants_gateway(&self) -> bool {
        true
    }

    fn wants(&self, event: &EventKind) -> bool {
        match event {
            EventKind::Dispatch { name } => is_one_of(name, EVENTS),
            EventKind::RestResponse { method, route } => profile_user(method, route).is_some(),
            EventKind::Ui { name } => matches!(
                *name,
                "user_menu_action"
                    | "server_menu_action"
                    | "channel_menu_action"
                    | "modal_action"
                    | "modal_closed"
            ),
            _ => false,
        }
    }

    fn on_event(&self, host: &mut dyn Host, event: Event<'_>) -> Verdict {
        match event {
            Event::Dispatch { name, payload, .. } if is_one_of(name, EVENTS) => {
                let (sort, me) = (SortOrder::read(host), host.self_id());
                let mut state = self.model.lock();
                state.read_sort(sort);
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
                    state.read_sort(SortOrder::read(host));
                    state.me = host.self_id().or(state.me);
                    state.member(guild, user, member);
                    if let Some(u) = body.get("user") {
                        state.users.learn(u);
                    }
                }
            }
            Event::Ui(UiEvent::ModalAction {
                modal: WINDOW,
                action: ROLE_DETAILS,
            }) => self.role_details(host),
            Event::Ui(UiEvent::ModalAction {
                modal: WINDOW,
                action: SORT_ORDER,
            }) => self.switch_sort(host),
            Event::Ui(UiEvent::ModalClosed {
                modal: WINDOW,
                reason,
            }) => {
                // A window replaced by the next one is not the user closing it.
                if reason != phoecord_core::CloseReason::Replaced {
                    *self.window_target() = None;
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

    /// Mod gets a picture and Helper an emoji.
    fn icons(chain: &Chain, h: &mut Cfg) {
        let role = |id: &str, name: &str, position: u8, bits: &[u8], icon: &str| {
            format!(
                r#"{{"guild_id":"1","role":{{"id":"{id}","name":"{name}","position":{position},"permissions":"{}",{icon}}}}}"#,
                set(bits)
            )
        };
        let mod_role = role("20", "Mod", 2, &[KICK, BAN], r#""icon":"a_0f9e""#);
        let helper = role("30", "Helper", 1, &[KICK], r#""unicode_emoji":"🛡""#);
        feed(chain, h, "GUILD_ROLE_UPDATE", &mod_role);
        feed(chain, h, "GUILD_ROLE_UPDATE", &helper);
    }

    #[test]
    fn a_roles_icon_is_its_picture_else_its_emoji() {
        let (model, chain, mut h) = setup();
        server(&chain, &mut h);
        assert_eq!(model.role_icon(1, 20), None);
        icons(&chain, &mut h);
        assert_eq!(
            model.role_icon(1, 20),
            Some(RoleIcon::Image(
                "https://cdn.discordapp.com/role-icons/20/a_0f9e.webp?size=40&quality=lossless"
                    .into()
            ))
        );
        assert_eq!(model.role_icon(1, 30), Some(RoleIcon::Emoji("🛡".into())));
        assert_eq!(model.role_icon(1, 99), None);
        assert_eq!(model.role_icon(2, 20), None);
        // A hash that is not one is not put in a link.
        feed(
            &chain,
            &mut h,
            "GUILD_ROLE_UPDATE",
            r#"{"guild_id":"1","role":{"id":"20","name":"Mod","icon":"../x?y"}}"#,
        );
        assert_eq!(model.role_icon(1, 20), None);
        assert_eq!(model.member_name(1, 6).as_deref(), Some("Bobby"));
        assert_eq!(model.member_name(1, 5).as_deref(), Some("ann"));
        assert_eq!(model.member_name(1, 77), None);
    }

    #[test]
    fn the_sort_switch_saves_the_other_order_and_draws_the_window_in_it() {
        let (model, chain, mut h) = setup();
        server(&chain, &mut h);
        let plugin = PermissionsViewer::with_model(model.clone());
        let mut host = crate::testutil::Rec {
            draws_modals: true,
            ..Default::default()
        };
        let open = UiEvent::UserMenuAction {
            entry: MENU_USER,
            user_id: 5,
            guild_id: Some(1),
            channel_id: None,
        };
        plugin.on_event(&mut host, Event::Ui(open));
        let kick = |modal: &Modal| {
            texts(modal)
                .join("\n")
                .lines()
                .find(|l| l.starts_with("Kick Members — "))
                .map(str::to_string)
        };
        let highest = kick(&host.modals[0]).unwrap();
        assert_eq!(host.modals[0].buttons[0].label, "Sort: Highest Role");
        let switch = UiEvent::ModalAction {
            modal: WINDOW,
            action: SORT_ORDER,
        };
        plugin.on_event(&mut host, Event::Ui(switch));
        assert_eq!(
            host.written,
            [("permissionsSortOrder".to_string(), Val::Int(1))]
        );
        let lowest = &host.modals[1];
        assert_eq!(lowest.buttons[0].label, "Sort: Lowest Role");
        assert_ne!(
            kick(lowest).unwrap(),
            highest,
            "the lowest role is named now"
        );

        // The config not applied yet: a dispatch reading the old value keeps what was written.
        let mut old = crate::testutil::Rec::default();
        let mut payload = j(r#"{"d":{"guild_id":"1","roles":[]}}"#);
        plugin.on_event(
            &mut old,
            Event::Dispatch {
                name: "GUILD_ROLE_UPDATE",
                payload: &mut payload,
                extra: &mut Vec::new(),
            },
        );
        assert_eq!(model.lock().sort, SortOrder::LowestRole);
        // Once the setting says it too, the setting rules again.
        let mut applied = crate::testutil::Rec::default();
        applied
            .settings
            .insert("permissionsSortOrder".into(), Val::Int(1));
        let mut payload = j(r#"{"d":{"guild_id":"1","roles":[]}}"#);
        plugin.on_event(
            &mut applied,
            Event::Dispatch {
                name: "GUILD_ROLE_UPDATE",
                payload: &mut payload,
                extra: &mut Vec::new(),
            },
        );
        assert_eq!(model.lock().written, None);
        let mut payload = j(r#"{"d":{"guild_id":"1","roles":[]}}"#);
        plugin.on_event(
            &mut old,
            Event::Dispatch {
                name: "GUILD_ROLE_UPDATE",
                payload: &mut payload,
                extra: &mut Vec::new(),
            },
        );
        assert_eq!(
            model.lock().sort,
            SortOrder::HighestRole,
            "changed elsewhere"
        );

        // Switching twice comes back.
        plugin.on_event(&mut host, Event::Ui(switch));
        assert_eq!(host.written.last().unwrap().1, Val::Int(1));
    }

    #[test]
    fn role_details_opens_the_members_roles_with_their_icons() {
        let (model, chain, mut h) = setup();
        server(&chain, &mut h);
        icons(&chain, &mut h);
        let plugin = PermissionsViewer::with_model(model.clone());
        let mut host = crate::testutil::Rec {
            draws_modals: true,
            ..Default::default()
        };
        // The profile's roles button runs the user menu entry.
        let open = UiEvent::UserMenuAction {
            entry: MENU_USER,
            user_id: 5,
            guild_id: Some(1),
            channel_id: None,
        };
        plugin.on_event(&mut host, Event::Ui(open));
        let popout = &host.modals[0];
        assert_eq!(texts(popout)[0], "Roles: Mod, 🛡 Helper, @everyone");
        let ids: Vec<&str> = popout.buttons.iter().map(|b| b.id.as_str()).collect();
        assert_eq!(ids, [SORT_ORDER, ROLE_DETAILS, "close"]);
        assert!(popout.buttons[0].keep_open && popout.buttons[1].keep_open);
        for name in ["modal_action", "modal_closed"] {
            assert!(plugin.wants(&EventKind::Ui { name }));
        }
        let details = UiEvent::ModalAction {
            modal: WINDOW,
            action: ROLE_DETAILS,
        };
        plugin.on_event(&mut host, Event::Ui(details));
        let roles = &host.modals[1];
        assert_eq!(roles.title, "ann Permissions");
        assert_eq!(roles.check(), Ok(()));
        assert_eq!(
            roles.body,
            [
                ModalItem::Image {
                    url: "https://cdn.discordapp.com/role-icons/20/a_0f9e.webp?size=40&quality=lossless"
                        .into(),
                    width: ROLE_ICON_SIDE,
                    height: ROLE_ICON_SIDE,
                },
                ModalItem::Text(
                    "Mod: Kick Members, Ban Members\n🛡 Helper: Kick Members\n@everyone: View Channel, Send Messages"
                        .into()
                ),
            ]
        );
        // The new window replacing the popout does not forget whose it was; the user closing it
        // does.
        let replaced = UiEvent::ModalClosed {
            modal: WINDOW,
            reason: phoecord_core::CloseReason::Replaced,
        };
        plugin.on_event(&mut host, Event::Ui(replaced));
        plugin.on_event(&mut host, Event::Ui(details));
        assert_eq!(host.modals.len(), 3);
        let closed = UiEvent::ModalClosed {
            modal: WINDOW,
            reason: phoecord_core::CloseReason::Escape,
        };
        plugin.on_event(&mut host, Event::Ui(closed));
        plugin.on_event(&mut host, Event::Ui(details));
        assert_eq!(host.modals.len(), 3);
        assert!(host.notes.is_empty());
    }

    #[test]
    fn a_roles_picture_is_left_out_where_the_window_has_no_room_for_it() {
        let lines: Vec<Line> = (0..40)
            .map(|n| Line {
                text: format!("role {n}"),
                picture: Some(format!("https://cdn.discordapp.com/role-icons/{n}/ab.webp")),
            })
            .collect();
        let modal = window_of(&Cfg::default(), "t", Vec::new(), &lines);
        assert_eq!(modal.check(), Ok(()));
        assert!(modal.body.len() <= MAX_PARTS);
        // Every line is there: those past the room are text alone.
        let text: String = texts(&modal)
            .into_iter()
            .filter(|t| !t.starts_with("Image"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            text.contains("role 0") && text.contains("role 39"),
            "{text}"
        );
        assert!(!text.contains("more"));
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
            (stranger, "perm-not-known"),
            (no_server, "perm-no-server"),
            (no_modals, "perm-no-window"),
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
