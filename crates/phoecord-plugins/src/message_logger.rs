//! MessageLogger: deleted messages stay on screen in red and edited messages keep their earlier
//! versions under them, as Sunbird's `message-logger` does.
//!
//! Ported from Sunbird's `message-logger` (github.com/sunbird-tools/plugins, `message-logger/`,
//! by amaanq; EUPL-1.2, taken with the owner's leave; PhoeCord's LICENSE stays GPL-3.0) on top of
//! PhoeCord's earlier MessageLogger (adapted from the v0 implementation and Vencord's, Copyright
//! (c) Vendicated and contributors, GPL-3.0-or-later).
//!
//! # What it does (Sunbird's behaviour)
//!
//! * A deleted message stays where it was: in red, with "Deleted · 12:34" under it. Its deletion
//!   never reaches the client (Sunbird drops `MESSAGE_DELETE`). A message you deleted yourself,
//!   which Phoenix takes off the screen before Discord confirms, comes back when the deletion
//!   arrives.
//! * An edited message keeps each earlier text under it, "old text · edited 12:34", oldest first,
//!   at most [`CHANGES_LIMIT`]; red too when the message was then deleted.
//! * An attachment an edit took off stays on the message, with "Removed a.png · 12:34" in its
//!   history (`keepAttachments`).
//! * A deleted message is put back into the history the client loads later (a closed channel, a
//!   restart with `keepAcrossRestarts`), at its place.
//! * The message menu has "Remove Deleted Message" (on a deleted message: takes it off the screen
//!   and out of the log) and "Clear Message Logs" (on any message it kept something of: after a
//!   confirmation, forgets everything, the saved history too).
//! * `keepAcrossRestarts` saves what it kept, per account, in the plugin's `kv.json` and loads it
//!   when that account signs in; `daysToKeep` days (0: until newer history pushes it out).
//! * The ignore settings apply to what is already kept as well: a message they now skip is shown
//!   plainly, and shown again when the setting is undone.
//!
//! Where it is drawn: in a launch where the loader's message row hook runs in the same process
//! ([`Marks::show_in_rows`]) the row draws the red text and the lines from [`Mark`], and the
//! message's text is left alone. Elsewhere (the proxy transport) the lines are written into the
//! message's text as Discord markup (`-# Deleted · <t:…:t>`), since nothing else reaches the
//! screen; red cannot be written into text.
//!
//! Not as in Sunbird: Sunbird reads a message deleted before it saw it from Phoenix's own message
//! store (SQLite) and names mentions in the history from it; PhoeCord has no access to that store,
//! so such a deletion goes through (the log says why). Sunbird has no `messages.jsonl`: PhoeCord
//! keeps `write_log` and `phoecord log`.
//!
//! Settings (`[plugins.message_logger]`), Sunbird's keys, each also read under its earlier
//! PhoeCord or Vencord name when the new one is not set: `keepDeleted` (`logDeletes`, true),
//! `keepEdits` (`show_edits`, true), `keepAttachments` (`logDeletedAttachments`, true),
//! `ignoreBots` (`ignore_bots`, true), `ignoreSelf` (`ignore_self`, false: your own deletions and
//! edits are kept), `ignoreUsers`, `ignoreChannels`, `ignoreGuilds` (ids separated by commas or
//! spaces), `keepAcrossRestarts` (false), `daysToKeep` (30); PhoeCord's own `cache_size` (5000
//! messages remembered before an edit or deletion) and `write_log` (true). Ephemeral messages are
//! never kept.

use phoecord_core::route::message_route_channel;
use phoecord_core::{
    ButtonTone, Event, EventKind, Host, LOCAL_DELETE_EVENT, Manifest, MenuEntry, Modal,
    ModalButton, ModalItem, Plugin, TIMER_EVENT, UiEvent, Val, Verdict,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// File name inside the plugin's data folder.
pub const LOG_FILE: &str = "messages.jsonl";
/// Sunbird's red (`#F23F43`), as ARGB.
pub const RED: u32 = 0xFFF2_3F43;
/// Earlier versions kept per message (Sunbird's `CHANGES_LIMIT`).
pub const CHANGES_LIMIT: usize = 50;
/// Messages with a deletion or history kept (Sunbird's `LIMIT`).
const LOGGED_LIMIT: usize = 8192;
const DEFAULT_CACHE: usize = 5000;
const MIN_CACHE: usize = 100;
/// Saved rows per account and their size (Sunbird's `SAVED_LIMIT`, `SAVED_CHARS`).
const SAVED_LIMIT: usize = 512;
const SAVED_CHARS: usize = 1_000_000;
const DAY_MS: u64 = 86_400_000;
/// The kv key of an account's saved history, and of the list of accounts that have one.
const SAVED: &str = "history:";
const SAVED_ACCOUNTS: &str = "history_accounts";
/// Saving waits this long so a burst of deletions writes `kv.json` once.
const SAVE_DELAY_MS: u64 = 2000;
const SAVE_TAG: &str = "save";
/// The flag of a message only you see.
const EPHEMERAL: i64 = 1 << 6;
/// `SUPPRESS_NOTIFICATIONS` ("@silent"): no sound, toast or ping for a message put back.
const SUPPRESS_NOTIFICATIONS: i64 = 1 << 12;
/// Sunbird's "Remove Deleted Message" and "Clear Message Logs".
pub const MENU_REMOVE_DELETED: &str = "remove_deleted_message";
pub const MENU_CLEAR_LOGS: &str = "clear_message_logs";
/// The confirmation of "Clear Message Logs".
const CONFIRM: &str = "clear_logs";
const CONFIRM_CLEAR: &str = "clear";
const CONFIRM_CANCEL: &str = "cancel";

/// What a message's own JSON carries that a kept copy never needs (Sunbird's `UNUSED_FIELDS`):
/// `member` would put stale roles back, the rest is never drawn from a kept copy.
const UNUSED_FIELDS: [&str; 10] = [
    "member",
    "reactions",
    "interaction",
    "interaction_metadata",
    "components",
    "resolved",
    "thread",
    "application",
    "activity",
    "call",
];
const UNUSED_AUTHOR_FIELDS: [&str; 5] = [
    "avatar_decoration_data",
    "collectibles",
    "clan",
    "primary_guild",
    "display_name_styles",
];

/// One earlier state of a message (Sunbird's `Change`): its text before an edit, or the names of
/// the attachments an edit took off (`removed`), and when, in Unix milliseconds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Change {
    pub text: String,
    pub removed: bool,
    pub at: u64,
}

/// One state of a message's text, for the 2.3.4 row: the text and when it changed (ISO 8601).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Version {
    pub content: String,
    pub at: Option<String>,
}

/// An attachment an edit took off a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attachment {
    pub id: u64,
    pub filename: String,
    pub url: String,
    pub content_type: Option<String>,
}

/// What the row of a message shows: deleted (red, "Deleted · time") and its history.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mark {
    pub deleted: bool,
    /// When the deletion arrived, Unix milliseconds.
    pub deleted_at: Option<u64>,
    pub channel_id: u64,
    /// When the message was posted (ISO 8601).
    pub posted_at: Option<String>,
    /// The history lines, oldest first; empty with `keepEdits` off.
    pub changes: Vec<Change>,
    /// The text versions of `changes` (no attachment lines), for the older row.
    pub history: Vec<Version>,
    /// What it says now, or said when it was deleted.
    pub current: Version,
    /// Attachments edits took off (they stay on the message).
    pub removed_attachments: Vec<Attachment>,
}

impl Mark {
    /// Whether the message had states before the oldest one logged.
    pub fn has_unlogged_versions(&self) -> bool {
        let oldest = self.history.first().unwrap_or(&self.current);
        self.posted_at.is_some() && oldest.at != self.posted_at
    }
}

