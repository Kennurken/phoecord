//! QuickDelete: delete your own message from its context menu without the "are you sure?" step.
//!
//! No Vencord original in its official list; PhoeCord's own plugin, written for 2.4.23. Not the
//! same as SilentDelete (which first replaces the text, to defeat message loggers): this one is a
//! plain delete, only quicker.
//!
//! "Quick Delete" in a message's context menu sends `DELETE /channels/{id}/messages/{id}` through
//! `Host::rest`, as the client does after its own confirmation. Only your own messages are
//! deleted: the plugin remembers the ids of your messages it saw (`MESSAGE_CREATE` and history
//! answers, the last 4096), and a click on any other message, or one of yours it has not seen,
//! only shows a notification. So a moderator's Manage Messages never deletes someone else's
//! message by accident. A failure is always shown; a success only with `showSuccessToast`.
//!
//! Settings (`[plugins.quick_delete]`, off by default): `showSuccessToast` (`false`).
//!
//! No context menu entry (owner's ruling, 2026-12-11: Vencord's QuickDelete is a click action,
//! not a menu item); the delete itself runs when the plugin gets its `quick_delete` menu action,
//! and a plain click on your own message does the same through MessageClickActions.

use crate::state::{Bounded, dispatch_data};
use phoecord_core::{
    Event, EventKind, Host, HostResponse, Manifest, Plugin, UiEvent, Val, Verdict,
};
use std::collections::HashSet;
use std::sync::Mutex;

const PLUGIN_ID: &str = "quick_delete";
const MENU: &str = "quick_delete";
/// Your own message ids remembered.
const OWN: usize = 4096;

struct State {
    own: Bounded<u64, ()>,
    in_flight: HashSet<u64>,
}

pub struct QuickDelete {
    manifest: Manifest,
    state: Mutex<State>,
}

