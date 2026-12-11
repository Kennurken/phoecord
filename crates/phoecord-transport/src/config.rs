//! `config.toml`: listen address, which hosts to intercept and one free table per plugin.
//! Reloaded live by [`crate::Proxy::spawn_reloader`].

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Plugins that are on until the user switches them off. Everything else is off by default.
pub const DEFAULT_ON: &[&str] = &["no_track"];

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Where the local proxy listens. Keep it on 127.0.0.1.
    pub listen: String,
    /// Hosts whose HTTPS traffic PhoeCord opens up (`*.` and `-*` wildcards allowed). Everything else
    /// is tunnelled through untouched, e.g. the CDN, media and voice.
    pub intercept: Vec<String>,
    /// Send every outgoing connection through this proxy (`socks5://host:port` or `http://host:port`),
    /// for VPN and zapret users. Direct when unset; applies to new connections without a restart.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream: Option<String>,
    /// UI language (`en`, `ru`); the OS language when unset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Discord clients installed outside the default folders, picked in the installer window.
    /// `launch`, `setup` and the window look in them next to the default places.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub clients: Vec<PathBuf>,
    /// `[phoenix]`: how `phoecord launch --channel phoenix` runs Desktop Phoenix (2.2.8).
    pub phoenix: Phoenix,
    /// One table per plugin id; `enabled` is a key inside it, the rest are the plugin's own settings.
    pub plugins: BTreeMap<String, toml::Table>,
    /// Anything else in the file is kept as it is when the config is saved.
    #[serde(flatten)]
    pub extra: toml::Table,
}

impl Default for Config {
    fn default() -> Self {
        let mut plugins = BTreeMap::new();
        for id in DEFAULT_ON {
            let mut t = toml::Table::new();
            t.insert("enabled".into(), true.into());
            plugins.insert((*id).to_string(), t);
        }
        Config {
            listen: "127.0.0.1:18463".into(),
            intercept: vec![
                "discord.com".into(),
                "canary.discord.com".into(),
                "ptb.discord.com".into(),
                "discordapp.com".into(),
                "gateway.discord.gg".into(),
                "gateway-*.discord.gg".into(),
            ],
            language: None,
            upstream: None,
            clients: Vec::new(),
            phoenix: Phoenix::default(),
            plugins,
            extra: toml::Table::new(),
        }
    }
}

/// Whether `s` is an `upstream` the proxy takes: `socks5://host:port`, `socks5h://host:port` or
/// `http://host:port`, without credentials or a path (the rules of the proxy's own parser, which
/// a test in `phoecord-proxy` holds this to).
pub fn upstream_is_valid(s: &str) -> bool {
    let Some((scheme, rest)) = s.trim().split_once("://") else {
        return false;
    };
    let addr = rest.trim_end_matches('/');
    if addr.contains(['@', '/']) {
        return false;
    }
    let Some((host, port)) = addr.rsplit_once(':') else {
        return false;
    };
    !host.is_empty()
        && port.parse::<u16>().is_ok()
        && ["socks5", "socks5h", "http"]
            .iter()
            .any(|k| scheme.eq_ignore_ascii_case(k))
}

