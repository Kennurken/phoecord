//! The gateway from the client to Discord (5.4.2): what it sends, and what plugins send.

use super::*;
use crate::{ToJava, Whose};
use std::sync::Mutex;

/// A token of account 901.
const OTHER_TOKEN: &str = "OTAx.x.y";

type Seen = Arc<Mutex<Vec<(Option<u64>, i64)>>>;

/// Notes what the client sends. Turns the status `idle` into `online`, holds op 14 back, and
/// answers op 4 with a frame of its own; so it does each `PRESENCE_UPDATE`, at once and by timer.
struct Sends(Manifest, Seen);

impl Plugin for Sends {
    fn manifest(&self) -> &Manifest {
        &self.0
    }
    fn wants(&self, event: &EventKind) -> bool {
        match event {
            EventKind::Send { .. } => true,
            EventKind::Dispatch { name } => {
                ["PRESENCE_UPDATE", phoecord_core::TIMER_EVENT].contains(name)
            }
            _ => false,
        }
    }
    fn wants_gateway(&self) -> bool {
        true
    }
    fn on_event(&self, host: &mut dyn Host, event: Event<'_>) -> Verdict {
        match event {
            Event::Send { op, payload } => {
                self.1.lock().unwrap().push((host.self_id(), op));
                match op {
                    3 if payload.str_at(&["d", "status"]) == Some("idle") => {
                        let online = json!({"op": 3, "d": {"status": "online"}});
                        *payload = Val::from_json(online);
                        return Verdict::Changed;
                    }
                    4 => host.emit_send(8, Val::from_json(json!({"n": 1}))),
                    14 => return Verdict::Drop,
                    _ => {}
                }
            }
            Event::Dispatch { name, .. } if name == phoecord_core::TIMER_EVENT => {
                host.emit_send(8, Val::from_json(json!({"n": 3})));
            }
            _ => {
                host.emit_send(8, Val::from_json(json!({"n": 2})));
                host.schedule(0, "later").unwrap();
            }
        }
        Verdict::Pass
    }
}

fn sends() -> (Test, Seen) {
    let seen = Seen::default();
    let plugin = Sends(Manifest::new("sends", "sends", "0", ""), seen.clone());
    (Test::with(vec![Box::new(plugin)]), seen)
}

/// `WebSocket.sendText` as Rust calls it.
fn send_text(socket: u32, text: &str) -> Vec<u8> {
    let (module, method) = NAMES.send_text.unwrap();
    Frame {
        kind: wire::CALL,
        module,
        method,
        call_id: 9,
        args: &record(&[(NAMES.id, number(socket))]),
        body: text.as_bytes(),
    }
    .encode()
    .unwrap()
}

impl Test {
    fn says(&self, socket: u32, message: &Value) -> Invoke {
        let call = send_text(socket, &message.to_string());
        assert!(self.bridge.wants(&call[..wire::HEADER]));
        self.bridge.on_invoke(Some(GUEST), &call)
    }

    fn signs_in(&self, socket: u32, op: i64, token: &str) {
        let message = json!({"op": op, "d": {"token": token}});
        assert_eq!(self.says(socket, &message), Invoke::Pass);
    }

    /// The frames of plugins that Java gets now: the connection and the message.
    fn frames(&self, guest: i64) -> Vec<(u32, Value)> {
        let mut all = Vec::new();
        while let Some(ToJava { id, frame, whose }) = self.bridge.take_ask(guest) {
            assert_eq!(whose, Whose::Gateway);
            let call = Frame::parse(&frame).unwrap();
            assert_eq!(wire::called(&frame), NAMES.send_text);
            // Nothing but the number, as Rust writes it.
            assert_eq!(call.args, record(&[(NAMES.id, number(id))]));
            all.push((id, serde_json::from_slice(call.body).unwrap()));
        }
        all
    }
}

fn presence() -> Value {
    event("PRESENCE_UPDATE", 8, json!({"user": {"id": "7"}}))
}

fn ours(n: i64) -> Value {
    json!({"op": 8, "d": {"n": n}})
}

