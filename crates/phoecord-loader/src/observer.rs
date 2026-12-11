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
use crate::hooks::guard::LogFn;
use phoecord_core::Val;
use phoecord_transport::{Engine, config::Config};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// How often `config.toml` is looked at: the proxy's settings tab writes it, and a second is soon
/// enough for a switch to show.
pub const CONFIG_CHECK_EVERY: Duration = Duration::from_secs(1);

/// What identifies one version of `config.toml`: its modification time and size (`None`: no
/// file). The size beside the time, because some file systems stamp coarsely.
type Stamp = Option<(SystemTime, u64)>;

fn stamp(path: &std::path::Path) -> Stamp {
    let meta = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
    Some((meta.modified().ok()?, meta.len()))
}

/// Follows `config.toml` so the observer's plugins are on and off as the proxy's switches say.
struct Watch {
    path: PathBuf,
    log: LogFn,
    state: Mutex<WatchState>,
}

struct WatchState {
    checked: Option<Instant>,
    seen: Stamp,
}

/// The sink of the read-only inflate hook: the observer engine behind a shared handle.
pub struct ObserverSink {
    engine: Arc<Engine>,
    watch: Option<Watch>,
    /// Voice states logged so far.
    voice_logged: AtomicU32,
    /// Server dispatches (`GUILD_CREATE`, `READY_SUPPLEMENTAL`) logged so far.
    guild_logged: AtomicU32,
}

/// The most server dispatches a launch logs.
const GUILD_LINES: u32 = 40;

/// The most voice states a launch logs.
const VOICE_LINES: u32 = 20;

/// What a `VOICE_STATE_UPDATE` told the observer, without ids: whether it is this account's and
/// whether it names a channel, and whether CallTimer counts a call after it (CallTimer drew
/// nothing in the first live run).
fn voice_line(me: Option<u64>, d: &[u8], timing: bool) -> String {
    let d: serde_json::Value = serde_json::from_slice(d).unwrap_or_default();
    let user = d["user_id"].as_str().and_then(|id| id.parse::<u64>().ok());
    format!(
        "gateway observer: voice state, account known: {}, yours: {}, in a channel: {}, call timer running: {timing}",
        me.is_some(),
        me.is_some() && me == user,
        d["channel_id"].is_string()
    )
}

/// What one server object says about itself, for the log: whether it carries an owner and roles,
/// its `data_mode` and whether it is `unavailable`.
fn guild_shape(g: &serde_json::Value) -> (bool, bool, &str, bool) {
    let owner = ["owner_id"]
        .iter()
        .any(|k| g["properties"][*k].is_string() || g[*k].is_string());
    (
        owner,
        g["roles"].is_array(),
        g["data_mode"].as_str().unwrap_or("-"),
        g["unavailable"].as_bool() == Some(true),
    )
}

/// The log line for a server dispatch: which servers the models can learn an owner and roles from.
/// `READY` is summed up (servers, how many with an owner, with roles, partial, unavailable, the
/// first few without an owner by id); `READY_SUPPLEMENTAL` by how many servers it names and
/// whether any carries an owner; `GUILD_CREATE` / `GUILD_UPDATE` one line each.
pub fn guilds_line(name: &str, d: &[u8]) -> Option<String> {
    let d: serde_json::Value = serde_json::from_slice(d).ok()?;
    match name {
        "READY" | "READY_SUPPLEMENTAL" => {
            let list = d["guilds"].as_array().map(Vec::as_slice).unwrap_or(&[]);
            let (mut owner, mut roles, mut partial, mut away) = (0, 0, 0, 0);
            let mut none = Vec::new();
            for g in list {
                let (o, r, mode, gone) = guild_shape(g);
                owner += usize::from(o);
                roles += usize::from(r);
                partial += usize::from(mode == "partial");
                away += usize::from(gone);
                if !o && none.len() < 8 {
                    none.push(g["id"].as_str().unwrap_or("?").to_string());
                }
            }
            let unavailable = d["unavailable_guilds"].as_array().map_or(0, Vec::len);
            Some(format!(
                "gateway observer: {name}: {} server(s), {owner} with an owner, {roles} with roles, \
                 {partial} partial, {away} unavailable (+{unavailable} unavailable_guilds); \
                 without an owner: [{}]",
                list.len(),
                none.join(", ")
            ))
        }
        "GUILD_CREATE" | "GUILD_UPDATE" => {
            let g = d.get("guild").filter(|g| g["id"].is_string()).unwrap_or(&d);
            let (owner, roles, mode, gone) = guild_shape(g);
            Some(format!(
                "gateway observer: {name} {}: owner {}, roles {}, data_mode {mode}, unavailable {gone}",
                g["id"].as_str().unwrap_or("?"),
                if owner { "yes" } else { "NO" },
                if roles { "yes" } else { "NO" },
            ))
        }
        _ => None,
    }
}

