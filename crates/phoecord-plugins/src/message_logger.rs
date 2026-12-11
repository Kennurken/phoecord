//! MessageLogger: keep deleted messages on screen and show what edited messages used to say.
//!
//! Adapted from the v0 implementation and from Vencord's MessageLogger
//! (Copyright (c) Vendicated and contributors, GPL-3.0-or-later).
//!
//! The plugin remembers recent messages. When Discord says one was deleted, the client gets an edit
//! instead, with a "deleted" line on top; edits get their earlier versions underneath. Like Vencord,
//! this only lasts until the client reloads the channel. With `write_log` every deletion and edit is
//! also appended to `data/plugins/message_logger/messages.jsonl` (read it with `phoecord log`).
//! What it showed is also kept as [`Marks`], which the loader's hook on Phoenix's message row reads.
//! While that hook is on in the same process ([`Marks::show_in_rows`], an in-process launch), the
//! rows say it instead and the text is left as it was: a deletion becomes an update with the
//! message's own text, and an edit passes unchanged. Through the proxy the hook cannot see the
//! marks, so the text is marked.
//!
//! # For a UI (task 2.4.9)
//!
//! A [`Mark`] has what Vencord's row, edit lines and history window show: every logged
//! [`Version`] with the time it was written, the current one, when the message was posted (so
//! [`Mark::has_unlogged_versions`] can say an earlier state was missed) and the attachments an
//! edit removed. [`Marks::in_channel`] lists a channel's marked messages. Vencord's "Clear
//! Message History" (a message) and "Clear Message Log" (a channel) are menu entries of this
//! plugin: they forget the history, and a message kept after its deletion goes from the screen.
//!
//! The history window (task 2.4.10): the message menu's "View Edit History" opens Vencord's
//! window as a modal where the host draws modals: each logged version with its time, oldest first,
//! then the current one, the attachments edits removed, and a line when earlier states were
//! missed. A message with nothing logged, or a host without modals, gets a notification.
//!
//! Settings (`[plugins.message_logger]`): `cache_size` (5000), `ignore_self` (true), `ignore_bots`
//! (false), `show_edits` (true), `write_log` (true), and Vencord's `logDeletes` (true),
//! `logDeletedAttachments` (true), `ignoreUsers`, `ignoreChannels` and `ignoreGuilds` (ids
//! separated by commas or spaces). A channel's category does not count for `ignoreChannels`.
//! Ephemeral messages (only you saw them) are never kept after their deletion.

use phoecord_core::modal::{MAX_PARTS, MAX_TEXT};
use phoecord_core::route::message_route_channel;
use phoecord_core::{
    Event, EventKind, Host, Manifest, MenuEntry, MenuKind, Modal, ModalButton, ModalItem, Plugin,
    UiEvent, Val, Verdict,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// File name inside the plugin's data folder.
pub const LOG_FILE: &str = "messages.jsonl";
const DELETED: &str = "-# 🗑 deleted";
const MAX_HISTORY: usize = 5;
const DEFAULT_CACHE: usize = 5000;
const MIN_CACHE: usize = 100;
/// The flag of a message only you see.
const EPHEMERAL: i64 = 1 << 6;
pub const MENU_CLEAR_MESSAGE: &str = "clear_message_history";
const MENU_CLEAR_CHANNEL: &str = "clear_channel_log";
pub const MENU_HISTORY: &str = "view_edit_history";
/// The history window's modal id.
const WINDOW: &str = "history";

/// A server time (ISO 8601) as `2026-12-03 15:10`; empty when not known.
fn short_time(at: Option<&str>) -> String {
    at.map(|t| t.chars().take(16).collect::<String>().replace('T', " "))
        .unwrap_or_default()
}

/// Vencord's history window of `mark`.
pub fn history_window(host: &dyn Host, mark: &Mark) -> Modal {
    let cut = |s: &str| -> String { s.chars().take(MAX_TEXT).collect() };
    let mut items: Vec<ModalItem> = Vec::new();
    if mark.deleted {
        items.push(ModalItem::Alert(host.t("window-deleted", &[])));
    }
    if mark.has_unlogged_versions() {
        items.push(ModalItem::Muted(host.t("window-unlogged", &[])));
    }
    let current = host.t("window-current", &[]);
    let versions = mark
        .history
        .iter()
        .map(|v| (v, None))
        .chain([(&mark.current, Some(current))]);
    // Two items a version, the newest kept when there are too many: room for the head, the
    // removed attachments' line and one "earlier versions not shown".
    let room = (MAX_PARTS - items.len() - 2) / 2;
    let all: Vec<_> = versions.collect();
    let skipped = all.len().saturating_sub(room);
    if skipped > 0 {
        let more = host.t("window-earlier", &[("count", &skipped.to_string())]);
        items.push(ModalItem::Muted(more));
    }
    for (version, label) in all.into_iter().skip(skipped) {
        let mut time = short_time(version.at.as_deref());
        if let Some(label) = label {
            time = if time.is_empty() {
                label
            } else {
                format!("{time} · {label}")
            };
        }
        if !time.is_empty() {
            items.push(ModalItem::Muted(time));
        }
        let text = if version.content.is_empty() {
            host.t("window-empty", &[])
        } else {
            cut(&version.content)
        };
        items.push(ModalItem::Text(text));
    }
    if !mark.removed_attachments.is_empty() {
        let names: Vec<&str> = mark
            .removed_attachments
            .iter()
            .map(|a| a.filename.as_str())
            .collect();
        let line = host.t("window-removed", &[("files", &names.join(", "))]);
        items.push(ModalItem::Muted(cut(&line)));
    }
    let mut modal = Modal::new(WINDOW, host.t("history-title", &[]));
    for item in items {
        modal = modal.with(item);
    }
    modal.button(ModalButton::new("close", host.t("window-close", &[])))
}

struct Entry {
    msg: Val,
    history: Vec<Version>,
    /// Attachments edits took away.
    removed: Vec<Attachment>,
    tick: u64,
}

/// A least-recently-used map of messages by id.
#[derive(Default)]
struct Lru {
    cap: usize,
    tick: u64,
    items: HashMap<u64, Entry>,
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

    fn touch(&mut self, id: u64) {
        self.tick += 1;
        if let Some(e) = self.items.get_mut(&id) {
            self.order.remove(&e.tick);
            e.tick = self.tick;
            self.order.insert(self.tick, id);
        }
    }

    fn get_mut(&mut self, id: u64) -> Option<&mut Entry> {
        self.touch(id);
        self.items.get_mut(&id)
    }

    fn put(&mut self, id: u64, msg: Val) {
        if let Some(e) = self.get_mut(id) {
            e.msg = msg;
            return;
        }
        self.tick += 1;
        self.order.insert(self.tick, id);
        self.items.insert(
            id,
            Entry {
                msg,
                history: Vec::new(),
                removed: Vec::new(),
                tick: self.tick,
            },
        );
        self.evict();
    }

    fn pop(&mut self, id: u64) -> Option<Entry> {
        let e = self.items.remove(&id)?;
        self.order.remove(&e.tick);
        Some(e)
    }
}

/// One state of a message's text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Version {
    pub content: String,
    /// When it was written, as the server's ISO 8601 text: the message's time for its first
    /// state, else the edit's. `None` when the server did not say.
    pub at: Option<String>,
}

