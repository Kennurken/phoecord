//! The windows of the proxy's plugins. The proxy cannot draw: it queues what `Host::open_modal`
//! and `Host::close_modal` ask, and the loader in the client takes it with `modal.poll` on the
//! loader pipe, draws it, and sends back what the user does (`ui.event` `modal_event`).

use phoecord_core::Modal;
use phoecord_loader::ipc::{self, ModalOp, Msg};
use phoecord_transport::modal::ModalSink;
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// How long one `modal.poll` waits for something to happen.
pub const WAIT: Duration = Duration::from_secs(10);
/// A loader that has not asked for this long is gone: windows are refused again.
const GONE: Duration = Duration::from_secs(30);
/// The most operations kept for a loader that is between two polls.
const MAX_QUEUED: usize = 32;

#[derive(Default)]
struct State {
    queue: VecDeque<ModalOp>,
    asked: Option<Instant>,
}

#[derive(Default)]
pub struct ModalRelay {
    state: Mutex<State>,
    added: Condvar,
}

impl ModalRelay {
    /// The next operation, waiting up to `wait` for one.
    pub fn next(&self, wait: Duration) -> Option<ModalOp> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.asked = Some(Instant::now());
        let (mut state, _) = self
            .added
            .wait_timeout_while(state, wait, |s| s.queue.is_empty())
            .unwrap_or_else(PoisonError::into_inner);
        state.asked = Some(Instant::now());
        state.queue.pop_front()
    }

    fn push(&self, op: ModalOp) -> Result<(), String> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.asked.is_none_or(|at| at.elapsed() > GONE) {
            return Err("no client window to show it in (PhoeCord's loader is not there)".into());
        }
        if state.queue.len() >= MAX_QUEUED {
            state.queue.pop_front();
        }
        state.queue.push_back(op);
        self.added.notify_one();
        Ok(())
    }
}

impl ModalSink for ModalRelay {
    fn open(&self, plugin: &str, modal: Modal) -> Result<(), String> {
        let op = ModalOp::Open {
            plugin: plugin.to_string(),
            modal: (&modal).into(),
        };
        // The longest answer this can travel in.
        ipc::encode_line(&Msg::ModalOp {
            id: u64::MAX,
            op: Some(op.clone()),
        })
        .map_err(|e| format!("the window is too large to show: {e}"))?;
        self.push(op)
    }

    fn close(&self, plugin: &str, id: &str) {
        // Nobody to tell: the window is gone with the loader.
        let _ = self.push(ModalOp::Close {
            plugin: plugin.to_string(),
            modal: id.to_string(),
        });
    }
}

/// The one relay of the process.
pub fn shared() -> Arc<ModalRelay> {
    static SHARED: OnceLock<Arc<ModalRelay>> = OnceLock::new();
    SHARED.get_or_init(Arc::default).clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_are_refused_until_a_loader_asks_then_handed_over_in_order() {
        let relay = ModalRelay::default();
        assert!(relay.open("p", Modal::new("m", "t")).is_err());
        assert_eq!(relay.next(Duration::ZERO), None);
        relay.open("p", Modal::new("m", "t")).unwrap();
        relay.close("p", "m");
        assert!(matches!(
            relay.next(Duration::ZERO),
            Some(ModalOp::Open { .. })
        ));
        assert!(matches!(
            relay.next(Duration::ZERO),
            Some(ModalOp::Close { .. })
        ));
        assert_eq!(relay.next(Duration::ZERO), None);
    }
}