/// `[phoenix]` in `config.toml`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Phoenix {
    /// Which transport a Phoenix launch uses; `phoecord launch --transport` overrides it.
    pub transport: PhoenixTransport,
    /// Other DLLs `phoecord launch` loads into Phoenix after PhoeCord's loader, in this order (for
    /// example another mod the user runs alongside, such as Sunbird's `phoenix.dll`).
    /// `phoecord launch --also-inject` replaces the list for one launch. Empty by default.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub also_inject: Vec<PathBuf>,
    /// Ask the gateway for a full `READY` (every guild with its channels, roles and emojis) by
    /// emptying the guild versions a client sends in `IDENTIFY` (`crate::full_ready`). Phoenix
    /// otherwise gets every guild partial. On by default (owner's ruling, 2026-11-26); `false`
    /// gives a smaller `READY` that plugins cannot read guilds from.
    pub full_ready: bool,
    /// Make `ClientAccessGate`'s reader always answer "no gate" (task 2.4.26;
    /// `hooks::access_gate`, live-verified against real Phoenix 0.1.0.2498, 2026-12-05). On by
    /// default, like `full_ready`. The owner lifted `docs/phase-2/AGENTS.md`'s "no access-gate
    /// bypass" rule for this task specifically (ledger, 2026-12-05).
    pub access_gate: bool,
    /// Gate-only (2.4.30): start Phoenix with the access gate's bypass and no other hook, no
    /// plugins and no proxy. `auto` (the default) does so on a Discord build PhoeCord has no
    /// signature table for, where its other hooks would stay off or miss; `on` always, `off` never.
    /// `phoecord launch --gate-only` and `--full` override it for one launch.
    pub gate_only: GateOnly,
    /// Which Phoenix build `phoecord launch --channel phoenix` starts (2.4.30): `None` (the
    /// default) or `latest` follows `release` (2.4.31; `latest` downloads a newer build before
    /// starting), `installed` is the installed one, a version one of the builds kept beside it
    /// (`…\DiscordPhoenix\phoecord-builds\<version>`). `--build` overrides it for one launch. A
    /// version no longer there starts the installed build.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
    /// The Phoenix release `phoecord launch --channel phoenix` follows when `build` is unset
    /// (2.4.31). `phoecord launch --release` overrides it for one launch.
    pub release: PhoenixRelease,
    /// Let builds kept beside the installed one share its data folders (2.4.30). Off by
    /// default: each kept build runs with `LIBDISCORD_DATA_DIR` = `<build>\data\local` and
    /// `LIBDISCORD_ROAMING_DIR` = `<build>\data\roaming` and signs in once there, because a 2.0.x
    /// build moves the installed 0.1.0.2498's account files on its first start (live,
    /// 2026-12-09). Written only when on, so a config the app saves never turns sharing on, and
    /// the `separate_data = false` that builds before this one wrote is ignored.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub share_data: bool,
}

/// `[phoenix] release`: the Phoenix releases PhoeCord supports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PhoenixRelease {
    #[default]
    Stable,
    Canary,
}

impl PhoenixRelease {
    pub fn name(self) -> &'static str {
        match self {
            PhoenixRelease::Stable => "stable",
            PhoenixRelease::Canary => "canary",
        }
    }
}

/// `[phoenix] gate_only`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GateOnly {
    #[default]
    Auto,
    On,
    Off,
}

impl Default for Phoenix {
    fn default() -> Self {
        Phoenix {
            transport: PhoenixTransport::default(),
            also_inject: Vec::new(),
            full_ready: true,
            access_gate: true,
            gate_only: GateOnly::Auto,
            build: None,
            release: PhoenixRelease::Stable,
            share_data: false,
        }
    }
}

/// `[phoenix] transport` (rulings, 2026-11-26): `auto` picks per launch from the cached signature
/// check; `proxy` and `in-process` force one, for debugging.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PhoenixTransport {
    #[default]
    Auto,
    Proxy,
    InProcess,
}

impl PhoenixTransport {
    pub fn name(self) -> &'static str {
        match self {
            PhoenixTransport::Auto => "auto",
            PhoenixTransport::Proxy => "proxy",
            PhoenixTransport::InProcess => "in-process",
        }
    }
}

pub struct Paths {
    pub config: PathBuf,
    pub data: PathBuf,
}

impl Paths {
    /// `PHOECORD_CONFIG` / `PHOECORD_DATA`, else the OS config and data directories.
    pub fn resolve() -> Paths {
        let config = std::env::var_os("PHOECORD_CONFIG")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                dirs::config_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join("phoecord")
                    .join("config.toml")
            });
        let data = std::env::var_os("PHOECORD_DATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                dirs::data_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join("phoecord")
            });
        Paths { config, data }
    }

    /// `data/plugins/<id>/`
    pub fn plugin_dir(&self, id: &str) -> PathBuf {
        self.data.join("plugins").join(id)
    }
}