#[test]
fn plugins_see_what_the_client_sends_once_it_has_signed_in() {
    let (test, seen) = sends();
    // A call's connection: the same numbers, another meaning, and no token with op 2 or 6.
    let voice = json!({"op": 3, "d": {"status": "idle"}});
    assert_eq!(test.says(6, &voice), Invoke::Pass);
    assert_eq!(
        test.says(6, &json!({"op": 0, "d": {"token": TOKEN}})),
        Invoke::Pass
    );
    assert!(seen.lock().unwrap().is_empty());

    test.signs_in(SOCKET, 2, TOKEN);
    assert_eq!(test.says(SOCKET, &json!({"op": 1, "d": 251})), Invoke::Pass);
    let idle = send_text(SOCKET, r#"{"op":3,"d":{"status":"idle"}}"#);
    let Invoke::Replace(new) = test.bridge.on_invoke(Some(GUEST), &idle) else {
        panic!("it is not changed");
    };
    let (old, new) = (Frame::parse(&idle).unwrap(), Frame::parse(&new).unwrap());
    assert_eq!((new.call_id, new.args), (old.call_id, old.args));
    let body: Value = serde_json::from_slice(new.body).unwrap();
    assert_eq!(body, json!({"op": 3, "d": {"status": "online"}}));
    assert_eq!(
        test.says(SOCKET, &json!({"op": 14, "d": {}})),
        Invoke::Dropped
    );
    // The heartbeat is none of theirs.
    assert_eq!(
        *seen.lock().unwrap(),
        [(Some(ME), 2), (Some(ME), 3), (Some(ME), 14)]
    );
    // Its number goes to a call later.
    test.passes_batch(&with_events(&[], &[ws_event(SOCKET, "close", b"")]).unwrap());
    assert_eq!(test.says(SOCKET, &voice), Invoke::Pass);
    assert_eq!(seen.lock().unwrap().len(), 3);
}

#[test]
fn identify_asks_for_the_full_ready() {
    let (test, _) = sends();
    let message = json!({"op": 2, "d": {
        "token": TOKEN, "capabilities": 1,
        "client_state": {"guild_versions": {"77": {"hash": "x"}}},
    }});
    let Invoke::Replace(new) = test.says(SOCKET, &message) else {
        panic!("it is not changed");
    };
    let body: Value = serde_json::from_slice(Frame::parse(&new).unwrap().body).unwrap();
    assert_eq!(body["d"]["client_state"]["guild_versions"], json!({}));
    assert_eq!(body["d"]["token"], TOKEN);
}

#[test]
fn frames_of_plugins_go_out_on_the_connection_of_their_account() {
    let (test, _) = sends();
    // Resumed sessions, which have no `READY`.
    for (socket, token) in [(5, TOKEN), (6, OTHER_TOKEN)] {
        test.signs_in(socket, 6, token);
        test.message(GUEST, socket, &event("RESUMED", 1, json!({})));
    }
    test.message(GUEST, 5, &presence());
    assert!(test.bridge.has_asks(GUEST));
    assert!(
        test.bridge.take_ready(GUEST).requests,
        "a turn is asked for"
    );
    assert_eq!(test.frames(GUEST), [(5, ours(2))]);
    assert!(!test.bridge.has_asks(GUEST));

    let voice = json!({"op": 4, "d": {"channel_id": null}});
    assert_eq!(test.says(6, &voice), Invoke::Pass);
    assert_eq!(test.frames(GUEST), [(6, ours(1))]);
    assert_eq!(test.bridge.dropped(), crate::Dropped::default());
}

#[test]
fn a_timer_sends_on_the_connection_its_account_has_by_then() {
    let (test, _) = sends();
    test.signs_in(5, 2, TOKEN);
    test.message(GUEST, 5, &ready(ME, 10));
    test.message(GUEST, 5, &presence());
    test.frames(GUEST);
    test.signs_in(9, 2, TOKEN);
    test.message(GUEST, 9, &ready(ME, 10));
    let due = test.bridge.next_timer().unwrap();
    assert_eq!(test.bridge.fire_timers(due), [GUEST]);
    assert_eq!(test.frames(GUEST), [(9, ours(3))]);
}

#[test]
fn a_frame_without_a_sure_connection_is_lost_and_counted() {
    let (test, _) = sends();
    // Nobody said who they are: either could be the wrong one.
    test.message(GUEST, 5, &event("RESUMED", 1, json!({})));
    test.message(GUEST, 6, &event("RESUMED", 1, json!({})));
    test.message(GUEST, 6, &presence());
    assert_eq!(test.frames(GUEST), []);
    assert_eq!(test.bridge.dropped().frames, 1);
    // One is over: the other is the only one.
    test.passes_batch(&with_events(&[], &[ws_event(5, "close", b"")]).unwrap());
    test.message(GUEST, 6, &presence());
    // It ends before its turn.
    test.passes_batch(&with_events(&[], &[ws_event(6, "error", b"")]).unwrap());
    assert_eq!(test.frames(GUEST), []);
    assert_eq!(test.bridge.dropped().frames, 2);
    test.message(GUEST, 7, &presence());
    test.bridge.ask_failed(GUEST, 7, Whose::Gateway);
    assert_eq!(test.bridge.dropped().frames, 3);
    test.bridge.closed(GUEST);
    assert!(!test.bridge.has_asks(GUEST));
}

#[test]
fn what_is_not_understood_goes_out_as_it_came() {
    let (test, seen) = sends();
    test.signs_in(SOCKET, 2, TOKEN);
    let whole = send_text(SOCKET, r#"{"op":3,"d":{"status":"idle"}}"#);
    for cut in 0..whole.len() {
        let result = test.bridge.on_invoke(Some(GUEST), &whole[..cut]);
        assert_eq!(result, Invoke::Pass, "{cut}");
    }
    for text in ["", "no json", "[]", "{}", r#"{"op":"3"}"#, "\u{ff}"] {
        let call = send_text(SOCKET, text);
        assert_eq!(test.bridge.on_invoke(Some(GUEST), &call), Invoke::Pass);
    }
    assert_eq!(seen.lock().unwrap().len(), 1);
    assert_eq!(
        test.bridge.on_invoke(None, &whole),
        Invoke::Pass,
        "whose is not known"
    );
}
