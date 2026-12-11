//! PinDMs: pinned DMs at the top of the DM list (Vencord: PinDMs).
//!
//! Adapted from Vencord `src/plugins/pinDms/index.tsx` (GPL-3.0-or-later, Copyright (c) 2022
//! Vendicated and contributors; authors Ven, Aria). Vencord keeps a list of pinned DM channels,
//! adds "Pin DM" / "Unpin DM" to a DM's context menu and draws the pinned ones in their own
//! section above the other DMs.
//!
//! Here the plugin keeps the pinned channels in [`shared_pins`] (and in its key/value store, so
//! they survive a restart; Vencord's older `pinnedDMs` setting, a list of ids, seeds it when the
//! store has none). Its "Pin DM" and "Unpin DM" entries are in Phoenix's user menu and act on the
//! DM the menu was opened in (a menu opened on a server does nothing). The loader (task 2.3.19)
//! moves the pinned DMs to the top of the list in pin order ([`order`]) and puts a pin after
//! their name. Not ported: Vencord's own section header, categories and collapsing.
//!
//! **A pinned DM the client does not list (P.5).** A DM that was closed is not in `READY`, and
//! an id the list hook adds for it draws an empty row, since the client holds no such channel
//! (2.3.19's live runs). So the plugin keeps the recipient of each pinned DM ([`KV_SAVED`], from
//! `READY`'s `private_channels` and `users`, `CHANNEL_CREATE` and the pin itself) and, after a
//! `READY` that lacks one, sends the client a `CHANNEL_CREATE` of that DM of its own
//! ([`channel_create`]), as the gateway does when a DM is opened. Only the client is told:
//! nothing is sent to Discord, so the DM stays closed for the account and on other clients. Its
//! last message is not known, so it sorts as an old DM until one comes; the loader still puts it
//! with the pinned ones. Through the proxy's gateway path; not run on Phoenix (2.5.1).

pub mod categories;