impl Config {
    /// Load the config, writing the defaults first if there is none.
    pub fn load_or_init(path: &Path) -> Result<Config> {
        if !path.exists() {
            let c = Config::default();
            c.save(path)?;
            return Ok(c);
        }
        Config::load(path)
    }

    pub fn load(path: &Path) -> Result<Config> {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let config: Config =
            toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
        config.warn_archived();
        Ok(config)
    }

    /// Says once for each archived plugin the file switches on that it stays off (the config is
    /// read again every second).
    fn warn_archived(&self) {
        static SAID: std::sync::Mutex<Vec<&str>> = std::sync::Mutex::new(Vec::new());
        for &(id, why) in phoecord_core::archived::ARCHIVED {
            let on = self
                .plugins
                .get(id)
                .and_then(|t| t.get("enabled"))
                .and_then(|v| v.as_bool());
            let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
            if on == Some(true) && !said.contains(&id) {
                said.push(id);
                tracing::warn!("{id} is archived and stays off: {why}");
            }
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let body = toml::to_string_pretty(self)?;
        let text = format!(
            "# PhoeCord config. Changes apply live (no restart), except `listen`.\n\
             # Plugins: `phoecord plugins`; switch with `phoecord enable NAME` / `phoecord disable NAME`.\n\n{body}"
        );
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Whether a plugin runs: its `enabled` key, else the default (only [`DEFAULT_ON`] are on).
    /// An archived plugin ([`phoecord_core::archived`]) never runs.
    pub fn is_enabled(&self, id: &str) -> bool {
        if phoecord_core::archived::reason(id).is_some() {
            return false;
        }
        self.plugins
            .get(id)
            .and_then(|t| t.get("enabled"))
            .and_then(|v| v.as_bool())
            .unwrap_or_else(|| DEFAULT_ON.contains(&id))
    }

    pub fn set_enabled(&mut self, id: &str, on: bool) -> Result<()> {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            bail!("invalid plugin id {id:?}");
        }
        self.plugins
            .entry(id.to_string())
            .or_default()
            .insert("enabled".into(), on.into());
        Ok(())
    }

    /// Sets one of plugin `id`'s own settings, `key` = `value`, as its settings tab would.
    /// `enabled` is not a setting: [`Config::set_enabled`] switches a plugin.
    pub fn set_plugin_setting(&mut self, id: &str, key: &str, value: toml::Value) -> Result<()> {
        let plain =
            |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !plain(id) {
            bail!("invalid plugin id {id:?}");
        }
        if !plain(key) || key == "enabled" {
            bail!("invalid setting key {key:?}");
        }
        self.plugins
            .entry(id.to_string())
            .or_default()
            .insert(key.to_string(), value);
        Ok(())
    }

    pub fn intercepts(&self, host: &str) -> bool {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        self.intercept.iter().any(|p| host_matches(p, &host))
    }
}

/// A setting value as TOML; `None` for shapes a setting never has (a map, `null`, a float that
/// is not finite, an integer past `i64`).
pub fn toml_of(v: &phoecord_core::Val) -> Option<toml::Value> {
    use phoecord_core::Val;
    Some(match v {
        Val::Bool(b) => toml::Value::Boolean(*b),
        Val::Int(i) => toml::Value::Integer(*i),
        Val::Big(i) => toml::Value::Integer(i64::try_from(*i).ok()?),
        Val::Float(f) if f.is_finite() => toml::Value::Float(*f),
        Val::Str(s) => toml::Value::String(s.clone()),
        Val::List(items) => toml::Value::Array(items.iter().map(toml_of).collect::<Option<_>>()?),
        _ => return None,
    })
}

/// `discord.com`, `*.discord.com` (subdomains only) or `gateway-*.discord.gg` (one label wildcard).
pub fn host_matches(pattern: &str, host: &str) -> bool {
    let p = pattern.to_ascii_lowercase();
    if let Some(suffix) = p.strip_prefix("*.") {
        return host.ends_with(&format!(".{suffix}"));
    }
    if let Some((pre, post)) = p.split_once('*') {
        return host.len() > pre.len() + post.len()
            && host.starts_with(pre)
            && host.ends_with(post)
            && !host[pre.len()..host.len() - post.len()].contains('.');
    }
    p == host
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("phoecord-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn an_archived_plugin_never_runs() {
        // The list is empty now; whatever is added to it later stays off.
        for (id, _) in phoecord_core::archived::ARCHIVED {
            let mut config = Config::default();
            config.set_enabled(id, true).unwrap();
            assert!(!config.is_enabled(id), "{id}");
        }
    }

    #[test]
    fn host_patterns() {
        assert!(host_matches("discord.com", "discord.com"));
        assert!(!host_matches("discord.com", "cdn.discord.com"));
        assert!(host_matches("*.discord.com", "canary.discord.com"));
        assert!(!host_matches("*.discord.com", "discord.com"));
        assert!(host_matches(
            "gateway-*.discord.gg",
            "gateway-us-east1-c.discord.gg"
        ));
        assert!(!host_matches(
            "gateway-*.discord.gg",
            "gateway-x.evil.discord.gg"
        ));
        let c = Config::default();
        assert!(c.intercepts("Gateway.Discord.gg."));
        assert!(!c.intercepts("cdn.discordapp.com"));
        assert!(!c.intercepts("media.discordapp.net"));
    }

    #[test]
    fn upstreams_are_host_and_port_with_a_known_scheme() {
        for ok in [
            "socks5://127.0.0.1:1080",
            "SOCKS5H://[::1]:1080",
            " http://proxy.local:8080/ ",
        ] {
            assert!(upstream_is_valid(ok), "{ok:?}");
        }
        for bad in [
            "",
            "127.0.0.1:1080",
            "ftp://h:1",
            "socks5://h",
            "socks5://:1",
            "socks5://h:x",
            "socks5://h:70000",
            "http://u:p@h:1",
            "http://h:1/path",
        ] {
            assert!(!upstream_is_valid(bad), "{bad:?}");
        }
    }

    #[test]
    fn defaults_and_toggles_roundtrip() {
        let mut c = Config::default();
        assert!(c.is_enabled("no_track"));
        assert!(!c.is_enabled("message_logger"));
        c.set_enabled("message_logger", true).unwrap();
        assert!(c.set_enabled("../x", true).is_err());
        let text = toml::to_string_pretty(&c).unwrap();
        let back: Config = toml::from_str(&text).unwrap();
        assert!(back.is_enabled("message_logger") && back.is_enabled("no_track"));
        // A config that leaves things out gets the defaults.
        let sparse: Config = toml::from_str("[plugins.unindent]\nenabled = true\n").unwrap();
        assert!(sparse.is_enabled("no_track") && sparse.is_enabled("unindent"));
        assert_eq!(sparse.listen, Config::default().listen);
        // An explicit `enabled = false` beats the default.
        let off: Config = toml::from_str("[plugins.no_track]\nenabled = false\n").unwrap();
        assert!(!off.is_enabled("no_track"));
    }

    #[test]
    fn a_removed_plugin_section_still_loads_and_is_kept() {
        // QuickDelete was removed: a config that still names it loads, nothing reads it.
        let c: Config = toml::from_str(
            "[plugins.quick_delete]\nenabled = true\nshowSuccessToast = true\n[plugins.unindent]\nenabled = true\n",
        )
        .unwrap();
        assert!(c.is_enabled("unindent"));
        assert!(c.plugins.contains_key("quick_delete"));
    }

    #[test]
    fn save_keeps_unknown_sections_and_plugin_settings() {
        let dir = temp("cfg-keep");
        let path = dir.join("config.toml");
        std::fs::write(
            &path,
            "future = 7\nlanguage = \"ru\"\n[plugins.fake_nitro]\nemoji_size = 64\n[other]\nx = 1\n",
        )
        .unwrap();
        let mut c = Config::load_or_init(&path).unwrap();
        assert_eq!(c.language.as_deref(), Some("ru"));
        c.set_enabled("fake_nitro", true).unwrap();
        c.save(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("future = 7"), "{text}");
        assert!(text.contains("[other]"), "{text}");
        assert!(text.contains("emoji_size = 64"), "{text}");
        let back = Config::load(&path).unwrap();
        assert!(back.is_enabled("fake_nitro"));
        assert_eq!(
            back.plugins["fake_nitro"]["emoji_size"].as_integer(),
            Some(64)
        );
    }

    #[test]
    fn the_phoenix_transport_is_auto_unless_set() {
        let c = Config::default();
        assert_eq!(c.phoenix.transport, PhoenixTransport::Auto);
        // Written out, so the key is there to edit.
        let text = toml::to_string_pretty(&c).unwrap();
        assert!(text.contains("[phoenix]\ntransport = \"auto\""), "{text}");
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back.phoenix, c.phoenix);
        for (value, want) in [
            ("proxy", PhoenixTransport::Proxy),
            ("in-process", PhoenixTransport::InProcess),
        ] {
            let c: Config =
                toml::from_str(&format!("[phoenix]\ntransport = \"{value}\"\n")).unwrap();
            assert_eq!(c.phoenix.transport, want);
            assert_eq!(want.name(), value);
        }
        let c: Config =
            toml::from_str("[phoenix]\nalso_inject = ['C:\\Sunbird\\phoenix.dll']\n").unwrap();
        assert_eq!(
            c.phoenix.also_inject,
            [PathBuf::from("C:\\Sunbird\\phoenix.dll")]
        );
        assert_eq!(c.phoenix.transport, PhoenixTransport::Auto);
        assert!(c.phoenix.full_ready, "on unless set");
        assert!(c.phoenix.access_gate, "on unless set");
        assert!(!c.phoenix.share_data, "off unless set");
        // What builds before 2.4.30's fix wrote is ignored, and an off switch is never written.
        let old: Config = toml::from_str(
            "[phoenix]
separate_data = false
",
        )
        .unwrap();
        assert!(!old.phoenix.share_data);
        assert!(!toml::to_string(&old).unwrap().contains("share_data"));
        let on: Config = toml::from_str(
            "[phoenix]
share_data = true
",
        )
        .unwrap();
        assert!(toml::to_string(&on).unwrap().contains("share_data = true"));
        assert_eq!(c.phoenix.gate_only, GateOnly::Auto);
        assert_eq!(c.phoenix.build, None);
        let off: Config = toml::from_str(
            "[phoenix]
full_ready = false
access_gate = false
",
        )
        .unwrap();
        assert!(!off.phoenix.full_ready);
        assert!(!off.phoenix.access_gate);
        // An old config without the table, or an empty one, is `auto`.
        let old: Config = toml::from_str("listen = \"127.0.0.1:1\"\n[phoenix]\n").unwrap();
        assert_eq!(old.phoenix.transport, PhoenixTransport::Auto);
        assert!(toml::from_str::<Config>("[phoenix]\ntransport = \"fast\"\n").is_err());
    }

    #[test]
    fn broken_file_is_an_error_and_missing_file_gets_defaults() {
        let dir = temp("cfg-broken");
        let path = dir.join("config.toml");
        let c = Config::load_or_init(&path).unwrap();
        assert!(path.exists() && c.is_enabled("no_track"));
        std::fs::write(&path, "listen = [").unwrap();
        assert!(Config::load(&path).is_err());
    }
}