/// A message kept with a deletion or a history (Sunbird's `Entry`).
#[derive(Clone, Debug)]
struct Logged {
    /// The message as it is now (or was when deleted), fields a copy never needs left out.
    msg: Val,
    changes: Vec<Change>,
    removed: Vec<Attachment>,
    deleted_at: Option<u64>,
}

impl Logged {
    fn new(msg: Val) -> Logged {
        Logged {
            msg,
            changes: Vec::new(),
            removed: Vec::new(),
            deleted_at: None,
        }
    }

    fn channel(&self) -> u64 {
        self.msg.id_at(&["channel_id"]).unwrap_or(0)
    }

    fn has_history(&self) -> bool {
        self.deleted_at.is_some() || !self.changes.is_empty()
    }

    fn last_at(&self) -> u64 {
        self.changes
            .iter()
            .map(|c| c.at)
            .chain(self.deleted_at)
            .max()
            .unwrap_or(0)
    }
}

struct CacheEntry {
    msg: Val,
    tick: u64,
}

/// A least-recently-used map of messages by id.
#[derive(Default)]
struct Lru {
    cap: usize,
    tick: u64,
    items: HashMap<u64, CacheEntry>,
    order: BTreeMap<u64, u64>,
}

impl Lru {
    fn set_cap(&mut self, cap: usize) {
        self.cap = cap;
        self.evict();
    }

    fn evict(&mut self) {
        while self.items.len() > self.cap.max(1) {
            let Some((_, id)) = self.order.pop_first() else {
                break;
            };
            self.items.remove(&id);
        }
    }

    fn put(&mut self, id: u64, msg: Val) {
        self.tick += 1;
        if let Some(e) = self.items.get_mut(&id) {
            self.order.remove(&e.tick);
            e.tick = self.tick;
            e.msg = msg;
            self.order.insert(self.tick, id);
            return;
        }
        self.order.insert(self.tick, id);
        self.items.insert(
            id,
            CacheEntry {
                msg,
                tick: self.tick,
            },
        );
        self.evict();
    }

    fn get(&self, id: u64) -> Option<&Val> {
        self.items.get(&id).map(|e| &e.msg)
    }

    fn pop(&mut self, id: u64) -> Option<Val> {
        let e = self.items.remove(&id)?;
        self.order.remove(&e.tick);
        Some(e.msg)
    }
}

/// Direct messages and group chats (no `guild_id`) and servers' messages each get their own
/// least-recently-used map, so a busy server cannot push a DM's messages out of the cache before
/// they are deleted.
#[derive(Default)]
struct Cache {
    cap: usize,
    dm: Lru,
    guild: Lru,
}

impl Cache {
    fn set_cap(&mut self, cap: usize) {
        self.cap = cap;
        self.dm.set_cap(cap);
        self.guild.set_cap(cap);
    }

    fn put(&mut self, id: u64, msg: Val) {
        // An update that leaves `guild_id` out of a server message must not move it to the DMs.
        if msg.get("guild_id").is_some() {
            self.dm.pop(id);
            self.guild.put(id, msg);
        } else if self.guild.items.contains_key(&id) {
            self.guild.put(id, msg);
        } else {
            self.dm.put(id, msg);
        }
    }

    fn get(&self, id: u64) -> Option<&Val> {
        self.guild.get(id).or_else(|| self.dm.get(id))
    }

    fn pop(&mut self, id: u64) -> Option<Val> {
        self.guild.pop(id).or_else(|| self.dm.pop(id))
    }
}

#[derive(Default)]
struct MarkMap {
    items: HashMap<u64, Mark>,
    /// The ids in `items`, the one set longest ago first.
    order: VecDeque<u64>,
}

/// The deleted and edited messages by id, for a UI that marks their rows, as the settings show
/// them (a message the ignore settings skip has no mark).
#[derive(Default)]
pub struct Marks {
    map: Mutex<MarkMap>,
    /// How many UIs show the marks (the row hook in this process, or each loader subscribed to
    /// them over the proxy's pipe), so the messages' text need not.
    in_rows: AtomicUsize,
    /// The newest messages seen in each channel and not deleted since, for a client patch that
    /// must pick another message than a deleted one (`+:emoji:`, task 2.4.11).
    live: Mutex<HashMap<u64, BTreeSet<u64>>>,
}

/// Live messages kept per channel, and channels kept.
const LIVE_PER_CHANNEL: usize = 64;
const LIVE_CHANNELS: usize = 256;

impl Marks {
    fn lock(&self) -> std::sync::MutexGuard<'_, MarkMap> {
        self.map.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Says that a UI in this process now shows these marks. From then on the plugin keeping
    /// them no longer writes them into the messages' text.
    pub fn show_in_rows(&self) {
        self.in_rows.fetch_add(1, Ordering::AcqRel);
    }

    /// A UI that showed the marks is gone (a loader's push connection ended): when none is
    /// left, the text carries them again.
    pub fn rows_gone(&self) {
        let mut now = self.in_rows.load(Ordering::Acquire);
        while now > 0 {
            match self.in_rows.compare_exchange_weak(
                now,
                now - 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => break,
                Err(seen) => now = seen,
            }
        }
    }

    fn in_rows(&self) -> bool {
        self.rows() > 0
    }

    /// How many UIs show the marks now (for the proxy's log).
    pub fn rows(&self) -> usize {
        self.in_rows.load(Ordering::Acquire)
    }

    /// Every mark with its id, the one set longest ago first: what the proxy pushes to the loader.
    pub fn all(&self) -> Vec<(u64, Mark)> {
        let map = self.lock();
        map.order
            .iter()
            .filter_map(|id| map.items.get(id).map(|m| (*id, m.clone())))
            .collect()
    }

    /// Puts a mark the proxy pushed (the loader's copy on the proxy transport).
    pub fn put(&self, id: u64, mark: Mark) {
        self.set(id, mark, LOGGED_LIMIT);
    }

    /// Takes away a mark the proxy no longer has.
    pub fn forget(&self, id: u64) {
        self.remove(id);
    }

    pub fn get(&self, id: u64) -> Option<Mark> {
        self.lock().items.get(&id).cloned()
    }

    /// Whether `id` is a message kept after its deletion: the client's own logic must not pick
    /// it (edit-last, task 2.4.11), and "Remove Deleted Message" is drawn on it.
    pub fn is_deleted(&self, id: u64) -> bool {
        self.lock().items.get(&id).is_some_and(|mark| mark.deleted)
    }

    /// The marked messages of a channel, in no particular order.
    pub fn in_channel(&self, channel: u64) -> Vec<u64> {
        self.lock()
            .items
            .iter()
            .filter(|(_, mark)| mark.channel_id == channel)
            .map(|(&id, _)| id)
            .collect()
    }

    fn live(&self) -> std::sync::MutexGuard<'_, HashMap<u64, BTreeSet<u64>>> {
        self.live.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A message of `channel` the client holds.
    fn seen_live(&self, channel: u64, id: u64) {
        let mut live = self.live();
        let ids = live.entry(channel).or_default();
        ids.insert(id);
        while ids.len() > LIVE_PER_CHANNEL {
            ids.pop_first();
        }
        if live.len() > LIVE_CHANNELS {
            // The channel whose newest message is the oldest goes.
            let quiet = live
                .iter()
                .min_by_key(|(_, ids)| ids.last().copied().unwrap_or(0))
                .map(|(&c, _)| c);
            if let Some(c) = quiet {
                live.remove(&c);
            }
        }
    }

    /// A message was deleted (kept on screen or not): it is no longer a live one.
    fn forget_live(&self, id: u64) {
        for ids in self.live().values_mut() {
            ids.remove(&id);
        }
    }

    /// The newest message of `channel` older than `before` that the plugin saw and that is not
    /// deleted: what the client's `+:emoji:` reacts to instead of a deleted message (2.4.11).
    pub fn newest_live_before(&self, channel: u64, before: u64) -> Option<u64> {
        let candidates: Vec<u64> = self
            .live()
            .get(&channel)?
            .range(..before)
            .rev()
            .copied()
            .collect();
        candidates.into_iter().find(|&id| !self.is_deleted(id))
    }