impl Version {
    fn of(msg: &Val) -> Version {
        let at = msg
            .str_at(&["edited_timestamp"])
            .or_else(|| msg.str_at(&["timestamp"]));
        Version {
            content: content_of(msg).unwrap_or_default(),
            at: at.map(str::to_string),
        }
    }
}

/// An attachment an edit took off a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attachment {
    pub id: u64,
    pub filename: String,
    pub url: String,
    pub content_type: Option<String>,
}

/// A message the plugin shows as deleted or edited.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mark {
    pub deleted: bool,
    pub channel_id: u64,
    /// When the message was posted.
    pub posted_at: Option<String>,
    /// Earlier versions, oldest first, the last few only.
    pub history: Vec<Version>,
    /// What it says now, or said when it was deleted.
    pub current: Version,
    /// Attachments edits took away; a mark can have these and no history.
    pub removed_attachments: Vec<Attachment>,
}

impl Mark {
    /// Whether the message had states before the oldest one logged: it was edited before the
    /// plugin saw it, or more often than the history keeps.
    pub fn has_unlogged_versions(&self) -> bool {
        let oldest = self.history.first().unwrap_or(&self.current);
        self.posted_at.is_some() && oldest.at != self.posted_at
    }

    fn of(msg: &Val, deleted: bool, history: Vec<Version>, removed: Vec<Attachment>) -> Mark {
        Mark {
            deleted,
            channel_id: msg.id_at(&["channel_id"]).unwrap_or(0),
            posted_at: msg.str_at(&["timestamp"]).map(str::to_string),
            history,
            current: Version::of(msg),
            removed_attachments: removed,
        }
    }
}

#[derive(Default)]
struct MarkMap {
    items: HashMap<u64, Mark>,
    /// The ids in `items`, the one set longest ago first.
    order: VecDeque<u64>,
}

/// The deleted and edited messages by id, for a UI that marks their rows. Unlike the cache it
/// keeps a message after its deletion.
#[derive(Default)]
pub struct Marks {
    map: Mutex<MarkMap>,
    /// A UI in this process shows the marks, so the messages' text need not.
    in_rows: AtomicBool,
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
        self.in_rows.store(true, Ordering::Release);
    }

    fn in_rows(&self) -> bool {
        self.in_rows.load(Ordering::Acquire)
    }

    pub fn get(&self, id: u64) -> Option<Mark> {
        self.lock().items.get(&id).cloned()
    }

    /// Whether `id` is a message kept after its deletion: the client's own logic must not pick
    /// it (edit-last, task 2.4.11).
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
    /// `None` when none is known.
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
}

/// The marks of the built-in plugin, which a UI hook in the same process reads.
pub fn shared_marks() -> Arc<Marks> {
    static SHARED: OnceLock<Arc<Marks>> = OnceLock::new();
    SHARED.get_or_init(Arc::default).clone()
}

pub struct MessageLogger {
    manifest: Manifest,
    cache: Mutex<Lru>,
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
                    "Keep deleted messages visible and show edit history",
                );
                m.authors = vec!["Cheterin Group".into()];
                m.vencord = Some("MessageLogger".into());
                m.menu = vec![
                    MenuEntry::new(MENU_HISTORY, "menu-view-edit-history").with_icon("Clock"),
                    MenuEntry::new(MENU_CLEAR_MESSAGE, "menu-clear-message-history")
                        .with_icon("Trash"),
                    MenuEntry::new(MENU_CLEAR_CHANNEL, "menu-clear-channel-log")
                        .with_icon("Trash")
                        .in_menu(MenuKind::Channel),
                ];
                m
            },
            cache: Mutex::new(Lru::default()),
            marks,
        }
    }
}

impl Default for MessageLogger {
    fn default() -> Self {
        Self::new()
    }
}

/// Gateway events the plugin reacts to.
fn wants_dispatch(name: &str) -> bool {
    matches!(
        name,
        "MESSAGE_CREATE" | "MESSAGE_UPDATE" | "MESSAGE_DELETE" | "MESSAGE_DELETE_BULK"
    )
}

/// `GET /channels/{id}/messages`: history the client loaded, which we learn from.
fn wants_history(method: &str, route: &str) -> bool {
    method == "GET"
        && route.trim_end_matches('/').ends_with("/messages")
        && message_route_channel(route).is_some()
}

struct Settings {
    cache_size: usize,
    ignore_self: bool,
    ignore_bots: bool,
    show_edits: bool,
    write_log: bool,
    log_deletes: bool,
    log_deleted_attachments: bool,
    ignore_users: Vec<u64>,
    ignore_channels: Vec<u64>,
    ignore_guilds: Vec<u64>,
}