impl QuickDelete {
    pub fn new() -> QuickDelete {
        QuickDelete {
            manifest: {
                let mut m = Manifest::new(
                    PLUGIN_ID,
                    "QuickDelete",
                    env!("CARGO_PKG_VERSION"),
                    "Delete your own message from its menu without confirming",
                );
                m.authors = vec!["Cheterin Group".into()];
                m
            },
            state: Mutex::new(State {
                own: Bounded::new(OWN),
                in_flight: HashSet::new(),
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn learn(&self, message: &Val, me: Option<u64>) {
        if let (Some(id), Some(author)) = (message.id_at(&["id"]), message.id_at(&["author", "id"]))
            && Some(author) == me
        {
            self.lock().own.insert(id, ());
        }
    }

    fn delete(&self, host: &mut dyn Host, channel: u64, message: u64) {
        let title = host.t("quick_delete-title", &[]);
        if self.lock().own.get(&message).is_none() {
            let text = host.t("quick_delete-not-yours", &[]);
            host.notify(&title, &text);
            return;
        }
        if !self.lock().in_flight.insert(message) {
            return;
        }
        let route = format!("/channels/{channel}/messages/{message}");
        let result = host.rest("DELETE", &route, None);
        self.lock().in_flight.remove(&message);
        match result {
            Ok(HostResponse {
                status: 200..=299, ..
            }) => {
                self.lock().own.remove(&message);
                if host
                    .setting("showSuccessToast")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false)
                {
                    let text = host.t("quick_delete-done", &[]);
                    host.notify(&title, &text);
                }
            }
            Ok(HostResponse { status, .. }) => {
                let reason = format!("HTTP {status}");
                let text = host.t("quick_delete-failed", &[("reason", &reason)]);
                host.notify(&title, &text);
            }
            Err(e) => {
                let text = host.t("quick_delete-failed", &[("reason", &e)]);
                host.notify(&title, &text);
            }
        }
    }
}

impl Default for QuickDelete {
    fn default() -> Self {
        Self::new()
    }
}

/// `GET /channels/{id}/messages`.
fn is_history(method: &str, route: &str) -> bool {
    let seg: Vec<&str> = route.trim_matches('/').split('/').collect();
    method == "GET" && matches!(seg.as_slice(), ["channels", _, "messages"])
}

impl Plugin for QuickDelete {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn wants(&self, event: &EventKind) -> bool {
        match event {
            EventKind::Dispatch { name } => *name == "MESSAGE_CREATE",
            EventKind::RestResponse { method, route } => is_history(method, route),
            EventKind::Ui { name } => *name == "menu_action",
            _ => false,
        }
    }

    fn wants_gateway(&self) -> bool {
        true
    }

    fn on_event(&self, host: &mut dyn Host, event: Event<'_>) -> Verdict {
        let me = host.self_id();
        match event {
            Event::Dispatch {
                name: "MESSAGE_CREATE",
                payload,
                ..
            } => self.learn(dispatch_data(payload), me),
            Event::RestResponse {
                method,
                route,
                status: 200..=299,
                body,
            } if is_history(method, route) => {
                for m in body.as_list() {
                    self.learn(m, me);
                }
            }
            Event::Ui(UiEvent::MenuAction {
                entry: MENU,
                channel_id,
                message_id,
            }) => self.delete(host, channel_id, message_id),
            _ => {}
        }
        Verdict::Pass
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{Rec, j};

    fn click(p: &QuickDelete, h: &mut Rec, message: u64) {
        p.on_event(
            h,
            Event::Ui(UiEvent::MenuAction {
                entry: MENU,
                channel_id: 9,
                message_id: message,
            }),
        );
    }

    fn create(p: &QuickDelete, h: &mut Rec, id: u64, author: u64) {
        let mut frame = j(&format!(
            r#"{{"op":0,"t":"MESSAGE_CREATE","d":{{"id":"{id}","channel_id":"9","author":{{"id":"{author}"}}}}}}"#
        ));
        p.on_event(
            h,
            Event::Dispatch {
                name: "MESSAGE_CREATE",
                payload: &mut frame,
                extra: &mut Vec::new(),
            },
        );
    }

    #[test]
    fn deletes_only_your_own_seen_messages() {
        let p = QuickDelete::new();
        let mut h = Rec::default().answer("DELETE", "/channels/9/messages/5", 204, "null");
        h.self_id = Some(1);
        create(&p, &mut h, 5, 1);
        create(&p, &mut h, 6, 2);
        click(&p, &mut h, 6);
        click(&p, &mut h, 7);
        assert!(h.rest_calls.is_empty());
        assert_eq!(h.notes.len(), 2);
        click(&p, &mut h, 5);
        assert_eq!(h.rest_calls.len(), 1);
        assert_eq!(h.rest_calls[0].0, "DELETE /channels/9/messages/5");
        assert_eq!(h.notes.len(), 2, "no success toast by default");
        // Deleted: a second click does not send again.
        click(&p, &mut h, 5);
        assert_eq!(h.rest_calls.len(), 1);
    }

    #[test]
    fn learns_from_history_and_reports_failures_and_success() {
        let p = QuickDelete::new();
        let mut h = Rec::default()
            .with("showSuccessToast", Val::Bool(true))
            .answer("DELETE", "/channels/9/messages/3", 204, "null");
        h.self_id = Some(1);
        let mut page = j(r#"[{"id":"3","author":{"id":"1"}},{"id":"4","author":{"id":"1"}}]"#);
        p.on_event(
            &mut h,
            Event::RestResponse {
                method: "GET",
                route: "/channels/9/messages",
                status: 200,
                body: &mut page,
            },
        );
        click(&p, &mut h, 3);
        assert!(h.notes[0].1.contains("deleted"), "{:?}", h.notes);
        click(&p, &mut h, 4);
        assert!(h.notes[1].1.contains("404"), "{:?}", h.notes);
        assert!(p.manifest().menu.is_empty(), "no context menu entry");
    }
}