    /// Every marked message, the one set longest ago first: what the loader's copy of the menu
    /// gate holds.
    pub fn ids(&self) -> Vec<u64> {
        self.lock().order.iter().copied().collect()
    }

    /// Every message marked deleted.
    pub fn deleted_ids(&self) -> Vec<u64> {
        let map = self.lock();
        map.order
            .iter()
            .copied()
            .filter(|id| map.items.get(id).is_some_and(|m| m.deleted))
            .collect()
    }

    fn remove(&self, id: u64) -> Option<Mark> {
        let mark = {
            let mut map = self.lock();
            let mark = map.items.remove(&id)?;
            map.order.retain(|&known| known != id);
            mark
        };
        crate::menu_gate::changed();
        Some(mark)
    }

    /// Replace the mark of `id`, keeping at most `cap` marks.
    fn set(&self, id: u64, mark: Mark, cap: usize) {
        let mut map = self.lock();
        if map.items.get(&id) == Some(&mark) {
            return;
        }
        if map.items.insert(id, mark).is_some() {
            map.order.retain(|&known| known != id);
        }
        map.order.push_back(id);
        while map.items.len() > cap {
            let Some(oldest) = map.order.pop_front() else {
                break;
            };
            map.items.remove(&oldest);
        }
        drop(map);
        crate::menu_gate::changed();
    }

    /// Every mark goes.
    pub fn clear(&self) {
        let mut map = self.lock();
        map.items.clear();
        map.order.clear();
        drop(map);
        crate::menu_gate::changed();
    }
}

/// The marks of the built-in plugin, which a UI hook in the same process reads.
pub fn shared_marks() -> Arc<Marks> {
    static SHARED: OnceLock<Arc<Marks>> = OnceLock::new();
    SHARED.get_or_init(Arc::default).clone()
}

#[derive(Clone, Debug, PartialEq)]
struct Settings {
    cache_size: usize,
    keep_deleted: bool,
    keep_edits: bool,
    keep_attachments: bool,
    ignore_bots: bool,
    ignore_self: bool,
    ignore_users: Vec<u64>,
    ignore_channels: Vec<u64>,
    ignore_guilds: Vec<u64>,
    keep_across_restarts: bool,
    days_to_keep: u64,
    write_log: bool,
}

impl Settings {
    fn read(host: &dyn Host) -> Settings {
        // Sunbird's key, else the earlier PhoeCord or Vencord one, else the default.
        let flag = |keys: &[&str], d: bool| {
            keys.iter()
                .find_map(|k| host.setting(k).and_then(|v| v.as_bool()))
                .unwrap_or(d)
        };
        let ids = |k: &str| -> Vec<u64> {
            host.setting(k)
                .and_then(|v| v.as_str().map(str::to_string))
                .map(|text| {
                    text.split(|c: char| !c.is_ascii_digit())
                        .filter_map(|part| part.parse().ok())
                        .collect()
                })
                .unwrap_or_default()
        };
        let number = |k: &str| {
            host.setting(k).and_then(|v| {
                v.as_i64().or_else(|| match &v {
                    Val::Float(f) if f.is_finite() => Some(f.floor() as i64),
                    _ => None,
                })
            })
        };
        Settings {
            cache_size: number("cache_size")
                .map_or(DEFAULT_CACHE, |n| (n.max(0) as usize).max(MIN_CACHE)),
            keep_deleted: flag(&["keepDeleted", "logDeletes"], true),
            keep_edits: flag(&["keepEdits", "show_edits"], true),
            keep_attachments: flag(&["keepAttachments", "logDeletedAttachments"], true),
            ignore_bots: flag(&["ignoreBots", "ignore_bots"], true),
            ignore_self: flag(&["ignoreSelf", "ignore_self"], false),
            ignore_users: ids("ignoreUsers"),
            ignore_channels: ids("ignoreChannels"),
            ignore_guilds: ids("ignoreGuilds"),
            keep_across_restarts: flag(&["keepAcrossRestarts"], false),
            days_to_keep: number("daysToKeep").map_or(30, |n| n.max(0) as u64),
            write_log: flag(&["write_log"], true),
        }
    }

    /// The oldest change time saved history keeps (0: everything).
    fn cutoff(&self, now: u64) -> u64 {
        if self.days_to_keep > 0 {
            now.saturating_sub(self.days_to_keep.saturating_mul(DAY_MS))
        } else {
            0
        }
    }
}

/// Why a message is not kept or not shown (the setting's name), or `None`. Sunbird's
/// `excluded_entry`: under `ignoreSelf` a message whose author or account is not known is
/// skipped, since it may be yours.
fn skip_reason(
    s: &Settings,
    account: Option<u64>,
    msg: &Val,
    guild: Option<u64>,
) -> Option<&'static str> {
    let author = msg.id_at(&["author", "id"]);
    let listed = |ids: &[u64], id: Option<u64>| id.is_some_and(|i| ids.contains(&i));
    if s.ignore_self && !matches!((author, account), (Some(a), Some(me)) if a != me) {
        Some("ignoreSelf")
    } else if s.ignore_bots && msg.at(&["author", "bot"]).and_then(Val::as_bool) == Some(true) {
        Some("ignoreBots")
    } else if listed(&s.ignore_users, author) {
        Some("ignoreUsers")
    } else if listed(&s.ignore_channels, msg.id_at(&["channel_id"])) {
        Some("ignoreChannels")
    } else if listed(&s.ignore_guilds, guild) {
        Some("ignoreGuilds")
    } else {
        None
    }
}

/// A message's text: JSON strings and ETF binaries both.
fn content_of(msg: &Val) -> Option<String> {
    match msg.get("content")? {
        Val::Bin(b) | Val::Charlist(b) => Some(String::from_utf8_lossy(b).into_owned()),
        v => v.as_str().map(str::to_string),
    }
}

/// `text` in the same shape as `like` (a binary stays a binary).
fn like(like: &Val, text: &str) -> Val {
    match like {
        Val::Bin(_) => Val::Bin(text.as_bytes().to_vec()),
        v => v.str_like(text),
    }
}