use crate::state::dispatch_data;
use phoecord_core::{
    Event, EventKind, Host, Manifest, MenuEntry, MenuKind, Plugin, UiEvent, Val, Verdict,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

pub const PLUGIN_ID: &str = "pin_dms";
const MENU_PIN: &str = "pin_dm";
const MENU_UNPIN: &str = "unpin_dm";
/// The key/value store's key of the pinned channels, a list of ids as strings.
pub const KV_PINNED: &str = "pinned";
/// The store's key of each user's one-to-one DM, a list of `"user:channel"`: the loader's menu
/// reads it to tell "Pin DM" from "Unpin DM".
pub const KV_DMS: &str = "dms";
/// The store's key of the recipient of each pinned DM, a map of channel id to the user as the
/// gateway gives it (P.5).
pub const KV_SAVED: &str = "pinned_recipients";
/// What of a recipient is kept: the fields a DM's row draws from.
const USER_FIELDS: &[&str] = &[
    "id",
    "username",
    "global_name",
    "discriminator",
    "avatar",
    "avatar_decoration_data",
    "public_flags",
    "bot",
];
/// Vencord's older setting: the pinned channel ids, comma separated.
pub const SETTING_PINNED: &str = "pinnedDMs";
/// The most channels pinned.
const MAX_PINNED: usize = 100;
/// The most one-to-one DMs remembered.
const MAX_DMS: usize = 5000;

#[derive(Default)]
struct State {
    loaded: bool,
    ids: Vec<u64>,
    version: u64,
}

/// The pinned DM channels, in pin order.
#[derive(Default)]
pub struct Pins {
    state: Mutex<State>,
    /// The one-to-one DM of each user, from `READY` and `CHANNEL_CREATE`: Phoenix 0.1.0.2498's
    /// user menu gives the user but no channel. In the loader the read-only engine fills it, so
    /// the menu hook can tell which entry to show.
    dms: Mutex<HashMap<u64, u64>>,
}

impl Pins {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The pinned channels, first pinned first.
    pub fn pinned(&self) -> Vec<u64> {
        self.lock().ids.clone()
    }

    fn dms(&self) -> MutexGuard<'_, HashMap<u64, u64>> {
        self.dms.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn see_dm(&self, user: u64, channel: u64) {
        let mut dms = self.dms();
        if dms.len() < MAX_DMS || dms.contains_key(&user) {
            dms.insert(user, channel);
        }
    }

    /// Takes the store's DMs ([`KV_DMS`]) too: the loader's own engine may not have seen them.
    pub fn refresh_dms(&self, kv: Option<Val>) {
        for item in kv.as_ref().map(Val::as_list).unwrap_or_default() {
            let ids = item.as_str().and_then(|s| s.split_once(':'));
            if let Some((Ok(user), Ok(channel))) = ids.map(|(u, c)| (u.parse(), c.parse())) {
                self.see_dm(user, channel);
            }
        }
    }

    fn dms_value(&self) -> Val {
        let mut dms: Vec<(u64, u64)> = self.dms().iter().map(|(&u, &c)| (u, c)).collect();
        dms.sort_unstable();
        Val::List(
            dms.iter()
                .map(|(u, c)| Val::Str(format!("{u}:{c}")))
                .collect(),
        )
    }

    /// The pins after a click of `entry` on `channel`.
    fn after_click(&self, entry: &str, channel: u64) -> Vec<u64> {
        let mut ids = self.pinned();
        if entry != MENU_PIN {
            ids.retain(|&id| id != channel);
        } else if !ids.contains(&channel) && ids.len() < MAX_PINNED {
            ids.push(channel);
        }
        ids
    }

    /// A click in the user menu, applied in the loader at once so the list can be drawn again
    /// before the plugin (in the proxy) has written the store. Whether the pins changed.
    pub fn click_now(
        &self,
        entry: &str,
        user: u64,
        guild: Option<u64>,
        channel: Option<u64>,
    ) -> bool {
        let Some(channel) = channel.or_else(|| self.dm_of(user)) else {
            return false;
        };
        if guild.is_some() || (entry != MENU_PIN && entry != MENU_UNPIN) {
            return false;
        }
        let before = self.version();
        let ids = self.after_click(entry, channel);
        self.set(ids);
        self.version() != before
    }

    /// The one-to-one DM with `user`, if one was seen.
    pub fn dm_of(&self, user: u64) -> Option<u64> {
        self.dms().get(&user).copied()
    }

    /// What the menu of `user` goes by: the DM, if known, and whether it is pinned.
    pub fn menu_state(&self, user: u64, channel: Option<u64>) -> (Option<u64>, bool) {
        let channel = channel.or_else(|| self.dm_of(user));
        (channel, channel.is_some_and(|c| self.is_pinned(c)))
    }

    /// Whether the user menu shows `entry` of this plugin: only outside a server, and "Pin DM"
    /// or "Unpin DM" by whether the DM is pinned. A DM not known yet reads as not pinned; the
    /// click then looks it up.
    pub fn shows(&self, entry: &str, user: u64, guild: Option<u64>, channel: Option<u64>) -> bool {
        guild.is_none() && (entry == MENU_UNPIN) == self.menu_state(user, channel).1
    }

    /// Takes the store's pins again: the loader's list hooks run in the client's process and the
    /// menu click in the proxy's, so the loader re-reads the store the click wrote. A store that
    /// has no pins (or did not parse while it was written) changes nothing.
    pub fn refresh(&self, kv: Option<Val>) {
        if let Some(kv) = kv {
            self.set(ids_of(&kv));
        }
    }

    pub fn is_pinned(&self, channel: u64) -> bool {
        self.lock().ids.contains(&channel)
    }

    /// Changes each time the pins do: a reader keeps what it built for one version.
    pub fn version(&self) -> u64 {
        self.lock().version
    }

    /// Takes the saved pins, the store's `pinned` (else Vencord's `pinnedDMs` setting), unless
    /// they were read already. The plugin reads them on its first event; the loader (2.3.19)
    /// also does when it puts its list hook in, since in an in-process launch `READY` goes past
    /// before the plugin sees any event. Returns whether it took them.
    pub fn load_saved(&self, kv: Option<Val>, setting: Option<Val>) -> bool {
        if self.lock().loaded {
            return false;
        }
        let ids = kv.or(setting).map(|v| ids_of(&v)).unwrap_or_default();
        self.set(ids);
        true
    }

    fn set(&self, ids: Vec<u64>) {
        let mut state = self.lock();
        state.loaded = true;
        if state.ids != ids {
            state.ids = ids;
            state.version += 1;
        }
    }
}

/// The pins of the built-in plugin, which the loader's list hook reads.
pub fn shared_pins() -> Arc<Pins> {
    static SHARED: OnceLock<Arc<Pins>> = OnceLock::new();
    SHARED.get_or_init(Arc::default).clone()
}

/// The DM list's channels `ids` with the pinned ones first, in pin order; the others keep the
/// client's order. A pinned channel the list does not hold is left out. `None` when nothing
/// moves.
pub fn order(ids: &[u64], pinned: &[u64]) -> Option<Vec<u64>> {
    let first: Vec<u64> = pinned.iter().copied().filter(|p| ids.contains(p)).collect();
    if first.is_empty() || ids.starts_with(&first) {
        return None;
    }
    let mut out = first.clone();
    out.extend(ids.iter().copied().filter(|id| !first.contains(id)));
    Some(out)
}

/// Ids out of a list of strings or numbers, or a text of ids with anything between them.
fn ids_of(v: &Val) -> Vec<u64> {
    let mut out = Vec::new();
    let mut push = |id: u64| {
        if id != 0 && !out.contains(&id) && out.len() < MAX_PINNED {
            out.push(id);
        }
    };
    match v {
        Val::List(items) => items.iter().for_each(|item| match item {
            Val::Str(s) => s.parse().into_iter().for_each(&mut push),
            Val::Int(n) => u64::try_from(*n).into_iter().for_each(&mut push),
            _ => {}
        }),
        Val::Str(s) => s
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|id| id.parse().ok())
            .for_each(push),
        _ => {}
    }
    out
}

