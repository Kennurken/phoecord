use super::*;
use phoecord_plugin_runtime::{Chain, Outcome};

/// A host with settings, an own user id, a kv store, timers and a captured log file.
#[derive(Default)]
struct TestHost {
    settings: HashMap<String, Val>,
    kv: HashMap<String, Val>,
    me: Option<u64>,
    lines: Vec<String>,
    /// What was shown to the client alone.
    local: Vec<Val>,
    draws_modals: bool,
    modals: Vec<Modal>,
    notes: Vec<String>,
    logs: Vec<String>,
    timers: Vec<String>,
    query: Option<String>,
    guilds: HashMap<u64, u64>,
}

impl Host for TestHost {
    fn setting(&self, key: &str) -> Option<Val> {
        self.settings.get(key).cloned()
    }
    fn kv_get(&self, key: &str) -> Option<Val> {
        self.kv.get(key).cloned().filter(|v| *v != Val::Null)
    }
    fn kv_set(&mut self, key: &str, value: Val) {
        self.kv.insert(key.into(), value);
    }
    fn self_id(&self) -> Option<u64> {
        self.me
    }
    fn notify(&mut self, _: &str, body: &str) {
        self.notes.push(body.into());
    }
    fn log(&mut self, m: &str) {
        self.logs.push(m.to_string());
    }
    fn request_query(&self) -> Option<String> {
        self.query.clone()
    }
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
    fn schedule(&mut self, _: u64, tag: &str) -> Result<(), String> {
        self.timers.push(tag.into());
        Ok(())
    }
    fn t(&self, key: &str, args: &[(&str, &str)]) -> String {
        crate::testutil::tr("", key, args)
    }
    fn guild_emojis(&self, _: u64) -> Vec<u64> {
        Vec::new()
    }
    fn channel_guild(&self, channel: u64) -> Option<u64> {
        self.guilds.get(&channel).copied()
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

fn create(p: &MessageLogger, h: &mut TestHost, id: u64, channel: u64, author: u64, content: &str) {
    dispatch(
        p,
        h,
        &format!(
            r#"{{"op":0,"t":"MESSAGE_CREATE","d":{{"id":"{id}","channel_id":"{channel}","content":"{content}","timestamp":"2026-12-13T10:00:00+00:00","author":{{"id":"{author}"}}}}}}"#
        ),
    );
}

fn delete(p: &MessageLogger, h: &mut TestHost, id: u64, channel: u64) -> (Verdict, Val) {
    let (v, d, _) = dispatch(
        p,
        h,
        &format!(
            r#"{{"op":0,"s":6,"t":"MESSAGE_DELETE","d":{{"id":"{id}","channel_id":"{channel}"}}}}"#
        ),
    );
    (v, d)
}

fn edit(
    p: &MessageLogger,
    h: &mut TestHost,
    id: u64,
    channel: u64,
    content: &str,
) -> (Verdict, Val) {
    let (v, d, _) = dispatch(
        p,
        h,
        &format!(
            r#"{{"op":0,"t":"MESSAGE_UPDATE","d":{{"id":"{id}","channel_id":"{channel}","content":"{content}","edited_timestamp":"2026-12-13T10:05:00+00:00"}}}}"#
        ),
    );
    (v, d)
}

/// A plugin whose marks a row in the same process draws.
fn in_rows() -> (MessageLogger, Arc<Marks>) {
    let marks: Arc<Marks> = Arc::default();
    marks.show_in_rows();
    (MessageLogger::with_marks(marks.clone()), marks)
}

fn text_mode() -> (MessageLogger, Arc<Marks>) {
    let marks: Arc<Marks> = Arc::default();
    (MessageLogger::with_marks(marks.clone()), marks)
}

#[test]
fn matching_rules() {
    assert!(wants_dispatch("MESSAGE_DELETE"));
    assert!(wants_dispatch("MESSAGE_DELETE_BULK"));
    assert!(wants_dispatch(TIMER_EVENT));
    assert!(!wants_dispatch("TYPING_START"));
    assert!(wants_history("GET", "/channels/9/messages"));
    assert!(!wants_history("POST", "/channels/9/messages"));
    assert!(!wants_history("GET", "/channels/9/pins"));
    let p = MessageLogger::new();
    assert!(p.wants(&EventKind::Dispatch {
        name: "MESSAGE_CREATE"
    }));
    assert!(p.wants(&EventKind::Ui {
        name: "modal_action"
    }));
    assert!(!p.wants(&EventKind::Send { op: 3 }));
    let menu: Vec<&str> = p.manifest().menu.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(menu, [MENU_REMOVE_DELETED, MENU_CLEAR_LOGS]);
}

/// Sunbird drops the deletion of a kept message: where the row draws it, the client never hears
/// of it and the mark says when.
#[test]
fn a_deletion_is_dropped_where_the_row_draws_it() {
    let (p, marks) = in_rows();
    let mut h = host();
    create(&p, &mut h, 50, 9, 2, "hej");
    let (v, _) = delete(&p, &mut h, 50, 9);
    assert_eq!(v, Verdict::Drop);
    let mark = marks.get(50).unwrap();
    assert!(mark.deleted && mark.deleted_at.is_some());
    assert_eq!(mark.current.content, "hej");
    assert_eq!(marks.deleted_ids(), vec![50]);
    // An unknown message is left alone.
    let (v, d) = delete(&p, &mut h, 51, 9);
    assert_eq!(v, Verdict::Pass);
    assert_eq!(d.str_at(&["t"]), Some("MESSAGE_DELETE"));
    assert!(
        h.logs
            .iter()
            .any(|l| l.contains("51") && l.contains("not seen"))
    );
}

/// On the proxy nothing draws the row: the deletion becomes an update whose text carries
/// Sunbird's "Deleted · time" line, as Discord markup.
#[test]
fn through_the_proxy_the_deletion_is_written_under_the_text() {
    let (p, marks) = text_mode();
    let mut h = host();
    create(&p, &mut h, 50, 9, 2, "hej");
    let (v, d) = delete(&p, &mut h, 50, 9);
    assert_eq!(v, Verdict::Changed);
    assert_eq!(d.str_at(&["t"]), Some("MESSAGE_UPDATE"));
    assert_eq!(d.get("s").and_then(Val::as_i64), Some(6));
    let content = d.str_at(&["d", "content"]).unwrap();
    let at = marks.get(50).unwrap().deleted_at.unwrap() / 1000;
    assert_eq!(content, format!("hej\n-# Deleted · <t:{at}:t>"));
}

#[test]
fn edits_keep_each_earlier_text_with_its_time() {
    let (p, marks) = in_rows();
    let mut h = host();
    create(&p, &mut h, 60, 9, 2, "one");
    let (v, d) = edit(&p, &mut h, 60, 9, "two");
    assert_eq!(v, Verdict::Pass, "the row draws it: the text is left alone");
    assert_eq!(d.str_at(&["d", "content"]), Some("two"));
    edit(&p, &mut h, 60, 9, "three");
    let mark = marks.get(60).unwrap();
    assert!(!mark.deleted);
    let texts: Vec<&str> = mark.changes.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(texts, ["one", "two"]);
    assert!(mark.changes.iter().all(|c| c.at > 0 && !c.removed));
    assert_eq!(mark.current.content, "three");
    // Deleted afterwards: the history stays with it.
    delete(&p, &mut h, 60, 9);
    let mark = marks.get(60).unwrap();
    assert!(mark.deleted);
    assert_eq!(mark.changes.len(), 2);
}

#[test]
fn through_the_proxy_the_history_is_written_under_the_text() {
    let (p, marks) = text_mode();
    let mut h = host();
    create(&p, &mut h, 60, 9, 2, "one");
    let (v, d) = edit(&p, &mut h, 60, 9, "two");
    assert_eq!(v, Verdict::Changed);
    let at = marks.get(60).unwrap().changes[0].at / 1000;
    assert_eq!(
        d.str_at(&["d", "content"]),
        Some(format!("two\n-# one · edited <t:{at}:t>").as_str())
    );
    // An embed update with the same text keeps the history lines.
    let (v, d, _) = dispatch(
        &p,
        &mut h,
        r#"{"op":0,"t":"MESSAGE_UPDATE","d":{"id":"60","channel_id":"9","content":"two","embeds":[]}}"#,
    );
    assert_eq!(v, Verdict::Changed);
    assert!(
        d.str_at(&["d", "content"])
            .unwrap()
            .contains("one · edited")
    );
    // keepEdits off: nothing is written, though the history is still kept.
    h.settings.insert("keepEdits".into(), Val::Bool(false));
    let (v, d) = edit(&p, &mut h, 60, 9, "three");
    assert_eq!(v, Verdict::Pass);
    assert_eq!(d.str_at(&["d", "content"]), Some("three"));
    assert!(marks.get(60).is_none());
    h.settings.insert("keepEdits".into(), Val::Bool(true));
    edit(&p, &mut h, 60, 9, "four");
    assert_eq!(marks.get(60).unwrap().changes.len(), 3);
}

#[test]
fn an_attachment_an_edit_takes_off_stays_on_the_message() {
    let (p, marks) = in_rows();
    let mut h = host();
    dispatch(
        &p,
        &mut h,
        r#"{"op":0,"t":"MESSAGE_CREATE","d":{"id":"70","channel_id":"9","content":"pics","author":{"id":"2"},"attachments":[{"id":"1","filename":"a.png","url":"https://cdn/a.png"},{"id":"2","filename":"b.png","url":"https://cdn/b.png"}]}}"#,
    );
    let (v, d, _) = dispatch(
        &p,
        &mut h,
        r#"{"op":0,"t":"MESSAGE_UPDATE","d":{"id":"70","channel_id":"9","content":"pics","attachments":[{"id":"2","filename":"b.png","url":"https://cdn/b.png"}]}}"#,
    );
    assert_eq!(v, Verdict::Changed);
    let kept: Vec<&str> = d
        .at(&["d", "attachments"])
        .unwrap()
        .as_list()
        .iter()
        .filter_map(|a| a.str_at(&["filename"]))
        .collect();
    assert_eq!(kept, ["b.png", "a.png"]);
    let mark = marks.get(70).unwrap();
    assert_eq!(mark.changes.len(), 1);
    assert!(mark.changes[0].removed);
    assert_eq!(mark.changes[0].text, "a.png");
    assert_eq!(mark.removed_attachments[0].filename, "a.png");

    // keepAttachments off: the update goes through as it is.
    h.settings
        .insert("keepAttachments".into(), Val::Bool(false));
    let (v, d, _) = dispatch(
        &p,
        &mut h,
        r#"{"op":0,"t":"MESSAGE_UPDATE","d":{"id":"70","channel_id":"9","content":"pics","attachments":[]}}"#,
    );
    assert_eq!(v, Verdict::Pass);
    assert!(d.at(&["d", "attachments"]).unwrap().as_list().is_empty());
}

#[test]
fn bots_are_ignored_by_default_as_in_sunbird() {
    let (p, marks) = in_rows();
    let mut h = host();
    dispatch(
        &p,
        &mut h,
        r#"{"op":0,"t":"MESSAGE_CREATE","d":{"id":"80","channel_id":"9","content":"beep","author":{"id":"5","bot":true}}}"#,
    );
    assert_eq!(delete(&p, &mut h, 80, 9).0, Verdict::Pass);
    assert!(marks.get(80).is_none());
    // The earlier key still works.
    h.settings.insert("ignore_bots".into(), Val::Bool(false));
    dispatch(
        &p,
        &mut h,
        r#"{"op":0,"t":"MESSAGE_CREATE","d":{"id":"81","channel_id":"9","content":"beep","author":{"id":"5","bot":true}}}"#,
    );
    assert_eq!(delete(&p, &mut h, 81, 9).0, Verdict::Drop);
}

/// Owner: your own deletions are kept, and `ignoreSelf` switches that off.
#[test]
fn own_deletions_are_kept_unless_ignore_self() {
    let (p, marks) = in_rows();
    let mut h = host();
    create(&p, &mut h, 90, 9, 1, "mine");
    assert_eq!(delete(&p, &mut h, 90, 9).0, Verdict::Drop);
    assert!(marks.is_deleted(90));
    // Turning it on hides what is kept, as Sunbird re-checks each render.
    h.settings.insert("ignoreSelf".into(), Val::Bool(true));
    create(&p, &mut h, 91, 9, 1, "mine too");
    assert_eq!(delete(&p, &mut h, 91, 9).0, Verdict::Pass);
    assert!(marks.get(90).is_none(), "hidden by the setting");
    // The earlier PhoeCord key is read when Sunbird's is not set.
    h.settings.remove("ignoreSelf");
    h.settings.insert("ignore_self".into(), Val::Bool(true));
    create(&p, &mut h, 92, 9, 1, "x");
    assert_eq!(delete(&p, &mut h, 92, 9).0, Verdict::Pass);
    h.settings.insert("ignoreSelf".into(), Val::Bool(false));
    create(&p, &mut h, 93, 9, 1, "x");
    assert_eq!(delete(&p, &mut h, 93, 9).0, Verdict::Drop);
    assert!(marks.get(90).is_some(), "shown again");
}

#[test]
fn ignore_lists_and_ephemeral_messages() {
    let (p, marks) = in_rows();
    let mut h = host();
    h.guilds.insert(9, 300);
    h.settings
        .insert("ignoreGuilds".into(), Val::Str("300".into()));
    create(&p, &mut h, 100, 9, 2, "in a server");
    assert_eq!(
        delete(&p, &mut h, 100, 9).0,
        Verdict::Pass,
        "guild of the channel"
    );
    h.settings.remove("ignoreGuilds");
    h.settings
        .insert("ignoreUsers".into(), Val::Str("4, 5".into()));
    create(&p, &mut h, 101, 8, 5, "x");
    assert_eq!(delete(&p, &mut h, 101, 8).0, Verdict::Pass);
    h.settings
        .insert("ignoreChannels".into(), Val::Str("7".into()));
    create(&p, &mut h, 102, 7, 2, "x");
    assert_eq!(delete(&p, &mut h, 102, 7).0, Verdict::Pass);
    dispatch(
        &p,
        &mut h,
        r#"{"op":0,"t":"MESSAGE_CREATE","d":{"id":"103","channel_id":"8","content":"only you","flags":64,"author":{"id":"2"}}}"#,
    );
    assert_eq!(delete(&p, &mut h, 103, 8).0, Verdict::Pass);
    h.settings.insert("keepDeleted".into(), Val::Bool(false));
    create(&p, &mut h, 104, 8, 2, "x");
    assert_eq!(delete(&p, &mut h, 104, 8).0, Verdict::Pass);
    // Vencord's key, read when Sunbird's is not set.
    h.settings.remove("keepDeleted");
    h.settings.insert("logDeletes".into(), Val::Bool(false));
    create(&p, &mut h, 105, 8, 2, "x");
    assert_eq!(delete(&p, &mut h, 105, 8).0, Verdict::Pass);
    assert!(marks.ids().is_empty());
    assert!(h.logs.iter().any(|l| l.contains("ignoreGuilds")));
}

#[test]
fn a_bulk_deletion_keeps_what_it_knows() {
    let (p, marks) = in_rows();
    let mut h = host();
    create(&p, &mut h, 110, 9, 2, "a");
    create(&p, &mut h, 111, 9, 2, "b");
    let (v, d, _) = dispatch(
        &p,
        &mut h,
        r#"{"op":0,"t":"MESSAGE_DELETE_BULK","d":{"ids":["110","111","112"],"channel_id":"9"}}"#,
    );
    assert_eq!(v, Verdict::Changed);
    let left: Vec<u64> = d
        .at(&["d", "ids"])
        .unwrap()
        .as_list()
        .iter()
        .filter_map(Val::snowflake)
        .collect();
    assert_eq!(left, [112]);
    assert!(marks.is_deleted(110) && marks.is_deleted(111));
    create(&p, &mut h, 113, 9, 2, "c");
    let (v, _, _) = dispatch(
        &p,
        &mut h,
        r#"{"op":0,"t":"MESSAGE_DELETE_BULK","d":{"ids":["113"],"channel_id":"9"}}"#,
    );
    assert_eq!(v, Verdict::Drop);
}

#[test]
fn through_the_proxy_a_bulk_deletion_becomes_updates() {
    let (p, _) = text_mode();
    let mut h = host();
    create(&p, &mut h, 110, 9, 2, "a");
    create(&p, &mut h, 111, 9, 2, "b");
    let (v, d, extra) = dispatch(
        &p,
        &mut h,
        r#"{"op":0,"t":"MESSAGE_DELETE_BULK","d":{"ids":["110","111","112"],"channel_id":"9"}}"#,
    );
    assert_eq!(v, Verdict::Changed);
    assert_eq!(d.str_at(&["t"]), Some("MESSAGE_UPDATE"));
    assert_eq!(extra.len(), 2);
    assert_eq!(extra[1].str_at(&["t"]), Some("MESSAGE_DELETE_BULK"));
}

/// Phoenix takes your own deleted message off the screen before Discord confirms: it comes back
/// as a new one, quietly, if it is the channel's newest (Sunbird's `Restore`).
#[test]
fn a_message_the_client_removed_itself_comes_back() {
    for rows in [true, false] {
        let (p, _) = if rows { in_rows() } else { text_mode() };
        let mut h = host();
        dispatch(
            &p,
            &mut h,
            r#"{"op":0,"t":"MESSAGE_CREATE","d":{"id":"120","channel_id":"9","content":"hi <@3>","author":{"id":"1"},"mentions":[{"id":"3"}]}}"#,
        );
        dispatch(
            &p,
            &mut h,
            &format!(
                r#"{{"op":0,"t":"{LOCAL_DELETE_EVENT}","d":{{"id":"120","channel_id":"9"}}}}"#
            ),
        );
        let (v, d) = delete(&p, &mut h, 120, 9);
        assert_eq!(v, Verdict::Changed);
        assert_eq!(d.str_at(&["t"]), Some("MESSAGE_CREATE"));
        let flags = d.at(&["d", "flags"]).and_then(Val::as_i64).unwrap();
        assert_ne!(flags & SUPPRESS_NOTIFICATIONS, 0);
        assert!(d.at(&["d", "mentions"]).unwrap().as_list().is_empty());
        assert!(d.at(&["d", "content"]).is_some());
    }
    // An older message is not added back live.
    let (p, _) = in_rows();
    let mut h = host();
    create(&p, &mut h, 130, 9, 1, "old");
    create(&p, &mut h, 131, 9, 2, "newer");
    dispatch(
        &p,
        &mut h,
        &format!(r#"{{"op":0,"t":"{LOCAL_DELETE_EVENT}","d":{{"id":"130","channel_id":"9"}}}}"#),
    );
    assert_eq!(delete(&p, &mut h, 130, 9).0, Verdict::Drop);
}

fn history(p: &MessageLogger, h: &mut TestHost, channel: u32, page: &str) -> (Verdict, Val) {
    let route = format!("/channels/{channel}/messages");
    let mut body = j(page);
    let v = p.on_event(
        h,
        Event::RestResponse {
            method: "GET",
            route: &route,
            status: 200,
            body: &mut body,
        },
    );
    (v, body)
}

#[test]
fn a_deleted_message_goes_back_into_the_history_the_client_loads() {
    let (p, _) = in_rows();
    let mut h = host();
    create(&p, &mut h, 140, 9, 2, "gone");
    delete(&p, &mut h, 140, 9);
    h.query = Some("limit=50".into());
    let (v, body) = history(
        &p,
        &mut h,
        9,
        r#"[{"id":"150","channel_id":"9","content":"new","author":{"id":"2"}},{"id":"130","channel_id":"9","content":"old","author":{"id":"2"}}]"#,
    );
    assert_eq!(v, Verdict::Changed);
    let ids: Vec<u64> = body
        .as_list()
        .iter()
        .filter_map(|m| m.id_at(&["id"]))
        .collect();
    assert_eq!(ids, [150, 140, 130]);
    // A page before it leaves it out.
    h.query = Some("before=130&limit=50".into());
    let (v, _) = history(
        &p,
        &mut h,
        9,
        r#"[{"id":"120","channel_id":"9","content":"x","author":{"id":"2"}}]"#,
    );
    assert_eq!(v, Verdict::Pass);
}

fn timer(p: &MessageLogger, h: &mut TestHost) {
    dispatch(
        p,
        h,
        &format!(r#"{{"op":0,"t":"{TIMER_EVENT}","d":{{"tag":"{SAVE_TAG}"}}}}"#),
    );
}

#[test]
fn kept_history_survives_a_restart_per_account() {
    let (p, _) = in_rows();
    let mut h = host();
    h.settings
        .insert("keepAcrossRestarts".into(), Val::Bool(true));
    create(&p, &mut h, 160, 9, 2, "first");
    edit(&p, &mut h, 160, 9, "second");
    create(&p, &mut h, 161, 9, 2, "bye");
    delete(&p, &mut h, 161, 9);
    assert_eq!(h.timers, [SAVE_TAG], "one save for the burst");
    timer(&p, &mut h);
    let saved = h.kv_get("history:1").unwrap();
    assert_eq!(saved.as_list().len(), 2);

    // A new run: the account's history comes back on its first event.
    let (p2, marks2) = in_rows();
    create(&p2, &mut h, 170, 9, 2, "x");
    assert!(marks2.is_deleted(161));
    assert_eq!(marks2.get(160).unwrap().changes[0].text, "first");
    // Another account has none of it.
    let (p3, marks3) = in_rows();
    let mut other = host();
    other.me = Some(77);
    other.kv = h.kv.clone();
    other
        .settings
        .insert("keepAcrossRestarts".into(), Val::Bool(true));
    create(&p3, &mut other, 171, 9, 2, "x");
    assert!(marks3.get(161).is_none());
    // An account switch reads the next one's history.
    other.me = Some(1);
    create(&p3, &mut other, 172, 9, 2, "x");
    assert!(marks3.is_deleted(161));
}

#[test]
fn saved_history_older_than_days_to_keep_is_not_read_and_off_erases_it() {
    let mut h = host();
    h.settings
        .insert("keepAcrossRestarts".into(), Val::Bool(true));
    h.settings.insert("daysToKeep".into(), Val::Int(1));
    let old = now_ms() - 3 * DAY_MS;
    h.kv.insert(
        "history:1".into(),
        j(&format!(
            r#"[{{"id":"180","msg":{{"id":"180","channel_id":"9","content":"old","author":{{"id":"2"}}}},"changes":[],"deleted_at":{old}}},{{"id":"181","msg":{{"id":"181","channel_id":"9","content":"new","author":{{"id":"2"}}}},"changes":[],"deleted_at":{}}}]"#,
            now_ms()
        )),
    );
    h.kv.insert("history_accounts".into(), j(r#"["1"]"#));
    let (p, marks) = in_rows();
    create(&p, &mut h, 190, 9, 2, "x");
    assert!(marks.get(180).is_none());
    assert!(marks.is_deleted(181));
    // keepAcrossRestarts off: what was saved is erased.
    h.settings.remove("keepAcrossRestarts");
    create(&p, &mut h, 191, 9, 2, "x");
    assert!(h.kv_get("history:1").is_none());
    // A new run with it off erases too.
    h.kv.insert("history:1".into(), j("[]"));
    let (p2, _) = in_rows();
    create(&p2, &mut h, 192, 9, 2, "x");
    assert!(h.kv_get("history:1").is_none());
}

fn menu(p: &MessageLogger, h: &mut TestHost, entry: &str, message_id: u64) {
    p.on_event(
        h,
        Event::Ui(UiEvent::MenuAction {
            entry,
            channel_id: 9,
            message_id,
        }),
    );
}

#[test]
fn remove_deleted_message_takes_it_off_the_screen() {
    let (p, marks) = in_rows();
    let mut h = host();
    create(&p, &mut h, 200, 9, 2, "x");
    delete(&p, &mut h, 200, 9);
    menu(&p, &mut h, MENU_REMOVE_DELETED, 200);
    assert!(marks.get(200).is_none());
    let gone = h.local.last().unwrap();
    assert_eq!(gone.str_at(&["t"]), Some("MESSAGE_DELETE"));
    assert_eq!(gone.id_at(&["d", "id"]), Some(200));
    assert_eq!(gone.id_at(&["d", "channel_id"]), Some(9));
    // On a message that is not deleted it does nothing.
    create(&p, &mut h, 201, 9, 2, "a");
    edit(&p, &mut h, 201, 9, "b");
    let before = h.local.len();
    menu(&p, &mut h, MENU_REMOVE_DELETED, 201);
    assert_eq!(h.local.len(), before);
    assert!(marks.get(201).is_some());
}

#[test]
fn clear_message_logs_asks_first_and_forgets_everything() {
    let (p, marks) = in_rows();
    let mut h = host();
    h.draws_modals = true;
    h.settings
        .insert("keepAcrossRestarts".into(), Val::Bool(true));
    create(&p, &mut h, 210, 9, 2, "x");
    delete(&p, &mut h, 210, 9);
    create(&p, &mut h, 211, 9, 2, "a");
    edit(&p, &mut h, 211, 9, "b");
    timer(&p, &mut h);
    assert!(h.kv_get("history:1").is_some());
    menu(&p, &mut h, MENU_CLEAR_LOGS, 211);
    assert_eq!(h.modals.len(), 1);
    assert_eq!(h.modals[0].id, CONFIRM);
    assert_eq!(marks.ids().len(), 2, "nothing goes before the answer");
    p.on_event(
        &mut h,
        Event::Ui(UiEvent::ModalAction {
            modal: CONFIRM,
            action: CONFIRM_CLEAR,
        }),
    );
    assert!(marks.ids().is_empty());
    assert!(h.kv_get("history:1").is_none());
    assert!(
        h.local
            .iter()
            .any(|f| f.str_at(&["t"]) == Some("MESSAGE_DELETE")
                && f.id_at(&["d", "id"]) == Some(210))
    );
    // Without a window to ask in, the entry clears at once.
    let (p, marks) = in_rows();
    let mut h = host();
    create(&p, &mut h, 220, 9, 2, "x");
    delete(&p, &mut h, 220, 9);
    menu(&p, &mut h, MENU_CLEAR_LOGS, 220);
    assert!(marks.ids().is_empty());
    assert_eq!(h.notes.len(), 1);
}

#[test]
fn the_menu_gate_tells_deleted_from_logged() {
    let (p, marks) = in_rows();
    let mut h = host();
    create(&p, &mut h, 230, 9, 2, "a");
    edit(&p, &mut h, 230, 9, "b");
    create(&p, &mut h, 231, 9, 2, "x");
    delete(&p, &mut h, 231, 9);
    assert_eq!(marks.deleted_ids(), [231]);
    let mut ids = marks.ids();
    ids.sort_unstable();
    assert_eq!(ids, [230, 231]);
}

/// `+:emoji:` (2.4.11): the client reacts to the channel's newest message; when that is one
/// kept after its deletion, the loader asks for the newest live one before it.
#[test]
fn the_newest_live_message_before_a_deleted_one_is_known() {
    let (p, marks) = in_rows();
    let mut h = host();
    for (id, ch) in [(40, 9), (45, 8), (50, 9), (60, 9)] {
        create(&p, &mut h, id, ch, 2, "x");
    }
    delete(&p, &mut h, 60, 9);
    assert_eq!(marks.newest_live_before(9, 60), Some(50));
    delete(&p, &mut h, 50, 9);
    assert_eq!(marks.newest_live_before(9, 60), Some(40));
    assert_eq!(marks.newest_live_before(9, 40), None);
}

#[test]
fn write_log_appends_json_lines() {
    let (p, _) = in_rows();
    let mut h = host();
    h.settings.insert("write_log".into(), Val::Bool(true));
    create(&p, &mut h, 240, 9, 2, "a");
    edit(&p, &mut h, 240, 9, "b");
    delete(&p, &mut h, 240, 9);
    assert_eq!(h.lines.len(), 2);
    let edited: serde_json::Value = serde_json::from_str(&h.lines[0]).unwrap();
    assert_eq!(edited["kind"], "edited");
    assert_eq!(edited["was"], "a");
    let deleted: serde_json::Value = serde_json::from_str(&h.lines[1]).unwrap();
    assert_eq!(deleted["kind"], "deleted");
    assert_eq!(deleted["content"], "b");
}

#[test]
fn the_markup_follows_sunbird() {
    let h = host();
    let lines = history_markup(
        &h,
        &[
            Change {
                text: "old".into(),
                removed: false,
                at: 60_000,
            },
            Change {
                text: "a_b.png".into(),
                removed: true,
                at: 120_000,
            },
            Change {
                text: " ".into(),
                removed: false,
                at: 180_000,
            },
            Change {
                text: "```\ncode\n```".into(),
                removed: false,
                at: 240_000,
            },
        ],
    );
    assert_eq!(
        lines,
        "-# old · edited <t:60:t>\n-# Removed a\\_b.png · <t:120:t>\n-# (empty) · edited <t:180:t>\n```\ncode\n```\nedited <t:240:t>"
    );
    assert_eq!(
        crate::testutil::tr("ru", "note-deleted", &[("time", "<t:1:t>")]),
        "Удалено · <t:1:t>"
    );
}

#[test]
fn settings_read_sunbirds_keys_then_the_earlier_ones() {
    let mut h = host();
    let s = Settings::read(&h);
    assert!(s.keep_deleted && s.keep_edits && s.keep_attachments && s.ignore_bots);
    assert!(!s.ignore_self && !s.keep_across_restarts);
    assert_eq!(s.days_to_keep, 30);
    h.settings.insert("show_edits".into(), Val::Bool(false));
    h.settings
        .insert("logDeletedAttachments".into(), Val::Bool(false));
    h.settings.insert("daysToKeep".into(), Val::Float(2.7));
    let s = Settings::read(&h);
    assert!(!s.keep_edits && !s.keep_attachments);
    assert_eq!(s.days_to_keep, 2);
    h.settings.insert("keepEdits".into(), Val::Bool(true));
    assert!(Settings::read(&h).keep_edits);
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
    assert!(
        del.str_at(&["d", "content"])
            .unwrap()
            .starts_with("hi\n-# ")
    );
}

/// On the proxy a loader subscribed to the marks draws the rows: while it is there deletions are
/// dropped, and once it goes the text carries the lines again.
#[test]
fn a_subscribed_loader_takes_the_rows_and_its_leaving_gives_them_back() {
    let (p, marks) = text_mode();
    let mut h = host();
    marks.show_in_rows();
    create(&p, &mut h, 300, 9, 2, "x");
    assert_eq!(delete(&p, &mut h, 300, 9).0, Verdict::Drop);
    let all = marks.all();
    assert_eq!(all.len(), 1);
    assert!(all[0].0 == 300 && all[0].1.deleted);
    marks.rows_gone();
    marks.rows_gone();
    create(&p, &mut h, 301, 9, 2, "y");
    let (v, d) = delete(&p, &mut h, 301, 9);
    assert_eq!(v, Verdict::Changed);
    assert!(d.str_at(&["d", "content"]).unwrap().contains("Deleted"));
}

/// Sunbird's `fill`: a message deleted before PhoeCord saw it is read from Phoenix's own cache.
#[test]
fn a_message_phoenix_drew_from_its_cache_is_kept_too() {
    #[derive(Default)]
    struct Store(TestHost);
    impl Host for Store {
        fn setting(&self, key: &str) -> Option<Val> {
            self.0.setting(key)
        }
        fn kv_get(&self, key: &str) -> Option<Val> {
            self.0.kv_get(key)
        }
        fn kv_set(&mut self, key: &str, value: Val) {
            self.0.kv_set(key, value);
        }
        fn self_id(&self) -> Option<u64> {
            self.0.self_id()
        }
        fn notify(&mut self, t: &str, b: &str) {
            self.0.notify(t, b);
        }
        fn log(&mut self, m: &str) {
            self.0.log(m);
        }
        fn emit_send(&mut self, _: i64, _: Val) {}
        fn guild_emojis(&self, _: u64) -> Vec<u64> {
            Vec::new()
        }
        fn channel_guild(&self, _: u64) -> Option<u64> {
            None
        }
        fn schedule(&mut self, after: u64, tag: &str) -> Result<(), String> {
            self.0.schedule(after, tag)
        }
        fn t(&self, key: &str, args: &[(&str, &str)]) -> String {
            self.0.t(key, args)
        }
        fn phoenix_message(&self, channel: u64, id: u64) -> Option<Val> {
            (channel == 9 && id == 400).then(|| {
                j(r#"{"id":"400","channel_id":"9","content":"cached","timestamp":"2026-12-13T09:00:00+00:00","author":{"id":"2"},"member":{"nick":"x"}}"#)
            })
        }
    }
    let (p, marks) = in_rows();
    let mut h = Store(host());
    let mut payload = j(r#"{"op":0,"t":"MESSAGE_DELETE","d":{"id":"400","channel_id":"9"}}"#);
    let mut extra = Vec::new();
    let v = p.on_event(
        &mut h,
        Event::Dispatch {
            name: "MESSAGE_DELETE",
            payload: &mut payload,
            extra: &mut extra,
        },
    );
    assert_eq!(v, Verdict::Drop);
    let mark = marks.get(400).unwrap();
    assert!(mark.deleted);
    assert_eq!(mark.current.content, "cached");
    assert!(h.0.logs.iter().any(|l| l.contains("Phoenix's own cache")));
    // Not in the cache either: the deletion goes through.
    let mut payload = j(r#"{"op":0,"t":"MESSAGE_DELETE","d":{"id":"401","channel_id":"9"}}"#);
    let v = p.on_event(
        &mut h,
        Event::Dispatch {
            name: "MESSAGE_DELETE",
            payload: &mut payload,
            extra: &mut extra,
        },
    );
    assert_eq!(v, Verdict::Pass);
}

/// Live on 1.0.4 (proxy, 2026-12-13): a server message known only from a history page (whose
/// items carry no `guild_id`) was deleted and not kept on screen. The message kept names its
/// server, from the deletion or else from the channel, and the log says what became of it.
#[test]
fn a_server_message_known_from_history_keeps_its_server_when_deleted() {
    let (p, _) = text_mode();
    let mut h = host();
    let page = r#"[{"id":"700","channel_id":"9","content":"from history","timestamp":"2026-12-13T10:00:00+00:00","author":{"id":"2"}}]"#;
    history(&p, &mut h, 9, page);
    let (v, d, _) = dispatch(
        &p,
        &mut h,
        r#"{"op":0,"t":"MESSAGE_DELETE","d":{"id":"700","channel_id":"9","guild_id":"55"}}"#,
    );
    assert_eq!(v, Verdict::Changed);
    assert_eq!(d.str_at(&["t"]), Some("MESSAGE_UPDATE"));
    assert_eq!(d.id_at(&["d", "guild_id"]), Some(55));
    assert!(
        d.str_at(&["d", "content"])
            .unwrap()
            .starts_with("from history")
    );
    assert!(
        h.logs
            .iter()
            .any(|l| l.contains("kept deletion of 700") && l.contains("server 55")),
        "{:?}",
        h.logs
    );

    // No `guild_id` in the deletion: the channel's server.
    h.guilds.insert(10, 66);
    let page = r#"[{"id":"701","channel_id":"10","content":"older","timestamp":"2026-12-13T10:00:00+00:00","author":{"id":"2"}}]"#;
    history(&p, &mut h, 10, page);
    let (_, d) = delete(&p, &mut h, 701, 10);
    assert_eq!(d.id_at(&["d", "guild_id"]), Some(66));

    // Where a row draws it the deletion is dropped, and the log says so.
    let (p, _) = in_rows();
    let mut h = host();
    history(
        &p,
        &mut h,
        9,
        r#"[{"id":"702","channel_id":"9","content":"x","author":{"id":"2"}}]"#,
    );
    let (v, _, _) = dispatch(
        &p,
        &mut h,
        r#"{"op":0,"t":"MESSAGE_DELETE","d":{"id":"702","channel_id":"9","guild_id":"55"}}"#,
    );
    assert_eq!(v, Verdict::Drop);
    assert!(h.logs.iter().any(|l| l.contains("dropped for the client")));
}
