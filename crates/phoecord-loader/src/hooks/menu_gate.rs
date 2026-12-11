//! Which plugin entries a context menu draws for its target (the loader's side of
//! [`phoecord_plugins::menu_gate`]): "Download voice message" on voice messages only, MessageLogger's
//! history entries on messages it kept something of, "Voice Tools" on voice channels.
//!
//! The data is in the plugins' statics. In an in-process launch they are this process's, read at
//! once. On the proxy transport (the default on Stable) the plugins run in the proxy, which sees
//! the gateway and the history the client loads, so the answer comes over the pipe
//! (`menu.show.get`): off the UI thread, kept for a moment ([`STALE`]), and the first one waited
//! for a few milliseconds ([`WAIT`]) as a message row's timeout is. An answer that never comes (an
//! older proxy, no proxy) leaves the entry drawn.

use super::ask::{self, Asked};
use crate::ipc::Msg;
use phoecord_plugins::menu_gate;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// How long an answer is kept before it is asked again (an edit or a deletion changes it).
const STALE: Duration = Duration::from_secs(2);
/// How soon an entry with no answer is asked about again.
const RETRY: Duration = Duration::from_secs(2);
/// How long the first frame of a menu waits for the proxy.
const WAIT: Duration = Duration::from_millis(40);

type Remote = Arc<Asked<(u8, u64), bool>>;

fn remote() -> Option<&'static Remote> {
    static REMOTE: OnceLock<Option<Remote>> = OnceLock::new();
    REMOTE
        .get_or_init(|| {
            let fetch = |(code, target): (u8, u64)| {
                let name = crate::pipe::current_pipe_name().ok()?;
                match crate::pipe::request(
                    &name,
                    &Msg::MenuShowGet {
                        id: 1,
                        code,
                        target,
                    },
                )
                .ok()?
                {
                    Msg::MenuShowValue { shown, .. } => Some(Some(shown)),
                    _ => None,
                }
            };
            ask::spawn("phoecord-menu-gate", STALE, RETRY, fetch).ok()
        })
        .as_ref()
}

/// Whether `plugin`'s `entry` is drawn for the message or channel `target`.
pub fn applies(plugin: &str, entry: &str, target: u64) -> bool {
    let Some(code) = menu_gate::code(plugin, entry) else {
        return true;
    };
    decide(code, target, crate::start::running().is_some(), &|key| {
        remote().and_then(|r| r.get_waiting(key, Instant::now(), WAIT))
    })
}

/// The decision: the plugins' own answer in an in-process launch, else what `ask` says (`None`
/// when the proxy has not answered: drawn).
fn decide(
    code: u8,
    target: u64,
    in_process: bool,
    ask: &dyn Fn((u8, u64)) -> Option<bool>,
) -> bool {
    if in_process {
        menu_gate::answer(code, target)
    } else {
        ask((code, target)).unwrap_or(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_process_the_plugins_answer_and_on_the_proxy_the_answer_asked() {
        // Message 1 was never seen by MessageLogger.
        let code = menu_gate::code("message_logger", "clear_message_history").unwrap();
        assert!(!decide(code, 1, true, &|_| Some(true)));
        assert!(decide(code, 1, false, &|_| Some(true)));
        assert!(!decide(code, 1, false, &|_| Some(false)));
    }

    #[test]
    fn no_answer_leaves_the_entry_drawn() {
        assert!(decide(1, 5, false, &|_| None));
    }

    #[test]
    fn other_entries_are_always_drawn() {
        assert!(applies("view_raw", "view_raw", 1));
        assert!(applies("translate", "translate", 1));
    }
}