impl Settings {
    fn read(host: &dyn Host) -> Settings {
        let flag = |k: &str, d: bool| host.setting(k).and_then(|v| v.as_bool()).unwrap_or(d);
        let ids = |k: &str| -> Vec<u64> {
            match host.setting(k) {
                Some(v) => v.as_str().map_or_else(Vec::new, |text| {
                    text.split(|c: char| !c.is_ascii_digit())
                        .filter_map(|part| part.parse().ok())
                        .collect()
                }),
                None => Vec::new(),
            }
        };
        Settings {
            cache_size: host
                .setting("cache_size")
                .and_then(|v| v.as_i64())
                .map_or(DEFAULT_CACHE, |n| (n.max(0) as usize).max(MIN_CACHE)),
            ignore_self: flag("ignore_self", true),
            ignore_bots: flag("ignore_bots", false),
            show_edits: flag("show_edits", true),
            write_log: flag("write_log", true),
            log_deletes: flag("logDeletes", true),
            log_deleted_attachments: flag("logDeletedAttachments", true),
            ignore_users: ids("ignoreUsers"),
            ignore_channels: ids("ignoreChannels"),
            ignore_guilds: ids("ignoreGuilds"),
        }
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

fn one_line(s: &str, max: usize) -> String {
    let flat: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() > max {
        format!("{}…", flat.chars().take(max).collect::<String>())
    } else {
        flat
    }
}

fn annotate(content: &str, history: &[Version]) -> String {
    let mut out = content.to_string();
    for old in history.iter().rev() {
        out.push_str(&format!("\n-# ✏ was: {}", one_line(&old.content, 300)));
    }
    out
}

/// `2026-11-23T12:00:00Z` from unix seconds (civil-from-days, no time crate needed).
fn rfc3339(secs: u64) -> String {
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

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The attachments of `old` that `new` no longer has; none when `new` does not list any field
/// (a partial update).
fn taken_away(old: &Val, new: &Val) -> Vec<Attachment> {
    let Some(kept) = new.get("attachments") else {
        return Vec::new();
    };
    let kept: Vec<u64> = kept
        .as_list()
        .iter()
        .filter_map(|a| a.id_at(&["id"]))
        .collect();
    old.get("attachments")
        .map(Val::as_list)
        .unwrap_or_default()
        .iter()
        .filter_map(|a| {
            let id = a.id_at(&["id"]).filter(|id| !kept.contains(id))?;
            Some(Attachment {
                id,
                filename: a.str_at(&["filename"]).unwrap_or_default().to_string(),
                url: a.str_at(&["url"]).unwrap_or_default().to_string(),
                content_type: a.str_at(&["content_type"]).map(str::to_string),
            })
        })
        .collect()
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

impl MessageLogger {
    fn skip(&self, host: &dyn Host, s: &Settings, msg: &Val) -> bool {
        let mine = host.self_id().is_some() && msg.id_at(&["author", "id"]) == host.self_id();
        let listed = |ids: &[u64], path: &[&str]| msg.id_at(path).is_some_and(|i| ids.contains(&i));
        (s.ignore_self && mine)
            || (s.ignore_bots && msg.at(&["author", "bot"]).and_then(Val::as_bool) == Some(true))
            || listed(&s.ignore_users, &["author", "id"])
            || listed(&s.ignore_channels, &["channel_id"])
            || listed(&s.ignore_guilds, &["guild_id"])
    }

    fn with_cache<R>(&self, s: &Settings, f: impl FnOnce(&mut Lru) -> R) -> R {
        let mut c = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if c.cap != s.cache_size {
            c.set_cap(s.cache_size);
        }
        f(&mut c)
    }

    fn remember(&self, s: &Settings, msg: &Val) {
        if let Some(id) = msg.id_at(&["id"]) {
            if let Some(channel) = msg.id_at(&["channel_id"]) {
                self.marks.seen_live(channel, id);
            }
            self.with_cache(s, |c| c.put(id, msg.clone()));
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

    /// The message to show instead of its deletion, or `None` to let the deletion through.
    fn deleted(&self, host: &mut dyn Host, s: &Settings, id: u64) -> Option<Val> {
        self.marks.forget_live(id);
        let e = self.with_cache(s, |c| c.pop(id))?;
        let (msg, history) = (e.msg, e.history);
        let flags = msg.get("flags").and_then(Val::as_i64).unwrap_or(0);
        if !s.log_deletes || flags & EPHEMERAL != 0 || self.skip(host, s, &msg) {
            return None;
        }
        self.write(host, s, "deleted", &msg, None);
        let mark = Mark::of(&msg, true, history.clone(), e.removed);
        self.marks.set(id, mark, s.cache_size);
        if self.marks.in_rows() {
            return Some(msg);
        }
        let text = content_of(&msg).unwrap_or_default();
        let body = if text.is_empty() {
            DELETED.to_string()
        } else {
            format!("{DELETED}\n{text}")
        };
        let body = annotate(&body, &history);
        let mut shown = msg.clone();
        let content = msg
            .get("content")
            .map(|c| like(c, &body))
            .unwrap_or(Val::Str(body));
        shown.set("content", content);
        Some(shown)
    }

    fn on_update(&self, host: &mut dyn Host, s: &Settings, payload: &mut Val) -> Verdict {
        let Some(m) = payload.get("d").cloned() else {
            return Verdict::Pass;
        };
        let (Some(id), Some(new)) = (m.id_at(&["id"]), content_of(&m)) else {
            return Verdict::Pass;
        };
        let skip = self.skip(host, s, &m);
        let change = self.with_cache(s, |c| {
            let e = c.get_mut(id)?;
            let taken = if skip || !s.log_deleted_attachments {
                Vec::new()
            } else {
                taken_away(&e.msg, &m)
            };
            let attachments_changed = !taken.is_empty();
            e.removed.extend(taken);
            let old = Version::of(&e.msg);
            // An update need not repeat everything: what it leaves out stays.
            let mut next = m.clone();
            for key in ["timestamp", "attachments", "guild_id"] {
                if next.get(key).is_none()
                    && let Some(kept) = e.msg.get(key)
                {
                    next.set(key, kept.clone());
                }
            }
            e.msg = next;
            let edited = (old.content != new && !skip).then(|| {
                e.history.push(old.clone());
                if e.history.len() > MAX_HISTORY {
                    e.history.remove(0);
                }
                old.content.clone()
            });
            if edited.is_none() && !attachments_changed {
                return None;
            }
            Some((edited, e.msg.clone(), e.history.clone(), e.removed.clone()))
        });
        let Some((edited, msg, history, removed)) = change else {
            return Verdict::Pass;
        };
        if let Some(old) = &edited {
            self.write(host, s, "edited", &m, Some(old));
        }
        // With edits not shown, only the attachments an edit took away are.
        let shown_history = if s.show_edits {
            history.clone()
        } else {
            Vec::new()
        };
        if shown_history.is_empty() && removed.is_empty() {
            return Verdict::Pass;
        }
        let mark = Mark::of(&msg, false, shown_history, removed);
        self.marks.set(id, mark, s.cache_size);
        if edited.is_none() || !s.show_edits || self.marks.in_rows() {
            return Verdict::Pass;
        }
        let shown = annotate(&new, &history);
        let Some(data) = payload.get_mut("d") else {
            return Verdict::Pass;
        };
        let v = data
            .get("content")
            .map(|c| like(c, &shown))
            .unwrap_or(Val::Str(shown));
        data.set("content", v);
        Verdict::Changed
    }

    /// "Clear Message History": forgets what the message said before. One kept on screen after
    /// its deletion is deleted there now; one whose text carries the marks gets its own back.
    fn clear(&self, host: &mut dyn Host, s: &Settings, id: u64) {
        let plain = self.with_cache(s, |c| {
            let e = c.get_mut(id)?;
            e.history.clear();
            e.removed.clear();
            Some(e.msg.clone())
        });
        let Some(mark) = self.marks.remove(id) else {
            return;
        };
        let local = |name: &str, data: Val| {
            Val::Map(vec![
                (Val::Str("op".into()), Val::Int(0)),
                (Val::Str("t".into()), Val::Str(name.into())),
                (Val::Str("d".into()), data),
            ])
        };
        if mark.deleted {
            let text = |id: u64| Val::Str(id.to_string());
            let data = Val::Map(vec![
                (Val::Str("id".into()), text(id)),
                (Val::Str("channel_id".into()), text(mark.channel_id)),
            ]);
            host.emit_dispatch(local("MESSAGE_DELETE", data));
        } else if !self.marks.in_rows()
            && let Some(msg) = plain
        {
            host.emit_dispatch(local("MESSAGE_UPDATE", msg));
        }
    }

    fn on_bulk(
        &self,
        host: &mut dyn Host,
        s: &Settings,
        payload: &mut Val,
        extra: &mut Vec<Val>,
    ) -> Verdict {
        let ids: Vec<Val> = payload
            .at(&["d", "ids"])
            .map(|l| l.as_list().to_vec())
            .unwrap_or_default();
        let template = payload.clone();
        let mut shown = Vec::new();
        let mut gone = Vec::new();
        for v in ids {
            match v.snowflake().and_then(|id| self.deleted(host, s, id)) {
                Some(m) => shown.push(m),
                None => gone.push(v),
            }
        }
        let mut shown = shown.into_iter();
        let Some(first) = shown.next() else {
            return Verdict::Pass;
        };
        rewrite(payload, "MESSAGE_UPDATE", first);
        extra.extend(shown.map(|m| frame_like(&template, "MESSAGE_UPDATE", m)));
        // Messages we did not have (or that you deleted yourself) are still deleted.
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
        (V::Str("time".into()), V::Str(rfc3339(now_secs()))),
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
            EventKind::Ui { name } => matches!(*name, "menu_action" | "channel_menu_action"),
            _ => false,
        }
    }

    fn wants_gateway(&self) -> bool {
        true
    }

    fn on_event(&self, host: &mut dyn Host, event: Event<'_>) -> Verdict {
        match event {
            Event::Ui(UiEvent::MenuAction {
                entry: MENU_HISTORY,
                message_id,
                ..
            }) => {
                let opened = match self.marks.get(message_id) {
                    Some(mark) => host.open_modal(history_window(host, &mark)).map_err(Some),
                    None => Err(None),
                };
                if let Err(e) = opened {
                    let key = match e {
                        Some(e) => {
                            host.log(&format!("message_logger: no window ({e})"));
                            "history-no-window"
                        }
                        None => "history-none",
                    };
                    let body = host.t(key, &[]);
                    host.notify("MessageLogger", &body);
                }
                Verdict::Pass
            }
            Event::Ui(UiEvent::MenuAction {
                entry: MENU_CLEAR_MESSAGE,
                message_id,
                ..
            }) => {
                let s = Settings::read(host);
                self.clear(host, &s, message_id);
                Verdict::Pass
            }
            Event::Ui(UiEvent::ChannelMenuAction {
                entry: MENU_CLEAR_CHANNEL,
                channel_id,
                ..
            }) => {
                let s = Settings::read(host);
                for id in self.marks.in_channel(channel_id) {
                    self.clear(host, &s, id);
                }
                Verdict::Pass
            }
            Event::RestResponse {
                method,
                route,
                body,
                ..
            } if wants_history(method, route) => {
                let s = Settings::read(host);
                for m in body.as_list() {
                    self.remember(&s, m);
                }
                Verdict::Pass
            }
            Event::Dispatch {
                name,
                payload,
                extra,
            } if wants_dispatch(name) => {
                let s = Settings::read(host);
                match name {
                    "MESSAGE_CREATE" => {
                        if let Some(m) = payload.get("d") {
                            self.remember(&s, m);
                        }
                        Verdict::Pass
                    }
                    "MESSAGE_UPDATE" => self.on_update(host, &s, payload),
                    "MESSAGE_DELETE" => {
                        let Some(id) = payload.id_at(&["d", "id"]) else {
                            return Verdict::Pass;
                        };
                        match self.deleted(host, &s, id) {
                            Some(shown) => {
                                rewrite(payload, "MESSAGE_UPDATE", shown);
                                Verdict::Changed
                            }
                            None => Verdict::Pass,
                        }
                    }
                    _ => self.on_bulk(host, &s, payload, extra),
                }
            }
            _ => Verdict::Pass,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use phoecord_plugin_runtime::{Chain, Outcome};

    /// A host with settings, an own user id and a captured log file.
    #[derive(Default)]
    struct TestHost {
        settings: HashMap<String, Val>,
        me: Option<u64>,
        lines: Vec<String>,
        /// What was shown to the client alone.
        local: Vec<Val>,
        draws_modals: bool,
        modals: Vec<Modal>,
        notes: Vec<String>,
    }

    impl Host for TestHost {
        fn setting(&self, key: &str) -> Option<Val> {
            self.settings.get(key).cloned()
        }
        fn kv_get(&self, _: &str) -> Option<Val> {
            None
        }
        fn kv_set(&mut self, _: &str, _: Val) {}
        fn self_id(&self) -> Option<u64> {
            self.me
        }
        fn notify(&mut self, _: &str, body: &str) {
            self.notes.push(body.into());
        }
        fn log(&mut self, _: &str) {}
        fn emit_send(&mut self, _: i64, _: Val) {}
        fn emit_dispatch(&mut self, payload: Val) {
            self.local.push(payload);
        }
        fn open_modal(&mut self, modal: Modal) -> Result<(), String> {
            modal.check().map_err(|e| e.to_string())?;
            if !self.draws_modals {
                return Err("no modals".into());
            }
            self.modals.push(modal);
            Ok(())
        }
        fn t(&self, key: &str, args: &[(&str, &str)]) -> String {
            crate::testutil::tr("", key, args)
        }
        fn guild_emojis(&self, _: u64) -> Vec<u64> {
            Vec::new()
        }
        fn channel_guild(&self, _: u64) -> Option<u64> {
            None
        }
        fn append_data(&mut self, file: &str, line: &str) -> Result<(), String> {
            assert_eq!(file, LOG_FILE);
            self.lines.push(line.to_string());
            Ok(())
        }
    }

    impl phoecord_core::ChainHost for TestHost {}

    fn host() -> TestHost {
        let mut h = TestHost {
            me: Some(1),
            ..TestHost::default()
        };
        h.settings.insert("write_log".into(), Val::Bool(false));
        h
    }

    fn j(s: &str) -> Val {
        Val::from_json(serde_json::from_str(s).unwrap())
    }

    /// Run one gateway frame through the plugin; returns the (possibly rewritten) frame and extras.
    fn dispatch(p: &MessageLogger, h: &mut TestHost, json: &str) -> (Verdict, Val, Vec<Val>) {
        let mut payload = j(json);
        let name = payload.str_at(&["t"]).unwrap().to_string();
        let mut extra = Vec::new();
        let v = p.on_event(
            h,
            Event::Dispatch {
                name: &name,
                payload: &mut payload,
                extra: &mut extra,
            },
        );
        (v, payload, extra)
    }

    #[test]
    fn matching_rules() {
        assert!(wants_dispatch("MESSAGE_DELETE"));
        assert!(wants_dispatch("MESSAGE_DELETE_BULK"));
        assert!(!wants_dispatch("TYPING_START"));
        assert!(wants_history("GET", "/channels/9/messages"));
        assert!(!wants_history("POST", "/channels/9/messages"));
        assert!(!wants_history("GET", "/channels/9/pins"));
        let p = MessageLogger::new();
        assert!(p.wants(&EventKind::Dispatch {
            name: "MESSAGE_CREATE"
        }));
        assert!(!p.wants(&EventKind::Send { op: 3 }));
    }

    #[test]
    fn delete_becomes_marked_edit() {
        let p = MessageLogger::new();
        let mut h = host();
        dispatch(
            &p,
            &mut h,
            r#"{"op":0,"s":5,"t":"MESSAGE_CREATE","d":{"id":"50","channel_id":"9","content":"hej","author":{"id":"2"}}}"#,
        );
        let (v, d, _) = dispatch(
            &p,
            &mut h,
            r#"{"op":0,"s":6,"t":"MESSAGE_DELETE","d":{"id":"50","channel_id":"9"}}"#,
        );
        assert_eq!(v, Verdict::Changed);
        assert_eq!(d.str_at(&["t"]), Some("MESSAGE_UPDATE"));
        assert_eq!(d.str_at(&["d", "content"]), Some("-# 🗑 deleted\nhej"));
        assert_eq!(d.get("s").and_then(Val::as_i64), Some(6));
        // Unknown messages are left alone.
        let (v, d, _) = dispatch(
            &p,
            &mut h,
            r#"{"op":0,"t":"MESSAGE_DELETE","d":{"id":"51","channel_id":"9"}}"#,
        );
        assert_eq!(v, Verdict::Pass);
        assert_eq!(d.str_at(&["t"]), Some("MESSAGE_DELETE"));
    }

    /// `+:emoji:` (2.4.11): the client reacts to the channel's newest message; when that is one
    /// kept after its deletion, the loader asks for the newest live one before it.
    #[test]
    fn the_newest_live_message_before_a_deleted_one_is_known() {
        let marks: Arc<Marks> = Arc::default();
        let p = MessageLogger::with_marks(marks.clone());
        let mut h = host();
        for (id, ch) in [("40", "9"), ("45", "8"), ("50", "9"), ("60", "9")] {
            dispatch(
                &p,
                &mut h,
                &format!(
                    r#"{{"op":0,"t":"MESSAGE_CREATE","d":{{"id":"{id}","channel_id":"{ch}","content":"x","author":{{"id":"2"}}}}}}"#
                ),
            );
        }
        // 60 is kept on screen after its deletion; then 50 is deleted too.
        dispatch(
            &p,
            &mut h,
            r#"{"op":0,"t":"MESSAGE_DELETE","d":{"id":"60","channel_id":"9"}}"#,
        );
        assert!(marks.is_deleted(60));
        assert_eq!(marks.newest_live_before(9, 60), Some(50));
        dispatch(
            &p,
            &mut h,
            r#"{"op":0,"t":"MESSAGE_DELETE","d":{"id":"50","channel_id":"9"}}"#,
        );
        assert_eq!(
            marks.newest_live_before(9, 60),
            Some(40),
            "both deletions skipped"
        );
        assert_eq!(marks.newest_live_before(9, 40), None);
        assert_eq!(marks.newest_live_before(7, 60), None, "an unknown channel");
    }

    /// Vencord keeps a reply's preview of a deleted message by making the client's
    /// `ReferencedMessageStore` ignore deletions. Here the client never gets the deletion of a
    /// kept message, only an update with the message itself, so the preview stays as it was.
    #[test]
    fn a_replys_preview_keeps_its_deleted_message() {
        let p = MessageLogger::new();
        let mut h = host();
        dispatch(
            &p,
            &mut h,
            r#"{"op":0,"t":"MESSAGE_CREATE","d":{"id":"52","channel_id":"9","content":"parent","author":{"id":"2"}}}"#,
        );
        dispatch(
            &p,
            &mut h,
            r#"{"op":0,"t":"MESSAGE_CREATE","d":{"id":"53","channel_id":"9","content":"reply","author":{"id":"3"},"message_reference":{"message_id":"52","channel_id":"9"}}}"#,
        );
        let (v, d, extra) = dispatch(
            &p,
            &mut h,
            r#"{"op":0,"t":"MESSAGE_DELETE","d":{"id":"52","channel_id":"9"}}"#,
        );
        assert_eq!(v, Verdict::Changed);
        assert_eq!(d.str_at(&["t"]), Some("MESSAGE_UPDATE"));
        assert_eq!(d.str_at(&["d", "id"]), Some("52"));
        assert!(
            extra.iter().all(|f| !f
                .str_at(&["t"])
                .is_some_and(|t| t.starts_with("MESSAGE_DELETE"))),
            "no deletion reaches the client"
        );
    }

    #[test]
    fn works_with_snowflake_ints_and_atoms() {
        let p = MessageLogger::new();
        let mut h = host();
        let key = |s: &str| Val::Atom(s.into());
        let msg = Val::Map(vec![
            (key("id"), Val::Int(50)),
            (key("channel_id"), Val::Int(9)),
            (key("content"), Val::Bin(b"hej".to_vec())),
            (key("author"), Val::Map(vec![(key("id"), Val::Int(2))])),
        ]);
        let frame = |t: &str, d: Val| {
            Val::Map(vec![
                (key("op"), Val::Int(0)),
                (key("t"), Val::Atom(t.into())),
                (key("d"), d),
            ])
        };
        let mut create = frame("MESSAGE_CREATE", msg);
        let mut extra = vec![];
        p.on_event(
            &mut h,
            Event::Dispatch {
                name: "MESSAGE_CREATE",
                payload: &mut create,
                extra: &mut extra,
            },
        );
        let mut del = frame(
            "MESSAGE_DELETE",
            Val::Map(vec![
                (key("id"), Val::Int(50)),
                (key("channel_id"), Val::Int(9)),
            ]),
        );
        let v = p.on_event(
            &mut h,
            Event::Dispatch {
                name: "MESSAGE_DELETE",
                payload: &mut del,
                extra: &mut extra,
            },
        );
        assert_eq!(v, Verdict::Changed);
        assert_eq!(del.get("t"), Some(&Val::Atom("MESSAGE_UPDATE".into())));
        // The content stays a binary, the way the client sent it.
        assert_eq!(
            del.at(&["d", "content"]),
            Some(&Val::Bin(
                "-# 🗑 deleted
hej"
                .as_bytes()
                .to_vec()
            ))
        );
    }

    #[test]
    fn edits_show_history_and_own_messages_are_ignored() {
        let p = MessageLogger::new();
        let mut h = host();
        dispatch(
            &p,
            &mut h,
            r#"{"op":0,"t":"MESSAGE_CREATE","d":{"id":"60","channel_id":"9","content":"v1","author":{"id":"2"}}}"#,
        );
        let (v, d, _) = dispatch(
            &p,
            &mut h,
            r#"{"op":0,"t":"MESSAGE_UPDATE","d":{"id":"60","channel_id":"9","content":"v2","author":{"id":"2"}}}"#,
        );
        assert_eq!(v, Verdict::Changed);
        assert_eq!(d.str_at(&["d", "content"]), Some("v2\n-# ✏ was: v1"));
        // Embed-only updates (no content) do not count as edits.
        let (v, _, _) = dispatch(
            &p,
            &mut h,
            r#"{"op":0,"t":"MESSAGE_UPDATE","d":{"id":"60","channel_id":"9","embeds":[]}}"#,
        );
        assert_eq!(v, Verdict::Pass);

        dispatch(
            &p,
            &mut h,
            r#"{"op":0,"t":"MESSAGE_CREATE","d":{"id":"61","channel_id":"9","content":"mine","author":{"id":"1"}}}"#,
        );
        let (v, _, _) = dispatch(
            &p,
            &mut h,
            r#"{"op":0,"t":"MESSAGE_DELETE","d":{"id":"61","channel_id":"9"}}"#,
        );
        assert_eq!(
            v,
            Verdict::Pass,
            "own deletions stay deleted with ignore_self"
        );

        h.settings.insert("ignore_self".into(), Val::Bool(false));
        dispatch(
            &p,
            &mut h,
            r#"{"op":0,"t":"MESSAGE_CREATE","d":{"id":"62","channel_id":"9","content":"mine","author":{"id":"1"}}}"#,
        );
        let (v, _, _) = dispatch(
            &p,
            &mut h,
            r#"{"op":0,"t":"MESSAGE_DELETE","d":{"id":"62","channel_id":"9"}}"#,
        );
        assert_eq!(v, Verdict::Changed);
    }

    #[test]
    fn show_edits_off_keeps_the_edit_plain_but_remembers_it() {
        let p = MessageLogger::new();
        let mut h = host();
        h.settings.insert("show_edits".into(), Val::Bool(false));
        dispatch(
            &p,
            &mut h,
            r#"{"op":0,"t":"MESSAGE_CREATE","d":{"id":"63","channel_id":"9","content":"v1","author":{"id":"2"}}}"#,
        );
        let (v, d, _) = dispatch(
            &p,
            &mut h,
            r#"{"op":0,"t":"MESSAGE_UPDATE","d":{"id":"63","channel_id":"9","content":"v2","author":{"id":"2"}}}"#,
        );
        assert_eq!(v, Verdict::Pass);
        assert_eq!(d.str_at(&["d", "content"]), Some("v2"));
        // The deletion still shows the history.
        let (_, d, _) = dispatch(
            &p,
            &mut h,
            r#"{"op":0,"t":"MESSAGE_DELETE","d":{"id":"63","channel_id":"9"}}"#,
        );
        assert_eq!(
            d.str_at(&["d", "content"]),
            Some("-# 🗑 deleted\nv2\n-# ✏ was: v1")
        );
    }

    #[test]
    fn bulk_delete_keeps_every_known_message() {
        let p = MessageLogger::new();
        let mut h = host();
        for id in ["70", "71"] {
            dispatch(
                &p,
                &mut h,
                &format!(
                    r#"{{"op":0,"t":"MESSAGE_CREATE","d":{{"id":"{id}","channel_id":"9","content":"m{id}","author":{{"id":"2"}}}}}}"#
                ),
            );
        }
        let (v, d, extra) = dispatch(
            &p,
            &mut h,
            r#"{"op":0,"t":"MESSAGE_DELETE_BULK","d":{"ids":["70","71","72"],"channel_id":"9"}}"#,
        );
        assert_eq!(v, Verdict::Changed);
        assert_eq!(d.str_at(&["t"]), Some("MESSAGE_UPDATE"));
        assert_eq!(d.str_at(&["d", "content"]), Some("-# 🗑 deleted\nm70"));
        assert_eq!(extra.len(), 2);
        assert_eq!(
            extra[0].str_at(&["d", "content"]),
            Some("-# 🗑 deleted\nm71")
        );
        assert_eq!(extra[1].str_at(&["t"]), Some("MESSAGE_DELETE_BULK"));
        assert_eq!(extra[1].at(&["d", "ids"]).unwrap().as_list().len(), 1);
    }

    #[test]
    fn learns_from_fetched_history() {
        let p = MessageLogger::new();
        let mut h = host();
        let body = j(r#"[{"id":"80","channel_id":"9","content":"old","author":{"id":"2"}}]"#);
        let mut body_mut = body;
        p.on_event(
            &mut h,
            Event::RestResponse {
                method: "GET",
                route: "/channels/9/messages",
                status: 200,
                body: &mut body_mut,
            },
        );
        let (v, _, _) = dispatch(
            &p,
            &mut h,
            r#"{"op":0,"t":"MESSAGE_DELETE","d":{"id":"80","channel_id":"9"}}"#,
        );
        assert_eq!(v, Verdict::Changed);
    }

    #[test]
    fn cache_evicts_the_least_recently_used() {
        let p = MessageLogger::new();
        let mut h = host();
        h.settings.insert("cache_size".into(), Val::Int(100));
        for id in 1000..1101 {
            dispatch(
                &p,
                &mut h,
                &format!(
                    r#"{{"op":0,"t":"MESSAGE_CREATE","d":{{"id":"{id}","channel_id":"9","content":"x","author":{{"id":"2"}}}}}}"#
                ),
            );
        }
        let del = |id: u32| {
            format!(r#"{{"op":0,"t":"MESSAGE_DELETE","d":{{"id":"{id}","channel_id":"9"}}}}"#)
        };
        let (v, _, _) = dispatch(&p, &mut h, &del(1000));
        assert_eq!(v, Verdict::Pass, "the oldest message was evicted");
        let (v, _, _) = dispatch(&p, &mut h, &del(1100));
        assert_eq!(v, Verdict::Changed);
    }

    #[test]
    fn write_log_appends_json_lines() {
        let p = MessageLogger::new();
        let mut h = host();
        h.settings.insert("write_log".into(), Val::Bool(true));
        dispatch(
            &p,
            &mut h,
            r#"{"op":0,"t":"MESSAGE_CREATE","d":{"id":"90","channel_id":"9","guild_id":"7","content":"a","author":{"id":"2","username":"bob"}}}"#,
        );
        dispatch(
            &p,
            &mut h,
            r#"{"op":0,"t":"MESSAGE_UPDATE","d":{"id":"90","channel_id":"9","guild_id":"7","content":"b","author":{"id":"2","username":"bob"}}}"#,
        );
        dispatch(
            &p,
            &mut h,
            r#"{"op":0,"t":"MESSAGE_DELETE","d":{"id":"90","channel_id":"9"}}"#,
        );
        assert_eq!(h.lines.len(), 2);
        let edit: serde_json::Value = serde_json::from_str(&h.lines[0]).unwrap();
        assert_eq!(edit["kind"], "edited");
        assert_eq!(edit["was"], "a");
        assert_eq!(edit["content"], "b");
        assert_eq!(edit["author"], "bob");
        assert_eq!(edit["guild"], "7");
        let del: serde_json::Value = serde_json::from_str(&h.lines[1]).unwrap();
        assert_eq!(del["kind"], "deleted");
        assert_eq!(del["channel"], "9");
    }

    #[test]
    fn runs_in_a_chain_with_null_host() {
        let chain = Chain::new(vec![Box::new(MessageLogger::new())]);
        let mut h = phoecord_plugin_runtime::NullHost::default();
        let mut create = j(
            r#"{"op":0,"t":"MESSAGE_CREATE","d":{"id":"5","channel_id":"9","content":"hi","author":{"id":"2"}}}"#,
        );
        let mut extra = vec![];
        let out = chain.dispatch(&mut h, "MESSAGE_CREATE", &mut create, &mut extra);
        assert_eq!(out, Outcome::Untouched);
        let mut del = j(r#"{"op":0,"t":"MESSAGE_DELETE","d":{"id":"5","channel_id":"9"}}"#);
        let out = chain.dispatch(&mut h, "MESSAGE_DELETE", &mut del, &mut extra);
        assert_eq!(out, Outcome::Changed);
        assert_eq!(del.str_at(&["d", "content"]), Some("-# 🗑 deleted\nhi"));
    }

    const CREATE: &str = r#"{"op":0,"t":"MESSAGE_CREATE","d":{"id":"95","channel_id":"9","content":"v1","author":{"id":"2"}}}"#;
    const EDIT: &str = r#"{"op":0,"t":"MESSAGE_UPDATE","d":{"id":"95","channel_id":"9","content":"v2","author":{"id":"2"}}}"#;
    const DELETE: &str = r#"{"op":0,"t":"MESSAGE_DELETE","d":{"id":"95","channel_id":"9"}}"#;

    /// Whether the message is marked deleted, and its earlier texts.
    fn summary(marks: &Marks, id: u64) -> Option<(bool, Vec<String>)> {
        let mark = marks.get(id)?;
        let texts = mark.history.into_iter().map(|v| v.content).collect();
        Some((mark.deleted, texts))
    }

    fn msg(kind: &str, d: &str) -> String {
        format!(r#"{{"op":0,"t":"{kind}","d":{d}}}"#)
    }

    #[test]
    fn a_mark_has_each_version_with_its_time_for_the_history_window() {
        let marks = Arc::new(Marks::default());
        let p = MessageLogger::with_marks(marks.clone());
        let mut h = host();
        for (kind, d) in [
            (
                "MESSAGE_CREATE",
                r#"{"id":"96","channel_id":"9","content":"v1","timestamp":"T1","author":{"id":"2"}}"#,
            ),
            // An update need not repeat the time the message was posted.
            (
                "MESSAGE_UPDATE",
                r#"{"id":"96","channel_id":"9","content":"v2","edited_timestamp":"T2","author":{"id":"2"}}"#,
            ),
            (
                "MESSAGE_UPDATE",
                r#"{"id":"96","channel_id":"9","content":"v3","edited_timestamp":"T3","author":{"id":"2"}}"#,
            ),
        ] {
            dispatch(&p, &mut h, &msg(kind, d));
        }
        let version = |content: &str, at: &str| Version {
            content: content.into(),
            at: Some(at.into()),
        };
        let mark = marks.get(96).unwrap();
        assert_eq!(mark.history, [version("v1", "T1"), version("v2", "T2")]);
        assert_eq!(mark.current, version("v3", "T3"));
        assert_eq!(
            (mark.channel_id, mark.posted_at.as_deref()),
            (9, Some("T1"))
        );
        assert!(!mark.has_unlogged_versions());
        assert_eq!(marks.in_channel(9), [96]);
        assert!(marks.in_channel(8).is_empty());
    }

    #[test]
    fn a_message_first_seen_edited_says_versions_are_missing() {
        let marks = Arc::new(Marks::default());
        let p = MessageLogger::with_marks(marks.clone());
        let mut h = host();
        let seen = r#"{"id":"96","channel_id":"9","content":"v2","timestamp":"T1","edited_timestamp":"T2","author":{"id":"2"}}"#;
        dispatch(&p, &mut h, &msg("MESSAGE_CREATE", seen));
        dispatch(
            &p,
            &mut h,
            &msg("MESSAGE_DELETE", r#"{"id":"96","channel_id":"9"}"#),
        );
        assert!(marks.get(96).unwrap().has_unlogged_versions());
    }

    const WITH_FILES: &str = r#"{"id":"97","channel_id":"9","content":"see","author":{"id":"2"},
        "attachments":[{"id":"1","filename":"a.png","url":"https://cdn/a","content_type":"image/png"},
                       {"id":"2","filename":"b.txt","url":"https://cdn/b"}]}"#;
    const ONE_FILE: &str = r#"{"id":"97","channel_id":"9","content":"see","author":{"id":"2"},
        "attachments":[{"id":"2","filename":"b.txt","url":"https://cdn/b"}]}"#;

    #[test]
    fn attachments_an_edit_takes_away_are_kept_and_the_text_is_not_touched() {
        let marks = Arc::new(Marks::default());
        let p = MessageLogger::with_marks(marks.clone());
        let mut h = host();
        dispatch(&p, &mut h, &msg("MESSAGE_CREATE", WITH_FILES));
        // A partial update says nothing about attachments.
        dispatch(
            &p,
            &mut h,
            &msg(
                "MESSAGE_UPDATE",
                r#"{"id":"97","channel_id":"9","content":"see"}"#,
            ),
        );
        assert_eq!(marks.get(97), None);
        let (verdict, _, _) = dispatch(&p, &mut h, &msg("MESSAGE_UPDATE", ONE_FILE));
        assert_eq!(verdict, Verdict::Pass);
        let mark = marks.get(97).unwrap();
        assert!(!mark.deleted && mark.history.is_empty());
        assert_eq!(
            mark.removed_attachments,
            [Attachment {
                id: 1,
                filename: "a.png".into(),
                url: "https://cdn/a".into(),
                content_type: Some("image/png".into()),
            }]
        );
        dispatch(
            &p,
            &mut h,
            &msg("MESSAGE_DELETE", r#"{"id":"97","channel_id":"9"}"#),
        );
        assert_eq!(marks.get(97).unwrap().removed_attachments.len(), 1);
    }

    #[test]
    fn removed_attachments_are_not_kept_with_the_setting_off() {
        let marks = Arc::new(Marks::default());
        let p = MessageLogger::with_marks(marks.clone());
        let mut h = host();
        h.settings
            .insert("logDeletedAttachments".into(), Val::Bool(false));
        dispatch(&p, &mut h, &msg("MESSAGE_CREATE", WITH_FILES));
        dispatch(&p, &mut h, &msg("MESSAGE_UPDATE", ONE_FILE));
        assert_eq!(marks.get(97), None);
    }

    #[test]
    fn ignored_ids_ephemeral_messages_and_log_deletes_off_stay_deleted() {
        let create =
            r#"{"id":"98","channel_id":"9","guild_id":"7","content":"x","author":{"id":"2"}}"#;
        let delete = r#"{"id":"98","channel_id":"9"}"#;
        for (key, value) in [
            ("ignoreUsers", Val::Str("5, 2".into())),
            ("ignoreChannels", Val::Str("9".into())),
            ("ignoreGuilds", Val::Str("1 7".into())),
            ("logDeletes", Val::Bool(false)),
        ] {
            let p = MessageLogger::new();
            let mut h = host();
            h.settings.insert(key.into(), value);
            dispatch(&p, &mut h, &msg("MESSAGE_CREATE", create));
            let (verdict, _, _) = dispatch(&p, &mut h, &msg("MESSAGE_DELETE", delete));
            assert_eq!(verdict, Verdict::Pass, "{key}");
        }
        let p = MessageLogger::new();
        let mut h = host();
        let own = r#"{"id":"98","channel_id":"9","content":"x","flags":64,"author":{"id":"2"}}"#;
        dispatch(&p, &mut h, &msg("MESSAGE_CREATE", own));
        let (verdict, _, _) = dispatch(&p, &mut h, &msg("MESSAGE_DELETE", delete));
        assert_eq!(verdict, Verdict::Pass, "ephemeral");
    }

    fn click(p: &MessageLogger, h: &mut TestHost, event: UiEvent<'_>) {
        assert_eq!(p.on_event(h, Event::Ui(event)), Verdict::Pass);
    }

    fn clear_message(message_id: u64) -> UiEvent<'static> {
        UiEvent::MenuAction {
            entry: MENU_CLEAR_MESSAGE,
            channel_id: 9,
            message_id,
        }
    }

    #[test]
    fn the_history_entries_are_drawn_only_on_messages_it_kept_something_of() {
        let p = MessageLogger::with_marks(shared_marks());
        let mut h = host();
        let create = r#"{"op":0,"t":"MESSAGE_CREATE","d":{"id":"7771","channel_id":"9","content":"a","author":{"id":"2"}}}"#;
        let edit = r#"{"op":0,"t":"MESSAGE_UPDATE","d":{"id":"7771","channel_id":"9","content":"b","author":{"id":"2"}}}"#;
        let shown = |entry| crate::menu_gate::applies("message_logger", entry, 7771);
        assert!(!shown(MENU_HISTORY) && !shown(MENU_CLEAR_MESSAGE));
        dispatch(&p, &mut h, create);
        assert!(
            !shown(MENU_HISTORY) && !shown(MENU_CLEAR_MESSAGE),
            "no edit yet"
        );
        dispatch(&p, &mut h, edit);
        assert!(shown(MENU_HISTORY) && shown(MENU_CLEAR_MESSAGE));
        assert!(!crate::menu_gate::applies(
            "message_logger",
            MENU_HISTORY,
            7772
        ));
    }

    #[test]
    fn the_history_window_shows_each_version_and_the_deletion() {
        let marks = Arc::new(Marks::default());
        let p = MessageLogger::with_marks(marks.clone());
        let mut h = TestHost {
            draws_modals: true,
            ..host()
        };
        let open = UiEvent::MenuAction {
            entry: MENU_HISTORY,
            channel_id: 9,
            message_id: 95,
        };
        assert!(p.wants(&EventKind::Ui {
            name: "menu_action"
        }));
        click(&p, &mut h, open);
        assert!(h.modals.is_empty());
        assert_eq!(h.notes, [crate::testutil::tr("", "history-none", &[])]);
        dispatch(&p, &mut h, CREATE);
        dispatch(&p, &mut h, EDIT);
        dispatch(&p, &mut h, DELETE);
        click(&p, &mut h, open);
        let window = &h.modals[0];
        assert_eq!(window.id, WINDOW);
        let body: Vec<String> = window
            .body
            .iter()
            .map(|item| match item {
                ModalItem::Text(t) => format!("text {t}"),
                ModalItem::Muted(t) => format!("muted {t}"),
                ModalItem::Alert(t) => format!("alert {t}"),
                other => format!("{other:?}"),
            })
            .collect();
        assert_eq!(body[0], "alert This message was deleted.");
        assert!(body.contains(&"text v1".to_string()), "{body:?}");
        assert_eq!(body.last().unwrap(), "text v2");
        assert!(body.contains(&"muted current".to_string()), "{body:?}");
        // Without modals the plugin says where the window works.
        let mut plain = host();
        dispatch(&p, &mut plain, CREATE);
        click(&p, &mut plain, open);
        assert_eq!(
            plain.notes,
            [crate::testutil::tr("", "history-no-window", &[])]
        );
    }

    #[test]
    fn a_long_history_keeps_the_newest_versions_in_one_modal() {
        let mark = Mark {
            history: (0..100)
                .map(|n| Version {
                    content: format!("v{n}"),
                    at: Some("2026-12-03T15:10:00.000+00:00".into()),
                })
                .collect(),
            current: Version {
                content: "now".into(),
                at: None,
            },
            ..Mark::default()
        };
        let modal = history_window(&host(), &mark);
        assert_eq!(modal.check(), Ok(()));
        assert!(modal.body.len() <= MAX_PARTS);
        assert_eq!(modal.body.last(), Some(&ModalItem::Text("now".into())));
        assert!(
            modal
                .body
                .contains(&ModalItem::Muted("2026-12-03 15:10".into()))
        );
    }

    #[test]
    fn clearing_a_deleted_message_takes_it_off_the_screen() {
        let marks = Arc::new(Marks::default());
        let p = MessageLogger::with_marks(marks.clone());
        let mut h = host();
        dispatch(&p, &mut h, CREATE);
        dispatch(&p, &mut h, DELETE);
        click(&p, &mut h, clear_message(95));
        assert_eq!(marks.get(95), None);
        let [sent] = &h.local[..] else {
            panic!("one local event: {:?}", h.local);
        };
        assert_eq!(sent.str_at(&["t"]), Some("MESSAGE_DELETE"));
        assert_eq!(sent.str_at(&["d", "id"]), Some("95"));
        assert_eq!(sent.str_at(&["d", "channel_id"]), Some("9"));
        // Nothing marked: nothing happens.
        click(&p, &mut h, clear_message(95));
        assert_eq!(h.local.len(), 1);
    }

    #[test]
    fn clearing_a_channel_forgets_edit_history_and_restores_marked_text() {
        for in_rows in [false, true] {
            let marks = Arc::new(Marks::default());
            if in_rows {
                marks.show_in_rows();
            }
            let p = MessageLogger::with_marks(marks.clone());
            let mut h = host();
            dispatch(&p, &mut h, CREATE);
            dispatch(&p, &mut h, EDIT);
            let all = UiEvent::ChannelMenuAction {
                entry: MENU_CLEAR_CHANNEL,
                channel_id: 9,
                guild_id: None,
            };
            click(&p, &mut h, all);
            assert_eq!(marks.get(95), None);
            if in_rows {
                assert!(h.local.is_empty(), "the text was never changed");
            } else {
                assert_eq!(h.local[0].str_at(&["t"]), Some("MESSAGE_UPDATE"));
                assert_eq!(h.local[0].str_at(&["d", "content"]), Some("v2"));
            }
            // The history does not come back with the next deletion.
            dispatch(&p, &mut h, DELETE);
            assert_eq!(summary(&marks, 95), Some((true, Vec::new())));
        }
    }

    #[test]
    fn edits_and_deletions_are_marked_for_the_ui() {
        let marks = Arc::new(Marks::default());
        let p = MessageLogger::with_marks(marks.clone());
        let mut h = host();
        dispatch(&p, &mut h, CREATE);
        assert_eq!(marks.get(95), None, "nothing happened to it yet");
        dispatch(&p, &mut h, EDIT);
        assert_eq!(summary(&marks, 95), Some((false, vec!["v1".into()])));
        // The mark outlives the cache entry, which a deletion removes.
        dispatch(&p, &mut h, DELETE);
        assert_eq!(summary(&marks, 95), Some((true, vec!["v1".into()])));
    }

    #[test]
    fn with_the_rows_marked_the_messages_text_is_left_alone() {
        let marks = Arc::new(Marks::default());
        marks.show_in_rows();
        let p = MessageLogger::with_marks(marks.clone());
        let mut h = host();
        dispatch(&p, &mut h, CREATE);
        let (verdict, payload, _) = dispatch(&p, &mut h, EDIT);
        assert_eq!((verdict, payload), (Verdict::Pass, j(EDIT)));
        // The deletion still becomes an update, so the message stays on screen, as it was.
        let (verdict, payload, _) = dispatch(&p, &mut h, DELETE);
        assert_eq!(verdict, Verdict::Changed);
        assert_eq!(payload.str_at(&["t"]), Some("MESSAGE_UPDATE"));
        assert_eq!(payload.at(&["d"]), j(EDIT).at(&["d"]));
        assert_eq!(summary(&marks, 95), Some((true, vec!["v1".into()])));
    }

    #[test]
    fn what_the_plugin_does_not_show_is_not_marked() {
        let marks = Arc::new(Marks::default());
        let p = MessageLogger::with_marks(marks.clone());
        let mut h = host();
        h.settings.insert("show_edits".into(), Val::Bool(false));
        dispatch(&p, &mut h, CREATE);
        dispatch(&p, &mut h, EDIT);
        assert_eq!(marks.get(95), None, "edits are not shown");
        h.me = Some(2);
        dispatch(&p, &mut h, DELETE);
        assert_eq!(marks.get(95), None, "your own deletion with ignore_self");
    }

    #[test]
    fn marks_forget_the_message_they_have_not_heard_of_for_longest() {
        let marks = Marks::default();
        let gone = || Mark {
            deleted: true,
            ..Mark::default()
        };
        marks.set(1, gone(), 2);
        marks.set(2, gone(), 2);
        marks.set(1, gone(), 2);
        marks.set(3, gone(), 2);
        assert_eq!(marks.get(2), None);
        assert!(marks.get(1).is_some() && marks.get(3).is_some());
    }

    #[test]
    fn timestamps_are_rfc3339() {
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339(1_700_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(rfc3339(1_709_164_800), "2024-02-29T00:00:00Z");
    }
}