/// The one recipient of a one-to-one DM `channel`: from its `recipients`, else its
/// `recipient_ids` looked up in `users` (`READY`'s), keeping only [`USER_FIELDS`].
pub fn recipient(channel: &Val, users: &[Val]) -> Option<Val> {
    if channel.get("type").and_then(Val::as_i64) != Some(1) {
        return None;
    }
    let user = match channel.get("recipients").map(Val::as_list) {
        Some(list) if !list.is_empty() => list[0].clone(),
        _ => {
            let id = channel
                .get("recipient_ids")?
                .as_list()
                .first()?
                .snowflake()?;
            users.iter().find(|u| u.id_at(&["id"]) == Some(id))?.clone()
        }
    };
    user.id_at(&["id"])?;
    let mut out = Val::map();
    for key in USER_FIELDS {
        if let Some(v) = user.get(key) {
            out.set(key, v.clone());
        }
    }
    Some(out)
}

/// A `CHANNEL_CREATE` of the DM `channel` with `user`, shaped as the gateway's, its `s` that of
/// `frame` (the dispatch it follows).
pub fn channel_create(frame: &Val, channel: u64, user: &Val) -> Val {
    let mut d = Val::map();
    d.set("id", Val::Str(channel.to_string()));
    d.set("type", Val::Int(1));
    d.set("flags", Val::Int(0));
    d.set("recipients", Val::List(vec![user.clone()]));
    let mut p = Val::map();
    p.set("op", Val::Int(0));
    p.set("s", frame.get("s").cloned().unwrap_or(Val::Null));
    p.set("t", Val::Str("CHANNEL_CREATE".into()));
    p.set("d", d);
    p
}

/// The pinned DMs' recipients, as kept in the store.
fn saved_of(v: &Val) -> HashMap<u64, Val> {
    match v {
        Val::Map(items) => items
            .iter()
            .filter_map(|(k, user)| {
                let id = k.as_str()?.parse().ok()?;
                user.id_at(&["id"]).map(|_| (id, user.clone()))
            })
            .take(MAX_PINNED)
            .collect(),
        _ => HashMap::new(),
    }
}

pub struct PinDms {
    manifest: Manifest,
    pins: Arc<Pins>,
    /// The recipient of each one-to-one DM seen in this run, by channel.
    recipients: Mutex<HashMap<u64, Val>>,
    /// The pinned DMs' recipients, as the store keeps them; `None` until read.
    saved: Mutex<Option<HashMap<u64, Val>>>,
}

