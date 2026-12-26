//! ShowHiddenChannels: the channels you cannot open, in the channel list (Vencord:
//! ShowHiddenChannels). Task 4.5.5.
//!
//! Adapted from Vencord `src/plugins/showHiddenChannels/` (GPL-3.0-or-later, Copyright (c) 2022
//! Vendicated and contributors; authors BigDuck, AverageReactEnjoyer, D3SOX, Ven, Nuckyz, Nickyux,
//! Rini). Since 2026 Discord sends a channel you may not view obfuscated: its name is
//! `___hidden___`, its flags carry [`OBFUSCATED`], and its only overwrite denies `@everyone` the
//! View Channel permission. Its id, type, place and category are real, and so is who sits in a
//! voice channel. Nothing can bring back the name or the topic: Discord does not send them.
//!
//! Vencord patches the client's checks. Here the gateway payload says what the client needs to
//! list the channel by itself ([`open_up`]): the name "No Access", the flag gone, and an
//! overwrite for you alone that allows View Channel and denies all else. The overwrite that
//! denies `@everyone` stays, so the client draws its own lock.
//!
//! **Nothing about such a channel is asked of Discord.** The client believes it may read the
//! channel, so every REST call to `/channels/{id}` of one is answered here: the history with one
//! message that says what is known ([`HiddenChannel::card`]), all else with Discord's own
//! "Missing Access". A voice join is dropped, and the channel is taken out of the member list
//! subscriptions.
//!
//! When you are given access Discord sends the channel in full (`CHANNEL_UPDATE`): it is a
//! normal channel from then on.
//!
//! Not ported: `showMode` (the lock is the client's own) and the lock screen of channels you can
//! see but not join.

use crate::commands::local_message;
use crate::state::{Shared, dispatch_data, dispatch_data_mut, is_one_of};
use phoecord_core::{Event, EventKind, Host, Manifest, Plugin, Val, Verdict};
use std::collections::HashMap;

const PLUGIN_ID: &str = "show_hidden_channels";

/// The channel flag of a channel Discord sent without its name (`CHANNEL_OBFUSCATED`).
const OBFUSCATED: i64 = 1 << 17;
const VIEW_CHANNEL: u64 = 1 << 10;
const READ_HISTORY: u64 = 1 << 16;
/// What your overwrite denies: every permission bit but the two above, within what fits Discord's
/// numbers in either wire format.
const DENIED: u64 = ((1 << 53) - 1) & !(VIEW_CHANNEL | READ_HISTORY);
const VOICE: i64 = 2;
const CATEGORY: i64 = 4;
const STAGE: i64 = 13;
const DISCORD_EPOCH_MS: u64 = 1_420_070_400_000;

const EVENTS: &[&str] = &[
    "READY",
    "GUILD_CREATE",
    "GUILD_DELETE",
    "CHANNEL_CREATE",
    "CHANNEL_UPDATE",
    "CHANNEL_DELETE",
];
/// The gateway ops that name a channel: voice state update, and the two member list subscriptions.
const VOICE_STATE: i64 = 4;
const SUBSCRIBE: i64 = 14;
const SUBSCRIBE_BULK: i64 = 37;

/// What Discord still tells about a channel you cannot view.
#[derive(Clone, Debug, PartialEq)]
struct HiddenChannel {
    guild: Option<u64>,
    kind: i64,
    category: Option<u64>,
}

/// One account's channels. The account switcher keeps a connection for each account, and what one
/// may not view another may.
#[derive(Default)]
struct State {
    hidden: HashMap<u64, HiddenChannel>,
    /// The names of the categories you can see.
    categories: HashMap<u64, String>,
}

/// An id in the shape of `sample`: an integer where the payload has integers
/// (ETF), else a string (JSON).
fn like(sample: Option<&Val>, n: u64) -> Val {
    match sample {
        Some(Val::Int(_)) => Val::Int(n as i64),
        _ => Val::Str(n.to_string()),
    }
}

fn flags(channel: &Val) -> i64 {
    channel.get("flags").and_then(Val::as_i64).unwrap_or(0)
}