/// `2026-11-23T12:00:00Z` from unix seconds (civil-from-days, no time crate needed).
pub fn rfc3339(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn attachments_of(msg: &Val) -> Vec<Attachment> {
    msg.get("attachments")
        .map(Val::as_list)
        .unwrap_or_default()
        .iter()
        .filter_map(|a| {
            Some(Attachment {
                id: a.id_at(&["id"])?,
                filename: a.str_at(&["filename"]).unwrap_or_default().to_string(),
                url: a.str_at(&["url"]).unwrap_or_default().to_string(),
                content_type: a.str_at(&["content_type"]).map(str::to_string),
            })
        })
        .collect()
}

/// The attachments of `old` that `new` no longer has; none when `new` does not list any (a
/// partial update).
fn taken_away(old: &Val, new: &Val) -> Vec<Attachment> {
    let Some(kept) = new.get("attachments") else {
        return Vec::new();
    };
    let kept: Vec<u64> = kept
        .as_list()
        .iter()
        .filter_map(|a| a.id_at(&["id"]))
        .collect();
    attachments_of(old)
        .into_iter()
        .filter(|a| !kept.contains(&a.id))
        .collect()
}

/// A copy of `msg` without what a kept copy never draws (Sunbird's `slim_json`), here and in the
/// message it replies to.
fn slim(msg: &Val) -> Val {
    fn strip(v: &mut Val, author: bool) {
        let keys: &[&str] = if author {
            &UNUSED_AUTHOR_FIELDS
        } else {
            &UNUSED_FIELDS
        };
        for key in keys {
            v.remove(key);
        }
    }
    let mut copy = msg.clone();
    strip(&mut copy, false);
    if let Some(author) = copy.get_mut("author") {
        strip(author, true);
    }
    if let Some(parent) = copy.get_mut("referenced_message") {
        strip(parent, false);
        if let Some(author) = parent.get_mut("author") {
            strip(author, true);
        }
    }
    copy
}

/// `text` with Discord's markdown and token characters escaped (Sunbird's `escape`), for file
/// names shown as they are.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if "\\*_~|`<>[]#-:@".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// `text` then `note` (Sunbird's `after`): on a line of its own after a heading, subtext or code
/// block, which would otherwise draw it in their style.
fn after(text: &str, note: &str) -> String {
    let last = text.lines().last().unwrap_or_default().trim();
    if last.starts_with('#') || last.starts_with("-# ") || last.ends_with("```") {
        format!("{text}\n{note}")
    } else {
        format!("{text} · {note}")
    }
}

/// A Discord timestamp of `ms` in the reader's own time zone, as Sunbird writes it.
fn stamp(ms: u64) -> String {
    format!("<t:{}:t>", ms / 1000)
}

/// The history as Discord markup, one line per change (Sunbird's `history_markup`), each a
/// subtext line when it is one line of plain text.
fn history_markup(host: &dyn Host, changes: &[Change]) -> String {
    changes
        .iter()
        .map(|change| {
            let at = stamp(change.at);
            if change.removed {
                format!(
                    "-# {}",
                    host.t(
                        "note-removed",
                        &[("files", &escape(&change.text)), ("time", &at)]
                    )
                )
            } else if change.text.trim().is_empty() {
                let empty = host.t("note-empty", &[]);
                format!(
                    "-# {}",
                    after(&empty, &host.t("note-edited", &[("time", &at)]))
                )
            } else {
                let note = host.t("note-edited", &[("time", &at)]);
                let line = after(&change.text, &note);
                if change.text.contains('\n') || change.text.contains("```") {
                    line
                } else {
                    format!("-# {line}")
                }
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Replace the event name and data of a gateway frame, keeping everything else (`s`, `op`).
fn rewrite(payload: &mut Val, name: &str, data: Val) {
    let t = payload
        .get("t")
        .map(|v| v.str_like(name))
        .unwrap_or_else(|| Val::Str(name.into()));
    payload.set("t", t);
    payload.set("d", data);
}

fn frame_like(template: &Val, name: &str, data: Val) -> Val {
    let mut p = template.clone();
    rewrite(&mut p, name, data);
    p
}

fn local_frame(name: &str, data: Val) -> Val {
    Val::Map(vec![
        (Val::Str("op".into()), Val::Int(0)),
        (Val::Str("t".into()), Val::Str(name.into())),
        (Val::Str("d".into()), data),
    ])
}

/// Gateway events the plugin reacts to.
fn wants_dispatch(name: &str) -> bool {
    matches!(
        name,
        "MESSAGE_CREATE"
            | "MESSAGE_UPDATE"
            | "MESSAGE_DELETE"
            | "MESSAGE_DELETE_BULK"
            | "READY"
            | LOCAL_DELETE_EVENT
            | TIMER_EVENT
    )
}

/// `GET /channels/{id}/messages`: history the client loaded, which we learn from.
fn wants_history(method: &str, route: &str) -> bool {
    method == "GET"
        && route.trim_end_matches('/').ends_with("/messages")
        && message_route_channel(route).is_some()
}

#[derive(Default)]
struct State {
    cache: Cache,
    /// Messages kept with a deletion or a history.
    logged: HashMap<u64, Logged>,
    /// Messages the client removed itself when you deleted them (the request left; Discord has
    /// not confirmed yet): the confirmation must bring them back, not update them.
    dropped: VecDeque<u64>,
    /// The newest message id seen per channel.
    newest: BTreeMap<u64, u64>,
    /// Accounts whose saved history was read in this run.
    loaded: HashSet<u64>,
    /// Saved history was erased in this run because `keepAcrossRestarts` is off.
    erased: bool,
    /// The settings the marks were last made with, and the account.
    shown_with: Option<(Settings, Option<u64>)>,
    save_pending: bool,
}

impl State {
    /// Drops the oldest eighth of the logged messages (Sunbird's `evict`).
    fn evict(&mut self) {
        if self.logged.len() < LOGGED_LIMIT {
            return;
        }
        let mut ids: Vec<(u64, u64)> = self
            .logged
            .iter()
            .map(|(id, e)| (e.last_at(), *id))
            .collect();
        ids.sort_unstable();
        for (_, id) in ids.into_iter().take(LOGGED_LIMIT / 8) {
            self.logged.remove(&id);
        }
    }

    /// The message as last seen, logged or only cached.
    fn known(&self, id: u64) -> Option<&Val> {
        self.logged.get(&id).map(|e| &e.msg).or(self.cache.get(id))
    }
}

pub struct MessageLogger {
    manifest: Manifest,
    state: Mutex<State>,
    marks: Arc<Marks>,
}

impl MessageLogger {
    pub fn new() -> MessageLogger {
        MessageLogger::with_marks(Arc::default())
    }

    /// The plugin, recording what it shows in `marks`.
    pub fn with_marks(marks: Arc<Marks>) -> MessageLogger {
        MessageLogger {
            manifest: {
                let mut m = Manifest::new(
                    "message_logger",
                    "MessageLogger",
                    env!("CARGO_PKG_VERSION"),
                    "Keeps deleted messages and edit history",
                );
                m.authors = vec!["Sunbird".into(), "Cheterin Group".into()];
                m.vencord = Some("MessageLogger".into());
                m.menu = vec![
                    MenuEntry::new(MENU_REMOVE_DELETED, "menu-remove-deleted").with_icon("Trash"),
                    MenuEntry::new(MENU_CLEAR_LOGS, "menu-clear-logs").with_icon("Trash"),
                ];
                m
            },
            state: Mutex::default(),
            marks,
        }
    }
}

impl Default for MessageLogger {
    fn default() -> Self {
        Self::new()
    }
}

impl MessageLogger {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn guild_of(host: &dyn Host, msg: &Val) -> Option<u64> {
        msg.id_at(&["guild_id"]).or_else(|| {
            msg.id_at(&["channel_id"])
                .and_then(|c| host.channel_guild(c))
        })
    }

    /// Why `msg` is skipped, with the account of `host`.
    fn skip(host: &dyn Host, s: &Settings, msg: &Val) -> Option<&'static str> {
        skip_reason(s, host.self_id(), msg, Self::guild_of(host, msg))
    }

    /// The mark of a logged message as the settings show it; `None` when they skip it.
    fn mark_of(host: &dyn Host, s: &Settings, e: &Logged) -> Option<Mark> {
        if Self::skip(host, s, &e.msg).is_some() {
            return None;
        }
        let changes = if s.keep_edits {
            e.changes.clone()
        } else {
            Vec::new()
        };
        if e.deleted_at.is_none() && changes.is_empty() {
            return None;
        }
        let history = changes
            .iter()
            .filter(|c| !c.removed)
            .map(|c| Version {
                content: c.text.clone(),
                at: Some(rfc3339(c.at / 1000)),
            })
            .collect();
        let at = e
            .msg
            .str_at(&["edited_timestamp"])
            .or_else(|| e.msg.str_at(&["timestamp"]));
        Some(Mark {
            deleted: e.deleted_at.is_some(),
            deleted_at: e.deleted_at,
            channel_id: e.channel(),
            posted_at: e.msg.str_at(&["timestamp"]).map(str::to_string),
            changes,
            history,
            current: Version {
                content: content_of(&e.msg).unwrap_or_default(),
                at: at.map(str::to_string),
            },
            removed_attachments: e.removed.clone(),
        })
    }

    /// Puts the mark of `id` as the settings show it.
    fn sync_mark(&self, host: &dyn Host, s: &Settings, st: &State, id: u64) {
        match st.logged.get(&id).and_then(|e| Self::mark_of(host, s, e)) {
            Some(mark) => self.marks.set(id, mark, LOGGED_LIMIT),
            None => {
                self.marks.remove(id);
            }
        }
    }

    /// Every mark made again, when the settings or the account changed: an ignore setting
    /// turned on hides what is kept, turned off shows it again (Sunbird re-checks each render).
    fn refresh(&self, host: &mut dyn Host, s: &Settings, st: &mut State) {
        let account = host.self_id();
        let now = (s.clone(), account);
        if st.shown_with.as_ref() == Some(&now) {
            return;
        }
        let before = st.shown_with.replace(now);
        if let Some((old, _)) = &before
            && old.keep_across_restarts != s.keep_across_restarts
        {
            if s.keep_across_restarts {
                self.save_soon(host, st);
            } else {
                Self::erase(host, st);
            }
        }
        self.marks.clear();
        let ids: Vec<u64> = st.logged.keys().copied().collect();
        for id in ids {
            self.sync_mark(host, s, st, id);
        }
    }

    /// Reads the saved history of the account signed in, once per account (Sunbird's `bind`).
    fn load(&self, host: &mut dyn Host, s: &Settings, st: &mut State) {
        if !s.keep_across_restarts {
            if !st.erased {
                st.erased = true;
                Self::erase(host, st);
            }
            // An account first seen later in the run (READY, a switch) loses its saved copy too.
            if let Some(account) = host.self_id()
                && st.loaded.insert(account)
                && host.kv_get(&format!("{SAVED}{account}")).is_some()
            {
                host.kv_set(&format!("{SAVED}{account}"), Val::Null);
            }
            return;
        }
        let Some(account) = host.self_id() else {
            return;
        };
        if !st.loaded.insert(account) {
            return;
        }
        let Some(rows) = host.kv_get(&format!("{SAVED}{account}")) else {
            return;
        };
        let oldest = s.cutoff(now_ms());
        let mut added = Vec::new();
        for row in rows.as_list() {
            let (Some(id), Some(msg)) = (row.id_at(&["id"]), row.get("msg")) else {
                continue;
            };
            if st.logged.contains_key(&id) || msg.id_at(&["id"]) != Some(id) {
                continue;
            }
            let changes: Vec<Change> = row
                .get("changes")
                .map(Val::as_list)
                .unwrap_or_default()
                .iter()
                .filter_map(|c| {
                    Some(Change {
                        text: c.str_at(&["text"]).unwrap_or_default().to_string(),
                        removed: c.get("removed").and_then(Val::as_bool).unwrap_or(false),
                        at: c.get("at").and_then(Val::as_i64).filter(|at| *at > 0)? as u64,
                    })
                })
                .collect();
            let removed = row
                .get("removed")
                .map(|r| {
                    attachments_of(&Val::Map(vec![(Val::Str("attachments".into()), r.clone())]))
                })
                .unwrap_or_default();
            let e = Logged {
                msg: msg.clone(),
                changes,
                removed,
                deleted_at: row
                    .get("deleted_at")
                    .and_then(Val::as_i64)
                    .map(|t| t as u64),
            };
            if !e.has_history() || e.last_at() < oldest {
                continue;
            }
            st.cache.pop(id);
            st.logged.insert(id, e);
            added.push(id);
        }
        st.evict();
        for id in &added {
            self.sync_mark(host, s, st, *id);
        }
        if !added.is_empty() {
            host.log(&format!(
                "message_logger: {} kept messages of account {account} read back",
                added.len()
            ));
        }
    }

    /// Every account's saved history goes (Sunbird's `erase`): the accounts listed as having
    /// one, and the one signed in.
    fn erase(host: &mut dyn Host, st: &mut State) {
        let mut accounts: Vec<u64> = host
            .kv_get(SAVED_ACCOUNTS)
            .map(|v| v.as_list().iter().filter_map(Val::snowflake).collect())
            .unwrap_or_default();
        accounts.extend(host.self_id());
        for a in accounts {
            if host.kv_get(&format!("{SAVED}{a}")).is_some() {
                host.kv_set(&format!("{SAVED}{a}"), Val::Null);
            }
        }
        if host
            .kv_get(SAVED_ACCOUNTS)
            .is_some_and(|v| !v.as_list().is_empty())
        {
            host.kv_set(SAVED_ACCOUNTS, Val::List(Vec::new()));
        }
        st.loaded.clear();
    }

    /// Saves in a moment, so a burst writes once.
    fn save_soon(&self, host: &mut dyn Host, st: &mut State) {
        if st.save_pending {
            return;
        }
        st.save_pending = true;
        if host.schedule(SAVE_DELAY_MS, SAVE_TAG).is_err() {
            let s = Settings::read(host);
            self.save_now(host, &s, st);
        }
    }

    /// What is kept, under the account signed in (Sunbird's `save`): every account's messages,
    /// since memory holds them all; the newest [`SAVED_LIMIT`] within `daysToKeep`.
    fn save_now(&self, host: &mut dyn Host, s: &Settings, st: &mut State) {
        st.save_pending = false;
        if !s.keep_across_restarts {
            return;
        }
        let Some(account) = host.self_id() else {
            return;
        };
        let oldest = s.cutoff(now_ms());
        let mut rows: Vec<(u64, Val)> = st
            .logged
            .iter()
            .filter(|(_, e)| {
                e.has_history() && e.last_at() >= oldest && Self::skip(host, s, &e.msg).is_none()
            })
            .map(|(id, e)| {
                let changes = e
                    .changes
                    .iter()
                    .map(|c| {
                        Val::Map(vec![
                            (Val::Str("text".into()), Val::Str(c.text.clone())),
                            (Val::Str("removed".into()), Val::Bool(c.removed)),
                            (Val::Str("at".into()), Val::Int(c.at as i64)),
                        ])
                    })
                    .collect();
                let removed = e
                    .removed
                    .iter()
                    .map(|a| {
                        Val::Map(vec![
                            (Val::Str("id".into()), Val::Str(a.id.to_string())),
                            (Val::Str("filename".into()), Val::Str(a.filename.clone())),
                            (Val::Str("url".into()), Val::Str(a.url.clone())),
                        ])
                    })
                    .collect();
                let mut row = vec![
                    (Val::Str("id".into()), Val::Str(id.to_string())),
                    (Val::Str("msg".into()), e.msg.clone()),
                    (Val::Str("changes".into()), Val::List(changes)),
                    (Val::Str("removed".into()), Val::List(removed)),
                ];
                if let Some(at) = e.deleted_at {
                    row.push((Val::Str("deleted_at".into()), Val::Int(at as i64)));
                }
                (e.last_at(), Val::Map(row))
            })
            .collect();
        rows.sort_by_key(|(at, _)| *at);
        if rows.len() > SAVED_LIMIT {
            rows.drain(..rows.len() - SAVED_LIMIT);
        }
        let mut rows: Vec<Val> = rows.into_iter().map(|(_, row)| row).collect();
        while !rows.is_empty() && Val::List(rows.clone()).to_json().to_string().len() > SAVED_CHARS
        {
            let drop = rows.len().div_ceil(8);
            rows.drain(..drop);
        }
        host.kv_set(&format!("{SAVED}{account}"), Val::List(rows));
        let mut accounts: Vec<Val> = host
            .kv_get(SAVED_ACCOUNTS)
            .map(|v| v.as_list().to_vec())
            .unwrap_or_default();
        if !accounts.iter().any(|a| a.snowflake() == Some(account)) {
            accounts.push(Val::Str(account.to_string()));
            host.kv_set(SAVED_ACCOUNTS, Val::List(accounts));
        }
    }

    fn write(&self, host: &mut dyn Host, s: &Settings, kind: &str, msg: &Val, was: Option<&str>) {
        if !s.write_log {
            return;
        }
        let line = serde_json_line(kind, msg, was);
        if let Err(e) = host.append_data(LOG_FILE, &line) {
            host.log(&format!("could not write {LOG_FILE}: {e}"));
        }
    }

    /// A message the client holds: remembered until it is edited or deleted.
    fn remember(&self, s: &Settings, st: &mut State, msg: &Val) {
        let Some(id) = msg.id_at(&["id"]) else {
            return;
        };
        if let Some(channel) = msg.id_at(&["channel_id"]) {
            self.marks.seen_live(channel, id);
            let top = st.newest.entry(channel).or_insert(id);
            *top = (*top).max(id);
            while st.newest.len() > 1024 {
                st.newest.pop_first();
            }
        }
        if st.cache.cap != s.cache_size {
            st.cache.set_cap(s.cache_size);
        }
        match st.logged.get_mut(&id) {
            // A newer copy of a message with history (Sunbird's `remember` refresh).
            Some(e) if e.deleted_at.is_none() => e.msg = slim(msg),
            Some(_) => {}
            None => st.cache.put(id, slim(msg)),
        }
    }

    /// The message as the client should show it: as it is where the rows mark it, else with the
    /// history lines and "Deleted · time" written under its text.
    fn shown(&self, host: &dyn Host, s: &Settings, e: &Logged) -> Val {
        let mut shown = e.msg.clone();
        if self.marks.in_rows() {
            return shown;
        }
        let Some(mark) = Self::mark_of(host, s, e) else {
            return shown;
        };
        let text = content_of(&e.msg).unwrap_or_default();
        let mut lines = vec![text];
        if !mark.changes.is_empty() {
            lines.push(history_markup(host, &mark.changes));
        }
        if let Some(at) = mark.deleted_at {
            lines.push(format!(
                "-# {}",
                host.t("note-deleted", &[("time", &stamp(at))])
            ));
        }
        let body = lines
            .into_iter()
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        let content = e
            .msg
            .get("content")
            .map(|c| like(c, &body))
            .unwrap_or(Val::Str(body));
        shown.set("content", content);
        shown
    }

    /// `id` was deleted: `Some(the message to keep showing)`, or `None` to let the deletion
    /// through.
    fn deleted(
        &self,
        host: &mut dyn Host,
        s: &Settings,
        st: &mut State,
        id: u64,
        channel: Option<u64>,
        guild: Option<u64>,
    ) -> Option<Val> {
        self.marks.forget_live(id);
        if let Some(e) = st.logged.get(&id)
            && e.deleted_at.is_some()
        {
            return Some(self.shown(host, s, e));
        }
        let why = if !s.keep_deleted {
            Some("keepDeleted is off")
        } else {
            None
        };
        let known = st.known(id).cloned().or_else(|| {
            // Sunbird's `fill`: a message Phoenix drew from its own cache never crossed the
            // network; the cache still has it until the deletion is applied.
            let found = channel.and_then(|c| host.phoenix_message(c, id))?;
            host.log(&format!(
                "message_logger: message {id} read from Phoenix's own cache"
            ));
            Some(slim(&found))
        });
        let Some(msg) = known else {
            host.log(&format!(
                "message_logger: message {id} deleted but not kept: not seen (sent before PhoeCord saw this session or pushed out of the cache) and not in Phoenix's own cache"
            ));
            return None;
        };
        let flags = msg.get("flags").and_then(Val::as_i64).unwrap_or(0);
        let why = why
            .or((flags & EPHEMERAL != 0).then_some("an ephemeral message"))
            .or_else(|| Self::skip(host, s, &msg));
        if let Some(why) = why {
            host.log(&format!(
                "message_logger: message {id} deleted but not kept: {why}"
            ));
            st.cache.pop(id);
            st.logged.remove(&id);
            self.marks.remove(id);
            return None;
        }
        st.cache.pop(id);
        let mut e = st
            .logged
            .remove(&id)
            .unwrap_or_else(|| Logged::new(msg.clone()));
        if e.msg.get("channel_id").is_none()
            && let Some(channel) = channel
        {
            e.msg.set("channel_id", Val::Str(channel.to_string()));
        }
        // A message known only from a history page (`GET /channels/{id}/messages`, whose items
        // carry no `guild_id`) is a server message all the same: the deletion says whose, else
        // the channel does. Without it, the update the client got in the deletion's place
        // named no server, and a server message was not kept on screen (live on 1.0.4).
        if e.msg.get("guild_id").is_none()
            && let Some(guild) = guild.or_else(|| channel.and_then(|c| host.channel_guild(c)))
        {
            e.msg.set("guild_id", Val::Str(guild.to_string()));
        }
        e.deleted_at = Some(now_ms());
        self.write(host, s, "deleted", &e.msg, None);
        let shown = self.shown(host, s, &e);
        st.evict();
        st.logged.insert(id, e);
        self.sync_mark(host, s, st, id);
        self.save_soon(host, st);
        Some(shown)
    }

    fn on_update(
        &self,
        host: &mut dyn Host,
        s: &Settings,
        st: &mut State,
        payload: &mut Val,
    ) -> Verdict {
        let Some(m) = payload.get("d").cloned() else {
            return Verdict::Pass;
        };
        let (Some(id), Some(new)) = (m.id_at(&["id"]), content_of(&m)) else {
            return Verdict::Pass;
        };
        if m.get("flags").and_then(Val::as_i64).unwrap_or(0) & EPHEMERAL != 0 {
            return Verdict::Pass;
        }
        let Some(old) = st.known(id).cloned() else {
            self.remember(s, st, &m);
            return Verdict::Pass;
        };
        // An update need not repeat everything: what it leaves out stays.
        let mut next = slim(&m);
        for key in ["timestamp", "attachments", "guild_id", "author"] {
            if next.get(key).is_none()
                && let Some(kept) = old.get(key)
            {
                next.set(key, kept.clone());
            }
        }
        if Self::skip(host, s, &next).is_some() {
            self.remember(s, st, &next);
            return Verdict::Pass;
        }
        let at = now_ms();
        let mut changes = st
            .logged
            .get(&id)
            .map(|e| e.changes.clone())
            .unwrap_or_default();
        let mut removed_all = st
            .logged
            .get(&id)
            .map(|e| e.removed.clone())
            .unwrap_or_default();
        let known = changes.len();
        let old_text = content_of(&old).unwrap_or_default();
        if old_text != new {
            changes.push(Change {
                text: old_text.clone(),
                removed: false,
                at,
            });
        }
        let mut verdict = Verdict::Pass;
        let removed = taken_away(&old, &m);
        if !removed.is_empty() && s.keep_attachments {
            // The attachments stay on the message (Sunbird puts them back into the update).
            let gone: Vec<u64> = removed.iter().map(|a| a.id).collect();
            let back: Vec<Val> = old
                .get("attachments")
                .map(Val::as_list)
                .unwrap_or_default()
                .iter()
                .filter(|a| a.id_at(&["id"]).is_some_and(|i| gone.contains(&i)))
                .cloned()
                .collect();
            let mut list = m
                .get("attachments")
                .map(|a| a.as_list().to_vec())
                .unwrap_or_default();
            list.extend(back);
            next.set("attachments", Val::List(list.clone()));
            if let Some(d) = payload.get_mut("d") {
                d.set("attachments", Val::List(list));
            }
            verdict = Verdict::Changed;
            changes.push(Change {
                text: removed
                    .iter()
                    .map(|a| a.filename.clone())
                    .collect::<Vec<_>>()
                    .join(", "),
                removed: true,
                at,
            });
            removed_all.extend(removed);
        }
        if changes.len() > CHANGES_LIMIT {
            changes.drain(..changes.len() - CHANGES_LIMIT);
        }
        if changes.len() == known && !st.logged.contains_key(&id) {
            self.remember(s, st, &next);
            return verdict;
        }
        if old_text != new {
            self.write(host, s, "edited", &m, Some(&old_text));
        }
        st.cache.pop(id);
        let e = Logged {
            msg: next,
            changes,
            removed: removed_all,
            deleted_at: None,
        };
        let changed = e.changes.len() != known;
        let text = (!self.marks.in_rows() && s.keep_edits && !e.changes.is_empty())
            .then(|| self.shown(host, s, &e));
        st.evict();
        st.logged.insert(id, e);
        self.sync_mark(host, s, st, id);
        if changed {
            self.save_soon(host, st);
        }
        if let (Some(shown), Some(data)) = (text, payload.get_mut("d")) {
            if let Some(content) = shown.get("content") {
                data.set("content", content.clone());
            }
            verdict = Verdict::Changed;
        }
        verdict
    }

    /// Takes message `id`'s deletion and history away (Sunbird's `forget`): a deleted one goes
    /// from the screen, a live one keeps its text without the history. Returns whether there was
    /// anything.
    fn forget(&self, host: &mut dyn Host, s: &Settings, st: &mut State, id: u64) -> bool {
        let Some(e) = st.logged.remove(&id) else {
            return false;
        };
        self.marks.remove(id);
        if e.deleted_at.is_some() {
            let text = |id: u64| Val::Str(id.to_string());
            let mut data = vec![
                (Val::Str("id".into()), text(id)),
                (Val::Str("channel_id".into()), text(e.channel())),
            ];
            if let Some(guild) = e.msg.id_at(&["guild_id"]) {
                data.push((Val::Str("guild_id".into()), text(guild)));
            }
            host.emit_dispatch(local_frame("MESSAGE_DELETE", Val::Map(data)));
        } else {
            let msg = e.msg.clone();
            st.cache.put(id, msg.clone());
            if !self.marks.in_rows() {
                host.emit_dispatch(local_frame("MESSAGE_UPDATE", msg));
            }
        }
        let _ = s;
        true
    }

    /// "Clear Message Logs": everything kept goes, the saved history of every account too.
    fn clear_all(&self, host: &mut dyn Host, s: &Settings, st: &mut State) {
        let ids: Vec<u64> = st.logged.keys().copied().collect();
        for id in ids {
            self.forget(host, s, st, id);
        }
        self.marks.clear();
        Self::erase(host, st);
        if let Some(account) = host.self_id() {
            st.loaded.insert(account);
        }
    }

    fn confirm_clear(&self, host: &mut dyn Host, s: &Settings, st: &mut State) {
        let modal = Modal::new(CONFIRM, host.t("confirm-title", &[]))
            .with(ModalItem::Text(host.t("confirm-body", &[])))
            .button(
                ModalButton::new(CONFIRM_CLEAR, host.t("confirm-clear", &[]))
                    .tone(ButtonTone::Danger),
            )
            .button(ModalButton::new(
                CONFIRM_CANCEL,
                host.t("confirm-cancel", &[]),
            ));
        if let Err(e) = host.open_modal(modal) {
            // No window to ask in: the menu entry clears at once.
            host.log(&format!(
                "message_logger: no confirmation window ({e}), cleared"
            ));
            self.clear_all(host, s, st);
            let body = host.t("cleared", &[]);
            host.notify("MessageLogger", &body);
        }
    }

    /// A page of `channel`'s history the client is about to load: the deleted messages that
    /// belong in it are put back (Sunbird's `deleted_in`). Returns whether it changed.
    fn restore_ghosts(
        &self,
        host: &dyn Host,
        s: &Settings,
        st: &State,
        channel: u64,
        query: Option<&str>,
        body: &mut Val,
    ) -> bool {
        if !s.keep_deleted {
            return false;
        }
        let ghosts: Vec<(u64, &Logged)> = st
            .logged
            .iter()
            .filter(|(_, e)| e.deleted_at.is_some() && e.channel() == channel)
            .filter(|(_, e)| Self::skip(host, s, &e.msg).is_none())
            .map(|(id, e)| (*id, e))
            .collect();
        if ghosts.is_empty() {
            return false;
        }
        let page: Vec<Val> = body.as_list().to_vec();
        let ids: Vec<u64> = page.iter().filter_map(|m| m.id_at(&["id"])).collect();
        let pairs = query
            .map(phoecord_core::route::query_pairs)
            .unwrap_or_default();
        let param = |k: &str| {
            pairs
                .iter()
                .find(|(key, _)| key == k)
                .map(|(_, v)| v.clone())
        };
        let limit = param("limit")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(50);
        let full = page.len() >= limit;
        let (oldest, newest) = (ids.iter().min().copied(), ids.iter().max().copied());
        let mut low = if full { oldest } else { None };
        let mut high = None;
        if let Some(after) = param("after").and_then(|v| v.parse::<u64>().ok()) {
            low = Some(after);
            high = if full { newest } else { None };
        } else if let Some(before) = param("before").and_then(|v| v.parse::<u64>().ok()) {
            high = Some(before);
        } else if param("around").is_some() {
            low = oldest;
            high = newest;
        }
        let add: Vec<(u64, Val)> = ghosts
            .into_iter()
            .filter(|(id, _)| !ids.contains(id))
            .filter(|(id, _)| low.is_none_or(|l| *id > l) && high.is_none_or(|h| *id < h))
            .map(|(id, e)| (id, self.shown(host, s, e)))
            .collect();
        if add.is_empty() {
            return false;
        }
        let mut all: Vec<(u64, Val)> = page
            .into_iter()
            .map(|m| (m.id_at(&["id"]).unwrap_or(0), m))
            .collect();
        all.extend(add);
        // Discord sends a page newest first.
        all.sort_by_key(|a| std::cmp::Reverse(a.0));
        *body = Val::List(all.into_iter().map(|(_, m)| m).collect());
        true
    }

    fn on_delete(
        &self,
        host: &mut dyn Host,
        s: &Settings,
        st: &mut State,
        payload: &mut Val,
    ) -> Verdict {
        let Some(id) = payload.id_at(&["d", "id"]) else {
            return Verdict::Pass;
        };
        let channel = payload.id_at(&["d", "channel_id"]);
        let guild = payload.id_at(&["d", "guild_id"]);
        let dropped = {
            let before = st.dropped.len();
            st.dropped.retain(|&d| d != id);
            st.dropped.len() != before
        };
        let Some(mut shown) = self.deleted(host, s, st, id, channel, guild) else {
            return Verdict::Pass;
        };
        if dropped {
            // The client removed the message itself: an update of a message it no longer has
            // shows nothing, so it comes back as a new one (Sunbird's `Restore`). Only the
            // channel's newest message comes back live (an older one would move the read state
            // and look new; it comes back with the history), and quietly.
            let channel = shown.id_at(&["channel_id"]).unwrap_or(0);
            let newest = st.newest.get(&channel).copied().unwrap_or(0);
            if id >= newest {
                let flags = shown.get("flags").and_then(Val::as_i64).unwrap_or(0);
                shown.set("flags", Val::Int(flags | SUPPRESS_NOTIFICATIONS));
                for key in ["mentions", "mention_roles"] {
                    shown.set(key, Val::List(Vec::new()));
                }
                shown.set("mention_everyone", Val::Bool(false));
                shown.set("nonce", Val::Null);
                rewrite(payload, "MESSAGE_CREATE", shown);
                return Verdict::Changed;
            }
            host.log(&format!(
                "message_logger: message {id} is not the newest of channel {channel}: kept for its history, not added back live"
            ));
        }
        let place = match (channel, shown.id_at(&["guild_id"])) {
            (Some(c), Some(g)) => format!("channel {c} of server {g}"),
            (Some(c), None) => format!("channel {c} (no server)"),
            _ => "an unknown channel".to_string(),
        };
        if self.marks.in_rows() {
            // The row draws it: the deletion never reaches the client (Sunbird drops it).
            host.log(&format!(
                "message_logger: kept deletion of {id} in {place}: dropped for the client (a row draws it)"
            ));
            return Verdict::Drop;
        }
        host.log(&format!(
            "message_logger: kept deletion of {id} in {place}: sent to the client as an update with its lines (no row draws the marks)"
        ));
        rewrite(payload, "MESSAGE_UPDATE", shown);
        Verdict::Changed
    }

    fn on_bulk(
        &self,
        host: &mut dyn Host,
        s: &Settings,
        st: &mut State,
        payload: &mut Val,
        extra: &mut Vec<Val>,
    ) -> Verdict {
        let ids: Vec<Val> = payload
            .at(&["d", "ids"])
            .map(|l| l.as_list().to_vec())
            .unwrap_or_default();
        let channel = payload.id_at(&["d", "channel_id"]);
        let guild = payload.id_at(&["d", "guild_id"]);
        let template = payload.clone();
        let mut shown = Vec::new();
        let mut gone = Vec::new();
        for v in ids {
            match v
                .snowflake()
                .and_then(|id| self.deleted(host, s, st, id, channel, guild))
            {
                Some(m) => shown.push(m),
                None => gone.push(v),
            }
        }
        if shown.is_empty() {
            return Verdict::Pass;
        }
        host.log(&format!(
            "message_logger: kept {} of a bulk deletion in channel {}: {}",
            shown.len(),
            channel.unwrap_or(0),
            if self.marks.in_rows() {
                "dropped for the client (a row draws them)"
            } else {
                "sent to the client as updates with their lines"
            }
        ));
        if self.marks.in_rows() {
            // Sunbird: the kept ids leave the bulk deletion, the rest go through.
            if gone.is_empty() {
                return Verdict::Drop;
            }
            if let Some(d) = payload.get_mut("d") {
                d.set("ids", Val::List(gone));
            }
            return Verdict::Changed;
        }
        let mut shown = shown.into_iter();
        let Some(first) = shown.next() else {
            return Verdict::Pass;
        };
        rewrite(payload, "MESSAGE_UPDATE", first);
        extra.extend(shown.map(|m| frame_like(&template, "MESSAGE_UPDATE", m)));
        // Messages not kept are still deleted.
        if !gone.is_empty() {
            let mut data = template.get("d").cloned().unwrap_or_else(Val::map);
            data.set("ids", Val::List(gone));
            extra.push(frame_like(&template, "MESSAGE_DELETE_BULK", data));
        }
        Verdict::Changed
    }
}

fn serde_json_line(kind: &str, msg: &Val, was: Option<&str>) -> String {
    use phoecord_core::Val as V;
    let attachments: Vec<V> = msg
        .get("attachments")
        .map(V::as_list)
        .unwrap_or_default()
        .iter()
        .filter_map(|a| a.str_at(&["url"]))
        .map(|u| V::Str(u.into()))
        .collect();
    let s = |v: Option<&str>| v.map_or(V::Null, |x| V::Str(x.into()));
    let id = |v: Option<u64>| v.map_or(V::Null, |x| V::Str(x.to_string()));
    let line = V::Map(vec![
        (V::Str("time".into()), V::Str(rfc3339(now_ms() / 1000))),
        (V::Str("kind".into()), V::Str(kind.into())),
        (V::Str("id".into()), id(msg.id_at(&["id"]))),
        (V::Str("channel".into()), id(msg.id_at(&["channel_id"]))),
        (V::Str("guild".into()), id(msg.id_at(&["guild_id"]))),
        (
            V::Str("author".into()),
            s(msg
                .str_at(&["author", "global_name"])
                .or_else(|| msg.str_at(&["author", "username"]))),
        ),
        (V::Str("content".into()), s(content_of(msg).as_deref())),
        (V::Str("was".into()), s(was)),
        (V::Str("attachments".into()), V::List(attachments)),
    ]);
    line.to_json().to_string()
}

impl Plugin for MessageLogger {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn wants(&self, event: &EventKind) -> bool {
        match event {
            EventKind::Dispatch { name } => wants_dispatch(name),
            EventKind::RestResponse { method, route } => wants_history(method, route),
            EventKind::Ui { name } => matches!(*name, "menu_action" | "modal_action"),
            _ => false,
        }
    }

    fn wants_gateway(&self) -> bool {
        true
    }

    fn on_event(&self, host: &mut dyn Host, event: Event<'_>) -> Verdict {
        let s = Settings::read(host);
        let mut st = self.lock();
        let st = &mut *st;
        self.load(host, &s, st);
        self.refresh(host, &s, st);
        match event {
            Event::Ui(UiEvent::MenuAction {
                entry: MENU_REMOVE_DELETED,
                message_id,
                ..
            }) => {
                if st
                    .logged
                    .get(&message_id)
                    .is_some_and(|e| e.deleted_at.is_some())
                    && self.forget(host, &s, st, message_id)
                {
                    self.save_soon(host, st);
                }
                Verdict::Pass
            }
            Event::Ui(UiEvent::MenuAction {
                entry: MENU_CLEAR_LOGS,
                ..
            }) => {
                self.confirm_clear(host, &s, st);
                Verdict::Pass
            }
            Event::Ui(UiEvent::ModalAction {
                modal: CONFIRM,
                action: CONFIRM_CLEAR,
            }) => {
                self.clear_all(host, &s, st);
                Verdict::Pass
            }
            Event::RestResponse {
                method,
                route,
                body,
                ..
            } if wants_history(method, route) => {
                for m in body.as_list() {
                    self.remember(&s, st, m);
                }
                let Some(channel) = message_route_channel(route) else {
                    return Verdict::Pass;
                };
                let query = host.request_query();
                if self.restore_ghosts(host, &s, st, channel, query.as_deref(), body) {
                    host.log(&format!(
                        "message_logger: put the deleted messages of channel {channel} back into the history the client loaded"
                    ));
                    Verdict::Changed
                } else {
                    Verdict::Pass
                }
            }
            Event::Dispatch {
                name,
                payload,
                extra,
            } if wants_dispatch(name) => match name {
                "MESSAGE_CREATE" => {
                    if let Some(m) = payload.get("d") {
                        let m = m.clone();
                        self.remember(&s, st, &m);
                    }
                    Verdict::Pass
                }
                "MESSAGE_UPDATE" => self.on_update(host, &s, st, payload),
                LOCAL_DELETE_EVENT => {
                    let id = payload.id_at(&["d", "id"]);
                    let channel = payload.id_at(&["d", "channel_id"]);
                    // A message of yours Phoenix drew from its cache: read it now, before
                    // Phoenix applies its own removal.
                    if let (Some(id), Some(channel)) = (id, channel)
                        && st.known(id).is_none()
                        && let Some(found) = host.phoenix_message(channel, id)
                    {
                        self.remember(&s, st, &found);
                    }
                    if let Some(id) = id
                        && st.known(id).is_some()
                    {
                        host.log(&format!(
                            "message_logger: you deleted message {id}; the client removed it, so it comes back when the deletion arrives"
                        ));
                        st.dropped.push_back(id);
                        while st.dropped.len() > 256 {
                            st.dropped.pop_front();
                        }
                    }
                    Verdict::Pass
                }
                "MESSAGE_DELETE" => self.on_delete(host, &s, st, payload),
                "MESSAGE_DELETE_BULK" => self.on_bulk(host, &s, st, payload, extra),
                TIMER_EVENT => {
                    if payload.str_at(&["d", "tag"]) == Some(SAVE_TAG) {
                        self.save_now(host, &s, st);
                    }
                    Verdict::Pass
                }
                // READY: the account is known now; `load` above read its history.
                _ => Verdict::Pass,
            },
            _ => Verdict::Pass,
        }
    }
}

#[cfg(test)]
mod tests;