impl PinDms {
    pub fn new() -> PinDms {
        PinDms::with_model(shared_pins())
    }

    /// The plugin, keeping its pins in `pins`.
    pub fn with_model(pins: Arc<Pins>) -> PinDms {
        let mut m = Manifest::new(
            PLUGIN_ID,
            "PinDMs",
            env!("CARGO_PKG_VERSION"),
            "Pin DMs to the top of the DM list",
        );
        m.authors = vec!["Ven".into(), "Aria".into()];
        m.vencord = Some("PinDMs".into());
        m.menu = vec![
            MenuEntry::new(MENU_PIN, "menu-pin-dm")
                .with_icon("Pin")
                .in_menu(MenuKind::User),
            MenuEntry::new(MENU_UNPIN, "menu-unpin-dm")
                .with_icon("PinUprightSlash")
                .in_menu(MenuKind::User),
        ];
        PinDms {
            manifest: m,
            pins,
            recipients: Mutex::new(HashMap::new()),
            saved: Mutex::new(None),
        }
    }

    fn note_recipient(&self, channel: u64, user: Val) {
        let mut r = self
            .recipients
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if r.len() < MAX_DMS || r.contains_key(&channel) {
            r.insert(channel, user);
        }
    }

    /// The pinned DMs' recipients, read from the store the first time.
    fn saved(&self, host: &dyn Host) -> HashMap<u64, Val> {
        let mut saved = self.saved.lock().unwrap_or_else(PoisonError::into_inner);
        saved
            .get_or_insert_with(|| {
                host.kv_get(KV_SAVED)
                    .map(|v| saved_of(&v))
                    .unwrap_or_default()
            })
            .clone()
    }

    /// Keeps the recipient of each pinned DM whose recipient was seen, and drops the unpinned
    /// ones; the store is written when that changed.
    fn keep_saved(&self, host: &mut dyn Host) {
        let old = self.saved(host);
        let pinned = self.pins.pinned();
        let seen = self
            .recipients
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let new: HashMap<u64, Val> = pinned
            .iter()
            .filter_map(|id| {
                let user = seen.get(id).or_else(|| old.get(id))?;
                Some((*id, user.clone()))
            })
            .collect();
        drop(seen);
        if new == old {
            return;
        }
        let mut ids: Vec<&u64> = new.keys().collect();
        ids.sort_unstable();
        let value = Val::Map(
            ids.into_iter()
                .map(|id| (Val::Str(id.to_string()), new[id].clone()))
                .collect(),
        );
        host.kv_set(KV_SAVED, value);
        *self.saved.lock().unwrap_or_else(PoisonError::into_inner) = Some(new);
    }

    /// Remembers `channel` if it is a one-to-one DM.
    fn see_channel(&self, channel: &Val) {
        if channel.get("type").and_then(Val::as_i64) != Some(1) {
            return;
        }
        let other = channel
            .get("recipient_ids")
            .and_then(|ids| ids.as_list().first().and_then(Val::snowflake))
            .or_else(|| channel.get("recipients")?.as_list().first()?.id_at(&["id"]));
        if let (Some(id), Some(user)) = (channel.id_at(&["id"]), other) {
            self.pins.see_dm(user, id);
        }
    }

    /// The one-to-one DM with `user`: the one seen, else asked of the client's own DM list.
    fn find_dm(&self, host: &mut dyn Host, user: u64) -> Option<u64> {
        if let Some(channel) = self.pins.dm_of(user) {
            return Some(channel);
        }
        match host.rest("GET", "/users/@me/channels", None) {
            Ok(answer) => {
                for c in answer.body.as_ref().map(Val::as_list).unwrap_or_default() {
                    self.see_channel(c);
                }
            }
            Err(e) => host.log(&format!("pin_dms: the DM list was not read ({e})")),
        }
        let found = self.pins.dm_of(user);
        if found.is_none() {
            host.log("pin_dms: no one-to-one DM with the user of the menu");
        }
        found
    }

    /// Reads the pins from the store (or Vencord's setting) once.
    fn load(&self, host: &dyn Host) {
        if self.pins.lock().loaded {
            return;
        }
        self.pins
            .load_saved(host.kv_get(KV_PINNED), host.setting(SETTING_PINNED));
    }