/// Makes the client list an obfuscated channel for `me`, under `name`.
fn open_up(channel: &mut Val, me: u64, name: &str) {
    let id = channel.get("id").cloned();
    // The keys in the channel's own style: atoms in ETF, strings in JSON.
    let atoms = matches!(&*channel, Val::Map(m) if matches!(m.first(), Some((Val::Atom(_), _))));
    let mine = Val::Map(
        [
            ("id", like(id.as_ref(), me)),
            ("type", Val::Int(1)),
            ("allow", Val::Str((VIEW_CHANNEL | READ_HISTORY).to_string())),
            ("deny", Val::Str(DENIED.to_string())),
        ]
        .into_iter()
        .map(|(k, v)| match atoms {
            true => (Val::Atom(k.into()), v),
            false => (Val::Str(k.into()), v),
        })
        .collect(),
    );
    let left = flags(channel) & !OBFUSCATED;
    channel.set("flags", Val::Int(left));
    channel.set("name", Val::Str(name.into()));
    // No unread mark for messages nobody can show you.
    if channel.get("last_message_id").is_some() {
        channel.set("last_message_id", Val::Null);
    }
    match channel
        .get_mut("permission_overwrites")
        .and_then(Val::as_list_mut)
    {
        Some(list) => {
            list.retain(|o| o.id_at(&["id"]) != Some(me));
            list.push(mine);
        }
        None => channel.set("permission_overwrites", Val::List(vec![mine])),
    }
}

/// How a hidden channel is shown: to whom, under which name, and whether only voice ones are.
struct How {
    me: u64,
    name: String,
    voice: bool,
}

/// The accounts, by id.
type Accounts = HashMap<u64, State>;

/// The channels of the account the host names; of any that has some when it names none.
fn of_account(accounts: &Accounts, me: Option<u64>) -> Option<&State> {
    match me {
        Some(me) => accounts.get(&me),
        None => accounts.values().find(|s| !s.hidden.is_empty()),
    }
}

impl State {
    /// One channel of a payload; `true` when it was changed.
    fn channel(&mut self, channel: &mut Val, guild: Option<u64>, how: &How) -> bool {
        let Some(id) = channel.id_at(&["id"]) else {
            return false;
        };
        let kind = channel.get("type").and_then(Val::as_i64).unwrap_or(0);
        if flags(channel) & OBFUSCATED == 0 {
            self.hidden.remove(&id);
            if kind == CATEGORY
                && let Some(n) = channel.str_at(&["name"])
            {
                self.categories.insert(id, n.to_string());
            }
            return false;
        }
        self.categories.remove(&id);
        if how.voice && !matches!(kind, VOICE | STAGE | CATEGORY) {
            self.hidden.remove(&id);
            return false;
        }
        self.hidden.insert(
            id,
            HiddenChannel {
                guild,
                kind,
                category: channel.id_at(&["parent_id"]),
            },
        );
        open_up(channel, how.me, &how.name);
        true
    }

    fn guild(&mut self, guild: &mut Val, how: &How) -> bool {
        let id = guild.id_at(&["id"]);
        let Some(channels) = guild.get_mut("channels").and_then(Val::as_list_mut) else {
            return false;
        };
        let mut changed = false;
        for channel in channels {
            changed |= self.channel(channel, id, how);
        }
        changed
    }

    fn dispatch(&mut self, event: &str, d: &mut Val, how: &How) -> bool {
        match event {
            "READY" => {
                self.hidden.clear();
                self.categories.clear();
                let Some(guilds) = d.get_mut("guilds").and_then(Val::as_list_mut) else {
                    return false;
                };
                let mut changed = false;
                for guild in guilds {
                    changed |= self.guild(guild, how);
                }
                changed
            }
            "GUILD_CREATE" => self.guild(d, how),
            "GUILD_DELETE" => {
                if let Some(id) = d.id_at(&["id"]) {
                    self.hidden.retain(|_, c| c.guild != Some(id));
                }
                false
            }
            "CHANNEL_CREATE" | "CHANNEL_UPDATE" => {
                let guild = d.id_at(&["guild_id"]);
                self.channel(d, guild, how)
            }
            "CHANNEL_DELETE" => {
                if let Some(id) = d.id_at(&["id"]) {
                    self.hidden.remove(&id);
                    self.categories.remove(&id);
                }
                false
            }
            _ => false,
        }
    }

    /// What is known about the channel, as the one message of its history.
    fn card(&self, id: u64, host: &dyn Host) -> Option<String> {
        let c = self.hidden.get(&id)?;
        let kind = host.t(
            match c.kind {
                VOICE => "shc-kind-voice",
                STAGE => "shc-kind-stage",
                5 => "shc-kind-announcement",
                15 => "shc-kind-forum",
                16 => "shc-kind-media",
                _ => "shc-kind-text",
            },
            &[],
        );
        let category = match c.category {
            None => host.t("shc-category-none", &[]),
            Some(p) => match self.categories.get(&p) {
                Some(name) => name.clone(),
                None => host.t("shc-category-hidden", &[]),
            },
        };
        let created = format!("<t:{}:D>", ((id >> 22) + DISCORD_EPOCH_MS) / 1000);
        Some(
            [
                format!("🔒 **{kind}**"),
                host.t("shc-why", &[]),
                host.t("shc-category", &[("name", &category)]),
                host.t("shc-created", &[("date", &created)]),
            ]
            .join("\n"),
        )
    }
}