impl ObserverSink {
    /// A sink over `engine` that keeps to the config it was built with.
    pub fn new(engine: Arc<Engine>) -> ObserverSink {
        ObserverSink {
            engine,
            watch: None,
            voice_logged: AtomicU32::new(0),
            guild_logged: AtomicU32::new(0),
        }
    }

    /// A sink that also re-reads `config` when it changes on disk, looking at most every
    /// [`CONFIG_CHECK_EVERY`]. `engine` must have been built from the file as it is now.
    pub fn with_config(engine: Arc<Engine>, config: PathBuf, log: LogFn) -> ObserverSink {
        let seen = stamp(&config);
        ObserverSink {
            engine,
            voice_logged: AtomicU32::new(0),
            guild_logged: AtomicU32::new(0),
            watch: Some(Watch {
                path: config,
                log,
                state: Mutex::new(WatchState {
                    checked: None,
                    seen,
                }),
            }),
        }
    }

    /// Re-reads `config.toml` when it changed since the last look, at most once per
    /// [`CONFIG_CHECK_EVERY`]. A file that cannot be read keeps the config in force (and is said
    /// once per change); a deleted one means the defaults, as at start.
    pub fn refresh(&self, now: Instant) {
        let Some(w) = &self.watch else { return };
        // The client's thread never waits for this: another thread is already looking.
        let Ok(mut st) = w.state.try_lock() else {
            return;
        };
        if st
            .checked
            .is_some_and(|t| now.saturating_duration_since(t) < CONFIG_CHECK_EVERY)
        {
            return;
        }
        st.checked = Some(now);
        let now_stamp = stamp(&w.path);
        if now_stamp == st.seen {
            return;
        }
        st.seen = now_stamp;
        let cfg = if now_stamp.is_some() {
            match Config::load(&w.path) {
                Ok(c) => c,
                Err(e) => {
                    (w.log)(&format!(
                        "gateway observer: {}: {e:#}; keeping the settings in force",
                        w.path.display()
                    ));
                    return;
                }
            }
        } else {
            Config::default()
        };
        self.engine.apply(cfg);
        let on = self.engine.chain.enabled_ids();
        (w.log)(&format!(
            "gateway observer: config.toml changed, {} plugin(s) on ({})",
            on.len(),
            on.join(", ")
        ));
    }

    /// Whether any plugin of the observer chain reads the gateway; when none does, the hook does
    /// not even parse frames.
    pub fn wants(&self) -> bool {
        self.refresh(Instant::now());
        self.engine.wants_gateway()
    }