    fn save(&self, host: &mut dyn Host, ids: Vec<u64>) {
        let list = ids.iter().map(|id| Val::Str(id.to_string())).collect();
        host.kv_set(KV_PINNED, Val::List(list));
        self.pins.set(ids);
    }
}

impl Default for PinDms {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for PinDms {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn wants(&self, event: &EventKind) -> bool {
        match event {
            // The first event of a session: the pins are read then.
            EventKind::Dispatch { name } => matches!(*name, "READY" | "CHANNEL_CREATE"),
            EventKind::Ui { name } => *name == "user_menu_action",
            _ => false,
        }
    }

    /// `READY` is how the pins are read at start.
    fn wants_gateway(&self) -> bool {
        true
    }

    fn on_event(&self, host: &mut dyn Host, event: Event<'_>) -> Verdict {
        self.load(host);
        if let Event::Dispatch {
            name,
            payload,
            extra,
        } = event
        {
            let data = dispatch_data(payload);
            if name == "READY" {
                let users = data.get("users").map(Val::as_list).unwrap_or_default();
                let mut open = Vec::new();
                for c in data
                    .get("private_channels")
                    .map(Val::as_list)
                    .unwrap_or_default()
                {
                    self.see_channel(c);
                    if let Some(id) = c.id_at(&["id"]) {
                        open.push(id);
                        if let Some(user) = recipient(c, users) {
                            self.note_recipient(id, user);
                        }
                    }
                }
                // P.5: the pinned DMs the client was not given come back as their own
                // `CHANNEL_CREATE`, after this `READY`.
                let saved = self.saved(host);
                let mut back = 0;
                for id in self.pins.pinned() {
                    if let (false, Some(user)) = (open.contains(&id), saved.get(&id)) {
                        extra.push(channel_create(payload, id, user));
                        back += 1;
                    }
                }
                // Counts only: how a live run tells whether the DMs arrived.
                let known = self.pins.dms().len();
                host.log(&format!(
                    "pin_dms: {known} one-to-one DM(s) known after READY, {back} pinned one(s) brought back"
                ));
                host.kv_set(KV_DMS, self.pins.dms_value());
                self.keep_saved(host);
            } else {
                self.see_channel(data);
                if data.get("type").and_then(Val::as_i64) == Some(1) {
                    if let (Some(id), Some(user)) = (data.id_at(&["id"]), recipient(data, &[])) {
                        self.note_recipient(id, user);
                    }
                    host.kv_set(KV_DMS, self.pins.dms_value());
                    self.keep_saved(host);
                }
            }
            return Verdict::Pass;
        }
        let Event::Ui(UiEvent::UserMenuAction {
            entry,
            user_id,
            guild_id,
            channel_id,
        }) = event
        else {
            return Verdict::Pass;
        };
        if entry != MENU_PIN && entry != MENU_UNPIN {
            return Verdict::Pass;
        }
        // A DM's menu: no server, and the channel it was opened in, else the user's DM.
        let channel = match (guild_id, channel_id) {
            (None, None) => self.find_dm(host, user_id),
            _ => channel_id,
        };
        let (None, Some(channel)) = (guild_id, channel) else {
            let (title, body) = if entry == MENU_PIN {
                ("menu-pin-dm", "pin-dms-not-a-dm")
            } else {
                ("menu-unpin-dm", "pin-dms-not-a-dm-unpin")
            };
            let (title, body) = (host.t(title, &[]), host.t(body, &[]));
            host.notify(&title, &body);
            return Verdict::Pass;
        };
        host.kv_set(KV_DMS, self.pins.dms_value());
        let verb = if entry == MENU_PIN { "pin" } else { "unpin" };
        host.log(&format!("pin_dms: {verb} {channel}"));
        let ids = self.pins.after_click(entry, channel);
        self.save(host, ids);
        self.keep_saved(host);
        Verdict::Pass
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{Rec, j};

    /// A `READY` with the one-to-one DMs `open` (channel, user), their users listed apart as
    /// Phoenix's `READY` has them.
    fn ready(open: &[(u64, u64)]) -> Val {
        let channels: Vec<String> = open
            .iter()
            .map(|(c, u)| format!(r#"{{"id":"{c}","type":1,"recipient_ids":["{u}"]}}"#))
            .collect();
        let users: Vec<String> = open
            .iter()
            .map(|(_, u)| format!(r#"{{"id":"{u}","username":"user{u}","email":"x"}}"#))
            .collect();
        j(&format!(
            r#"{{"op":0,"s":1,"t":"READY","d":{{"private_channels":[{}],"users":[{}]}}}}"#,
            channels.join(","),
            users.join(",")
        ))
    }

    fn feed_ready(p: &PinDms, h: &mut Rec, payload: &mut Val) -> Vec<Val> {
        let mut extra = Vec::new();
        p.on_event(
            h,
            Event::Dispatch {
                name: "READY",
                payload,
                extra: &mut extra,
            },
        );
        extra
    }

    #[test]
    fn a_closed_pinned_dm_comes_back_as_a_channel_create_after_ready() {
        let mut h = Rec::default();
        h.kv_set(KV_PINNED, j(r#"["10","20"]"#));
        let p = PinDms::with_model(Arc::new(Pins::default()));
        // Both pinned DMs open: their recipients are kept, nothing is added.
        let extra = feed_ready(&p, &mut h, &mut ready(&[(10, 1), (20, 2), (30, 3)]));
        assert!(extra.is_empty());
        let saved = h.kv_get(KV_SAVED).unwrap();
        assert_eq!(saved.str_at(&["10", "username"]), Some("user1"));
        assert_eq!(saved.str_at(&["20", "id"]), Some("2"));
        assert!(saved.get("30").is_none(), "not pinned");
        assert!(
            saved.get("10").unwrap().get("email").is_none(),
            "only what a row draws"
        );
        // A new run: DM 20 was closed, so READY lacks it.
        let p = PinDms::with_model(Arc::new(Pins::default()));
        let extra = feed_ready(&p, &mut h, &mut ready(&[(10, 1)]));
        assert_eq!(extra.len(), 1);
        let back = &extra[0];
        assert_eq!(back.str_at(&["t"]), Some("CHANNEL_CREATE"));
        assert_eq!(back.get("s").and_then(Val::as_i64), Some(1));
        assert_eq!(back.str_at(&["d", "id"]), Some("20"));
        assert_eq!(back.at(&["d", "type"]).and_then(Val::as_i64), Some(1));
        assert_eq!(
            back.at(&["d", "recipients"])
                .map(|r| r.as_list()[0].str_at(&["username"])),
            Some(Some("user2"))
        );
        // Its recipient is still kept for the next run.
        assert!(h.kv_get(KV_SAVED).unwrap().get("20").is_some());
    }

    #[test]
    fn an_unpinned_dm_is_not_brought_back_and_its_recipient_is_dropped() {
        let mut h = Rec::default();
        h.kv_set(KV_PINNED, j(r#"["10"]"#));
        let p = PinDms::with_model(Arc::new(Pins::default()));
        feed_ready(&p, &mut h, &mut ready(&[(10, 1)]));
        assert!(h.kv_get(KV_SAVED).unwrap().get("10").is_some());
        click(&p, &mut h, MENU_UNPIN, None, Some(10));
        assert!(h.kv_get(KV_SAVED).unwrap().get("10").is_none());
        let p = PinDms::with_model(Arc::new(Pins::default()));
        assert!(feed_ready(&p, &mut h, &mut ready(&[])).is_empty());
    }

    #[test]
    fn a_recipient_comes_from_the_channel_or_readys_users() {
        let full = j(r#"{"id":"5","type":1,"recipients":[{"id":"7","username":"bo"}]}"#);
        assert_eq!(
            recipient(&full, &[]).unwrap().str_at(&["username"]),
            Some("bo")
        );
        let group = j(r#"{"id":"5","type":3,"recipients":[{"id":"7"}]}"#);
        assert_eq!(recipient(&group, &[]), None, "a group DM is not one-to-one");
        let bare = j(r#"{"id":"5","type":1,"recipient_ids":["7"]}"#);
        assert_eq!(recipient(&bare, &[]), None, "no user to take it from");
        let users = [j(r#"{"id":"7","username":"bo"}"#)];
        assert_eq!(recipient(&bare, &users).unwrap().str_at(&["id"]), Some("7"));
    }

    #[test]
    fn pinned_dms_go_first_in_pin_order_and_the_rest_keep_theirs() {
        let ids = [1, 2, 3, 4, 5];
        assert_eq!(order(&ids, &[4, 2]), Some(vec![4, 2, 1, 3, 5]));
        // A pin the list does not hold is left out; nothing to move gives `None`.
        assert_eq!(order(&ids, &[9, 3]), Some(vec![3, 1, 2, 4, 5]));
        assert_eq!(order(&ids, &[9]), None);
        assert_eq!(order(&ids, &[]), None);
        assert_eq!(order(&ids, &[1, 2]), None, "already first");
        assert_eq!(order(&[], &[1]), None);
    }

    fn click(p: &PinDms, h: &mut Rec, entry: &str, guild: Option<u64>, channel: Option<u64>) {
        p.on_event(
            h,
            Event::Ui(UiEvent::UserMenuAction {
                entry,
                user_id: 7,
                guild_id: guild,
                channel_id: channel,
            }),
        );
    }

    #[test]
    fn the_menu_pins_and_unpins_the_dm_it_was_opened_in() {
        let pins = Arc::new(Pins::default());
        let p = PinDms::with_model(pins.clone());
        let mut h = Rec::default();
        assert!(p.wants(&EventKind::Ui {
            name: "user_menu_action"
        }));
        let v0 = pins.version();
        click(&p, &mut h, MENU_PIN, None, Some(30));
        click(&p, &mut h, MENU_PIN, None, Some(10));
        click(&p, &mut h, MENU_PIN, None, Some(30));
        assert_eq!(pins.pinned(), [30, 10]);
        assert!(pins.version() > v0);
        assert_eq!(
            h.kv_get(KV_PINNED),
            Some(j(r#"["30","10"]"#)),
            "kept for the next start"
        );
        click(&p, &mut h, MENU_UNPIN, None, Some(30));
        assert_eq!(pins.pinned(), [10]);
        assert!(pins.is_pinned(10) && !pins.is_pinned(30));
    }

    #[test]
    fn a_menu_outside_a_dm_or_of_another_plugin_changes_nothing() {
        let pins = Arc::new(Pins::default());
        let p = PinDms::with_model(pins.clone());
        let mut h = Rec::default();
        click(&p, &mut h, MENU_PIN, Some(5), Some(30));
        click(&p, &mut h, MENU_PIN, None, None);
        assert!(pins.pinned().is_empty());
        assert_eq!(h.notes.len(), 2, "told why");
        click(&p, &mut h, MENU_UNPIN, Some(5), Some(30));
        assert_eq!(
            h.notes[2].0,
            h.t("menu-unpin-dm", &[]),
            "titled by the entry clicked"
        );
        h.notes.truncate(2);
        click(&p, &mut h, "copy_user_url", None, Some(30));
        assert!(pins.pinned().is_empty());
        assert_eq!(h.notes.len(), 2);
    }

    #[test]
    fn a_user_menu_without_a_channel_pins_the_users_dm() {
        let pins = Arc::new(Pins::default());
        let p = PinDms::with_model(pins.clone());
        let mut h = Rec::default();
        let mut ready = j(r#"{"d":{"private_channels":[
            {"id":"30","type":1,"recipient_ids":["7"]},
            {"id":"31","type":3,"recipient_ids":["8"]}]}}"#);
        p.on_event(
            &mut h,
            Event::Dispatch {
                name: "READY",
                payload: &mut ready,
                extra: &mut Vec::new(),
            },
        );
        assert!(pins.shows(MENU_PIN, 7, None, None));
        assert!(!pins.shows(MENU_UNPIN, 7, None, None));
        click(&p, &mut h, MENU_PIN, None, None);
        assert_eq!(pins.pinned(), [30], "user 7's DM");
        assert!(!pins.shows(MENU_PIN, 7, None, None));
        assert!(pins.shows(MENU_UNPIN, 7, None, None));
        assert!(!pins.shows(MENU_PIN, 8, Some(5), None), "not on a server");
        // A user with no one-to-one DM seen: told why.
        let mut created = j(r#"{"d":{"id":"40","type":1,"recipients":[{"id":"9"}]}}"#);
        p.on_event(
            &mut h,
            Event::Dispatch {
                name: "CHANNEL_CREATE",
                payload: &mut created,
                extra: &mut Vec::new(),
            },
        );
        assert_eq!(pins.dm_of(9), Some(40));
        assert_eq!(pins.dm_of(8), None, "a group is not a one-to-one DM");
    }

    #[test]
    fn the_loader_learns_the_dms_from_the_store_and_applies_a_click() {
        let proxy = Arc::new(Pins::default());
        proxy.see_dm(7, 30);
        let loader = Pins::default();
        assert!(!loader.click_now(MENU_PIN, 7, None, None), "DM unknown");
        loader.refresh_dms(Some(proxy.dms_value()));
        assert_eq!(loader.dm_of(7), Some(30));
        assert!(!loader.click_now(MENU_PIN, 7, Some(5), None), "on a server");
        assert!(loader.click_now(MENU_PIN, 7, None, None));
        assert!(loader.shows(MENU_UNPIN, 7, None, None));
        assert!(!loader.click_now(MENU_PIN, 7, None, None), "already");
        assert!(loader.click_now(MENU_UNPIN, 7, None, None));
        assert!(loader.pinned().is_empty());
    }

    #[test]
    fn unpinning_the_only_pinned_dm_leaves_none() {
        let pins = Pins::default();
        pins.see_dm(7, 30);
        assert!(pins.click_now(MENU_PIN, 7, None, None));
        let v = pins.version();
        assert!(pins.click_now(MENU_UNPIN, 7, None, None));
        assert!(pins.pinned().is_empty());
        assert!(pins.version() > v);
        assert_eq!(order(&[10, 30], &pins.pinned()), None);
        assert!(!pins.click_now(MENU_UNPIN, 7, None, None), "twice");
    }

    #[test]
    fn a_refresh_takes_the_stores_pins_and_ignores_none() {
        let pins = Pins::default();
        pins.refresh(Some(j(r#"["5"]"#)));
        assert_eq!(pins.pinned(), [5]);
        let v = pins.version();
        pins.refresh(None);
        assert_eq!((pins.pinned(), pins.version()), (vec![5], v));
        pins.refresh(Some(j("[]")));
        assert!(pins.pinned().is_empty());
    }

    #[test]
    fn the_pins_are_read_from_the_store_else_from_vencords_setting() {
        let ready = |p: &PinDms, h: &mut Rec| {
            let mut payload = j(r#"{"op":0,"t":"READY","d":{}}"#);
            p.on_event(
                h,
                Event::Dispatch {
                    name: "READY",
                    payload: &mut payload,
                    extra: &mut Vec::new(),
                },
            );
        };
        let pins = Arc::new(Pins::default());
        let p = PinDms::with_model(pins.clone());
        let mut h = Rec::default().with(SETTING_PINNED, Val::Str("12, 34,12".into()));
        ready(&p, &mut h);
        assert_eq!(pins.pinned(), [12, 34]);

        let pins = Arc::new(Pins::default());
        let p = PinDms::with_model(pins.clone());
        let mut h = Rec::default().with(SETTING_PINNED, Val::Str("12".into()));
        h.kv_set(KV_PINNED, j(r#"["56"]"#));
        ready(&p, &mut h);
        assert_eq!(pins.pinned(), [56], "the store wins");
    }

    #[test]
    fn saved_pins_are_taken_once_before_any_event() {
        let pins = Pins::default();
        assert!(pins.load_saved(Some(j(r#"["56","78"]"#)), Some(Val::Str("12".into()))));
        assert_eq!(pins.pinned(), [56, 78], "the store wins");
        let version = pins.version();
        assert!(!pins.load_saved(Some(j(r#"["90"]"#)), None), "read once");
        assert_eq!(pins.version(), version);

        let pins = Arc::new(Pins::default());
        assert!(pins.load_saved(None, Some(Val::Str("12".into()))));
        // The plugin's own first read then keeps them, whatever its host says.
        let p = PinDms::with_model(pins.clone());
        let mut h = Rec::default();
        h.kv_set(KV_PINNED, j(r#"["34"]"#));
        click(&p, &mut h, "copy_user_url", None, Some(30));
        assert_eq!(pins.pinned(), [12]);
    }
}