/// The channel a REST route is about, and what follows its id.
fn channel_route(route: &str) -> Option<(u64, &str)> {
    let rest = route.split('?').next()?.strip_prefix("/channels/")?;
    let (id, tail) = rest.split_once('/').unwrap_or((rest, ""));
    Some((id.parse().ok()?, tail))
}

/// Discord's own answer to a request for a channel you may not view.
fn missing_access() -> Verdict {
    let mut body = Val::map();
    body.set("message", Val::Str("Missing Access".into()));
    body.set("code", Val::Int(50001));
    Verdict::Reply {
        status: 403,
        body: Some(body),
    }
}

/// Takes the hidden channels out of every `channels` map of a subscription; `true` when one was
/// there.
fn unsubscribe(v: &mut Val, hidden: &HashMap<u64, HiddenChannel>) -> bool {
    let Val::Map(entries) = v else { return false };
    let mut changed = false;
    for (key, value) in entries {
        if key.as_str() == Some("channels")
            && let Val::Map(channels) = value
        {
            let before = channels.len();
            channels.retain(|(id, _)| {
                let id = id.snowflake().or_else(|| id.as_str()?.parse().ok());
                !id.is_some_and(|id| hidden.contains_key(&id))
            });
            changed |= channels.len() != before;
        } else {
            changed |= unsubscribe(value, hidden);
        }
    }
    changed
}

pub struct ShowHiddenChannels {
    manifest: Manifest,
    accounts: Shared<Accounts>,
}

impl ShowHiddenChannels {
    pub fn new() -> ShowHiddenChannels {
        let mut m = Manifest::new(
            PLUGIN_ID,
            "ShowHiddenChannels",
            env!("CARGO_PKG_VERSION"),
            "Lists the channels you cannot open as \"No Access\", with who is in the voice ones",
        );
        m.authors = [
            "BigDuck",
            "AverageReactEnjoyer",
            "D3SOX",
            "Ven",
            "Nuckyz",
            "Nickyux",
            "Rini",
        ]
        .map(Into::into)
        .to_vec();
        m.vencord = Some("ShowHiddenChannels".into());
        ShowHiddenChannels {
            manifest: m,
            accounts: Shared::new(Accounts::new()),
        }
    }
}

impl Default for ShowHiddenChannels {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for ShowHiddenChannels {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn wants(&self, event: &EventKind) -> bool {
        match event {
            EventKind::Dispatch { name } => is_one_of(name, EVENTS),
            EventKind::RestRequest { route, .. } => channel_route(route).is_some_and(|(id, _)| {
                let accounts = self.accounts.lock();
                accounts.values().any(|s| s.hidden.contains_key(&id))
            }),
            EventKind::Send { op } => matches!(*op, VOICE_STATE | SUBSCRIBE | SUBSCRIBE_BULK),
            _ => false,
        }
    }

    fn wants_gateway(&self) -> bool {
        true
    }