    /// One dispatch (`d` as JSON) through the observer chain. Whatever the chain answers is
    /// dropped: the plugins learned from the event, and the answer is always "pass it on
    /// unchanged, nothing extra, nothing to send".
    pub fn dispatch(&self, name: &str, d: &[u8]) -> (GatewayAction, Vec<Val>, Vec<Val>) {
        // A `d` that is not JSON, or a plugin that fails, only means this one event taught the
        // observer nothing.
        let _ = gateway::dispatch(&self.engine, name, d);
        if name == "READY"
            && let Some(watch) = &self.watch
        {
            let known = self
                .engine
                .shared
                .account
                .lock()
                .is_ok_and(|a| a.user_id.is_some());
            (watch.log)(&format!(
                "gateway observer: READY seen, account known: {known}"
            ));
        }
        if matches!(name, "READY_SUPPLEMENTAL" | "GUILD_CREATE" | "GUILD_UPDATE")
            && let Some(watch) = &self.watch
            && self.guild_logged.fetch_add(1, Ordering::Relaxed) < GUILD_LINES
            && let Some(line) = guilds_line(name, d)
        {
            (watch.log)(&line);
        }
        if name == "READY"
            && let Some(watch) = &self.watch
            && let Some(line) = guilds_line(name, d)
        {
            (watch.log)(&line);
        }
        if name == "VOICE_STATE_UPDATE"
            && let Some(watch) = &self.watch
            && self.voice_logged.fetch_add(1, Ordering::Relaxed) < VOICE_LINES
        {
            let me = self
                .engine
                .shared
                .account
                .lock()
                .ok()
                .and_then(|a| a.user_id);
            let timing = phoecord_plugins::call_timer::shared_call()
                .elapsed()
                .is_some();
            (watch.log)(&voice_line(me, d, timing));
        }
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
    #[test]
    fn server_dispatches_say_which_servers_have_an_owner() {
        let ready = br#"{"guilds":[
            {"id":"1","properties":{"owner_id":"9"},"roles":[],"data_mode":"full"},
            {"id":"2","data_mode":"partial"},
            {"id":"3","unavailable":true}],
          "unavailable_guilds":["4"]}"#;
        let line = guilds_line("READY", ready).unwrap();
        assert!(
            line.contains("3 server(s), 1 with an owner, 1 with roles, 1 partial, 1 unavailable")
        );
        assert!(
            line.contains("+1 unavailable_guilds") && line.contains("[2, 3]"),
            "{line}"
        );
        let line = guilds_line("GUILD_CREATE", br#"{"id":"7","owner_id":"9","roles":[]}"#).unwrap();
        assert!(line.contains("GUILD_CREATE 7: owner yes, roles yes"));
        let line = guilds_line("GUILD_CREATE", br#"{"id":"8","data_mode":"partial"}"#).unwrap();
        assert!(line.contains("owner NO, roles NO, data_mode partial"));
        assert_eq!(guilds_line("MESSAGE_CREATE", b"{}"), None);
    }

    use super::*;
    use phoecord_core::{Event, EventKind, Host, Manifest, Plugin, Verdict};
    use phoecord_plugin_runtime::Chain;
    use phoecord_transport::host::Shared;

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
    fn a_voice_state_is_logged_without_its_ids() {
        let line = voice_line(Some(7), br#"{"user_id":"7","channel_id":"20"}"#, true);
        assert!(line.contains("yours: true, in a channel: true, call timer running: true"));
        assert!(!line.contains("20"));
        let unknown = voice_line(None, br#"{"user_id":"7","channel_id":null}"#, false);
        assert!(unknown.contains("account known: false, yours: false, in a channel: false"));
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

    fn temp_config(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "phoecord-observer-cfg-{tag}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("config.toml")
    }

    fn watched(path: &std::path::Path) -> (ObserverSink, Arc<Mutex<Vec<String>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let plugin = StandIn(Manifest::new("stand_in", "s", "1.0.0", ""), seen.clone());
        let cfg = Config::load(path).unwrap();
        let engine = Engine::new_observer(
            Chain::new(vec![Box::new(plugin)]),
            Shared::read_only(path.with_file_name("data")),
            cfg,
            &["stand_in"],
        );
        let lines = Arc::new(Mutex::new(Vec::new()));
        let l = lines.clone();
        let log: LogFn = Arc::new(move |s: &str| l.lock().unwrap().push(s.to_string()));
        (
            ObserverSink::with_config(Arc::new(engine), path.into(), log),
            lines,
        )
    }

    #[test]
    fn the_config_is_followed_when_it_changes_and_not_more_than_once_a_second() {
        let path = temp_config("follow");
        std::fs::write(&path, "[plugins.stand_in]\nenabled = true\n").unwrap();
        let (sink, lines) = watched(&path);
        let t0 = Instant::now();
        sink.refresh(t0);
        assert!(sink.engine.wants_gateway(), "on, and nothing changed yet");
        assert!(lines.lock().unwrap().is_empty());

        // Switched off (a longer file, so the change shows on a coarse clock too).
        std::fs::write(&path, "[plugins.stand_in]\nenabled = false\n").unwrap();
        sink.refresh(t0 + Duration::from_millis(300));
        assert!(sink.engine.wants_gateway(), "too soon to look again");
        sink.refresh(t0 + CONFIG_CHECK_EVERY + Duration::from_millis(1));
        assert!(!sink.engine.wants_gateway(), "off now");
        assert_eq!(lines.lock().unwrap().len(), 1);

        // A broken file keeps what is in force and says so; the next good one is taken.
        std::fs::write(&path, "this is = = not toml at all").unwrap();
        sink.refresh(t0 + 3 * CONFIG_CHECK_EVERY);
        assert!(!sink.engine.wants_gateway());
        assert!(lines.lock().unwrap()[1].contains("keeping"));
        std::fs::write(&path, "[plugins.stand_in]\nenabled = true # on again\n").unwrap();
        sink.refresh(t0 + 5 * CONFIG_CHECK_EVERY);
        assert!(sink.engine.wants_gateway());
    }

    #[test]
    fn a_sink_without_a_config_to_follow_never_looks() {
        let (sink, _) = sink("stand_in", &["stand_in"]);
        sink.refresh(Instant::now());
        assert!(sink.wants());
    }

    #[test]
    fn bad_json_is_not_an_error() {
        let (sink, seen) = sink("stand_in", &["stand_in"]);
        let (action, _, _) = sink.dispatch("MESSAGE_CREATE", b"not json");
        assert_eq!(action, GatewayAction::Pass);
        assert!(seen.lock().unwrap().is_empty());
    }
}
