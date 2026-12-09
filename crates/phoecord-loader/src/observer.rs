//! The observer of a proxy launch (task 2.4.28): what the read-only gateway inflate hook hands
//! each dispatch to.
//!
//! On a proxy launch the proxy keeps the wire and runs the whole plugin chain; the loader, inside
//! the client, has none of that, so the on-screen parts fed by plugin state (the typing line, the
//! call timer, the blur on media, ...) would have no data. [`ObserverSink`] gives them some: it
//! feeds the loader's observer engine ([`crate::start::observer_engine_from`]) each dispatch the
//! client decodes and throws the engine's answer away. The verdict is always `Pass`, nothing a
//! plugin queued is delivered and no frame is sent, so nothing is changed, dropped or done twice.

use crate::hooks::gateway::{self, GatewayAction};
use phoecord_core::Val;
use phoecord_transport::Engine;
use std::sync::Arc;

/// The sink of the read-only inflate hook: the observer engine behind a shared handle.
pub struct ObserverSink {
    engine: Arc<Engine>,
}

impl ObserverSink {
    pub fn new(engine: Arc<Engine>) -> ObserverSink {
        ObserverSink { engine }
    }

    /// Whether any plugin of the observer chain reads the gateway; when none does, the hook does
    /// not even parse frames.
    pub fn wants(&self) -> bool {
        self.engine.wants_gateway()
    }

    /// One dispatch (`d` as JSON) through the observer chain. Whatever the chain answers is
    /// dropped: the plugins learned from the event, and the answer is always "pass it on
    /// unchanged, nothing extra, nothing to send".
    pub fn dispatch(&self, name: &str, d: &[u8]) -> (GatewayAction, Vec<Val>, Vec<Val>) {
        // A `d` that is not JSON, or a plugin that fails, only means this one event taught the
        // observer nothing.
        let _ = gateway::dispatch(&self.engine, name, d);
        (GatewayAction::Pass, Vec::new(), Vec::new())
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
impl crate::hooks::gateway_recv::DispatchSink for ObserverSink {
    fn wants(&self) -> bool {
        ObserverSink::wants(self)
    }

    fn dispatch(&self, name: &str, d: &[u8]) -> (GatewayAction, Vec<Val>, Vec<Val>) {
        ObserverSink::dispatch(self, name, d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use phoecord_core::{Event, EventKind, Host, Manifest, Plugin, Verdict};
    use phoecord_plugin_runtime::Chain;
    use phoecord_transport::{config::Config, host::Shared};
    use std::sync::Mutex;

    /// Learns the names of the dispatches it sees, and tries every way to act on them.
    struct StandIn(Manifest, Arc<Mutex<Vec<String>>>);

    impl Plugin for StandIn {
        fn manifest(&self) -> &Manifest {
            &self.0
        }
        fn wants(&self, e: &EventKind) -> bool {
            matches!(e, EventKind::Dispatch { .. })
        }
        fn wants_gateway(&self) -> bool {
            true
        }
        fn on_event(&self, host: &mut dyn Host, event: Event<'_>) -> Verdict {
            if let Event::Dispatch {
                name,
                payload,
                extra,
            } = event
            {
                self.1.lock().unwrap().push(name.to_string());
                payload.set("d", Val::Str("rewritten".into()));
                extra.push(Val::map());
                host.emit_dispatch(Val::map());
                host.emit_send(3, Val::map());
                let _ = host.schedule(10, "later");
            }
            Verdict::Drop
        }
    }

    fn sink(id: &str, only: &[&str]) -> (ObserverSink, Arc<Mutex<Vec<String>>>) {
        let dir =
            std::env::temp_dir().join(format!("phoecord-observer-{id}-{}", std::process::id()));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let plugin = StandIn(Manifest::new(id, id, "1.0.0", ""), seen.clone());
        let mut cfg = Config::default();
        cfg.set_enabled(id, true).unwrap();
        let engine = Engine::new_observer(
            Chain::new(vec![Box::new(plugin)]),
            Shared::read_only(dir),
            cfg,
            only,
        );
        (ObserverSink::new(Arc::new(engine)), seen)
    }

    #[test]
    fn a_dispatch_reaches_the_plugin_and_nothing_comes_back() {
        let (sink, seen) = sink("stand_in", &["stand_in"]);
        assert!(sink.wants());
        let (action, before, after) = sink.dispatch("MESSAGE_CREATE", br#"{"id":"1"}"#);
        assert_eq!(*seen.lock().unwrap(), vec!["MESSAGE_CREATE".to_string()]);
        // The plugin said Drop, rewrote `d` and queued payloads; none of it is passed on.
        assert_eq!(action, GatewayAction::Pass);
        assert!(before.is_empty() && after.is_empty());
    }

    #[test]
    fn a_plugin_outside_the_allowlist_never_sees_it() {
        let (sink, seen) = sink("stand_in", &["something_else"]);
        assert!(
            !sink.wants(),
            "nothing allowed is on, so frames are not parsed"
        );
        let (action, before, after) = sink.dispatch("MESSAGE_CREATE", br#"{"id":"1"}"#);
        assert!(seen.lock().unwrap().is_empty());
        assert_eq!(action, GatewayAction::Pass);
        assert!(before.is_empty() && after.is_empty());
    }

    #[test]
    fn bad_json_is_not_an_error() {
        let (sink, seen) = sink("stand_in", &["stand_in"]);
        let (action, _, _) = sink.dispatch("MESSAGE_CREATE", b"not json");
        assert_eq!(action, GatewayAction::Pass);
        assert!(seen.lock().unwrap().is_empty());
    }
}