    fn on_event(&self, host: &mut dyn Host, event: Event<'_>) -> Verdict {
        match event {
            Event::Dispatch { name, payload, .. } => {
                let d = dispatch_data_mut(payload);
                let login = match name {
                    "READY" => d.id_at(&["user", "id"]),
                    _ => None,
                };
                let Some(me) = login.or(host.self_id()) else {
                    return Verdict::Pass;
                };
                let how = How {
                    me,
                    name: host.t("shc-name", &[]),
                    voice: host.setting("voiceOnly").and_then(|v| v.as_bool()) == Some(true),
                };
                let mut accounts = self.accounts.lock();
                let state = accounts.entry(me).or_default();
                let changed = state.dispatch(name, d, &how);
                if name == "READY" {
                    host.log(&format!("{} channels without access", state.hidden.len()));
                }
                if changed {
                    Verdict::Changed
                } else {
                    Verdict::Pass
                }
            }
            Event::RestRequest { method, route, .. } => {
                let Some((id, tail)) = channel_route(route) else {
                    return Verdict::Pass;
                };
                let accounts = self.accounts.lock();
                let state = of_account(&accounts, host.self_id());
                let Some(card) = state.and_then(|s| s.card(id, host)) else {
                    return Verdict::Pass;
                };
                if (method, tail) != ("GET", "messages") {
                    return missing_access();
                }
                // Older or newer pages, or a jump to a message: the card is all there is.
                let paged = host.request_query().is_some_and(|q| {
                    ["before=", "after=", "around="]
                        .iter()
                        .any(|p| q.contains(p))
                });
                let messages = if paged {
                    Vec::new()
                } else {
                    vec![dispatch_data(&local_message(id, &card)).clone()]
                };
                Verdict::Reply {
                    status: 200,
                    body: Some(Val::List(messages)),
                }
            }
            Event::Send { op, payload } => {
                let accounts = self.accounts.lock();
                let Some(state) = of_account(&accounts, host.self_id()) else {
                    return Verdict::Pass;
                };
                let d = dispatch_data_mut(payload);
                if op == VOICE_STATE {
                    let joins = d
                        .id_at(&["channel_id"])
                        .is_some_and(|id| state.hidden.contains_key(&id));
                    return if joins { Verdict::Drop } else { Verdict::Pass };
                }
                if unsubscribe(d, &state.hidden) {
                    Verdict::Changed
                } else {
                    Verdict::Pass
                }
            }
            _ => Verdict::Pass,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{Cfg, j};

    const READY: &str = r#"{"op":0,"t":"READY","d":{"user":{"id":"7"},"guilds":[{"id":"1","channels":[
        {"id":"10","type":4,"name":"Rooms","flags":0},
        {"id":"11","type":0,"name":"general","flags":0,"parent_id":"10"},
        {"id":"12","type":0,"name":"___hidden___","flags":131072,"parent_id":"10","last_message_id":"99",
         "permission_overwrites":[{"id":"1","type":0,"allow":"0","deny":"1024"}]},
        {"id":"13","type":2,"name":"___hidden___","flags":131072,
         "permission_overwrites":[{"id":"1","type":0,"allow":"0","deny":"1024"}]}]}]}}"#;

    fn dispatch(p: &ShowHiddenChannels, h: &mut Cfg, name: &str, payload: &mut Val) -> Verdict {
        p.on_event(
            h,
            Event::Dispatch {
                name,
                payload,
                extra: &mut Vec::new(),
            },
        )
    }

    fn ready(h: &mut Cfg) -> (ShowHiddenChannels, Val) {
        let p = ShowHiddenChannels::new();
        let mut payload = j(READY);
        assert_eq!(dispatch(&p, h, "READY", &mut payload), Verdict::Changed);
        (p, payload)
    }

    fn channel(ready: &Val, n: usize) -> &Val {
        let guild = &ready.at(&["d", "guilds"]).unwrap().as_list()[0];
        &guild.get("channels").unwrap().as_list()[n]
    }

    fn rest(p: &ShowHiddenChannels, h: &mut Cfg, method: &str, route: &str) -> Verdict {
        p.on_event(
            h,
            Event::RestRequest {
                method,
                route,
                body: None,
            },
        )
    }

    #[test]
    fn a_hidden_channel_is_listed_for_you_alone_and_the_others_stay_as_they_are() {
        let (_, payload) = ready(&mut Cfg::default());
        assert_eq!(channel(&payload, 1), channel(&j(READY), 1));
        let c = channel(&payload, 2);
        assert_ne!(c.str_at(&["name"]), Some("___hidden___"));
        assert_eq!(flags(c), 0);
        assert_eq!(c.get("last_message_id"), Some(&Val::Null));
        let o = c.get("permission_overwrites").unwrap().as_list();
        // Everyone is still denied, so the client draws its lock.
        assert_eq!(o[0].str_at(&["deny"]), Some("1024"));
        assert_eq!(o[1].id_at(&["id"]), Some(7));
        let bits = |k| o[1].str_at(&[k]).unwrap().parse::<u64>().unwrap();
        assert_eq!(bits("allow"), VIEW_CHANNEL | READ_HISTORY);
        assert_eq!(bits("deny") & VIEW_CHANNEL, 0);
        assert_ne!(bits("deny") & (1 << 20), 0, "Connect is denied");
        assert_ne!(bits("deny") & (1 << 11), 0, "Send Messages is denied");
    }

    #[test]
    fn etf_keys_and_ids_keep_their_kind() {
        let atom = |k: &str| Val::Atom(k.into());
        let mut c = Val::Map(vec![
            (atom("id"), Val::Int(12)),
            (atom("flags"), Val::Int(OBFUSCATED)),
        ]);
        open_up(&mut c, 7, "No Access");
        let o = &c.get("permission_overwrites").unwrap().as_list()[0];
        assert_eq!(o.get("id"), Some(&Val::Int(7)));
        assert!(matches!(o, Val::Map(m) if m.iter().all(|(k, _)| matches!(k, Val::Atom(_)))));
    }

    #[test]
    fn requests_for_a_hidden_channel_never_leave() {
        let mut h = Cfg::default();
        let (p, _) = ready(&mut h);
        let wants = |route| {
            p.wants(&EventKind::RestRequest {
                method: "GET",
                route,
            })
        };
        assert!(wants("/channels/12/messages"));
        assert!(!wants("/channels/11/messages"));
        assert!(!wants("/guilds/1"));
        let Verdict::Reply { status: 200, body } = rest(&p, &mut h, "GET", "/channels/12/messages")
        else {
            panic!("the history is answered here");
        };
        let body = body.unwrap();
        assert_eq!(body.as_list().len(), 1);
        let text = body.as_list()[0].str_at(&["content"]).unwrap();
        assert!(text.contains("Rooms"), "{text}");
        h.query = Some("before=5&limit=50".into());
        assert_eq!(
            rest(&p, &mut h, "GET", "/channels/12/messages"),
            Verdict::Reply {
                status: 200,
                body: Some(Val::List(Vec::new()))
            }
        );
        for (method, route) in [
            ("POST", "/channels/12/messages"),
            ("POST", "/channels/12/typing"),
            ("GET", "/channels/12/pins"),
            ("GET", "/channels/13"),
        ] {
            assert_eq!(rest(&p, &mut h, method, route), missing_access(), "{route}");
        }
        assert_eq!(
            rest(&p, &mut h, "GET", "/channels/11/messages"),
            Verdict::Pass
        );
    }

    #[test]
    fn no_join_and_no_subscription_goes_out() {
        let mut h = Cfg::default();
        let (p, _) = ready(&mut h);
        let mut send = |op, json: &str| {
            let mut payload = j(json);
            let v = p.on_event(
                &mut h,
                Event::Send {
                    op,
                    payload: &mut payload,
                },
            );
            (v, payload)
        };
        let join = |c| format!(r#"{{"op":4,"d":{{"guild_id":"1","channel_id":{c}}}}}"#);
        assert_eq!(send(VOICE_STATE, &join("\"13\"")).0, Verdict::Drop);
        assert_eq!(send(VOICE_STATE, &join("\"11\"")).0, Verdict::Pass);
        assert_eq!(send(VOICE_STATE, &join("null")).0, Verdict::Pass);
        let (v, payload) = send(
            SUBSCRIBE_BULK,
            r#"{"op":37,"d":{"subscriptions":{"1":{"channels":{"12":[[0,99]],"11":[[0,99]]}}}}}"#,
        );
        assert_eq!(v, Verdict::Changed);
        assert_eq!(
            payload,
            j(r#"{"op":37,"d":{"subscriptions":{"1":{"channels":{"11":[[0,99]]}}}}}"#)
        );
    }

    #[test]
    fn access_given_makes_it_a_normal_channel() {
        let mut h = Cfg {
            me: Some(7),
            ..Cfg::default()
        };
        let (p, _) = ready(&mut h);
        let full = r#"{"op":0,"d":{"id":"12","guild_id":"1","type":0,"name":"staff","flags":0}}"#;
        let mut update = j(full);
        assert_eq!(
            dispatch(&p, &mut h, "CHANNEL_UPDATE", &mut update),
            Verdict::Pass
        );
        assert_eq!(update, j(full));
        assert_eq!(
            rest(&p, &mut h, "GET", "/channels/12/messages"),
            Verdict::Pass
        );
    }

    #[test]
    fn voice_only_leaves_hidden_text_channels_alone() {
        let mut h = Cfg::default().with("voiceOnly", Val::Bool(true));
        let (p, payload) = ready(&mut h);
        assert_eq!(channel(&payload, 2), channel(&j(READY), 2));
        assert_eq!(flags(channel(&payload, 3)), 0);
        assert_eq!(
            rest(&p, &mut h, "GET", "/channels/12/messages"),
            Verdict::Pass
        );
    }

    #[test]
    fn accounts_do_not_share_their_channels() {
        let mut h = Cfg::default();
        let (p, _) = ready(&mut h);
        let mut other = j(r#"{"op":0,"d":{"user":{"id":"8"},"guilds":[]}}"#);
        assert_eq!(dispatch(&p, &mut h, "READY", &mut other), Verdict::Pass);
        h.me = Some(8);
        let messages = "/channels/12/messages";
        assert_eq!(rest(&p, &mut h, "GET", messages), Verdict::Pass);
        h.me = Some(7);
        assert_ne!(rest(&p, &mut h, "GET", messages), Verdict::Pass);
    }
}
