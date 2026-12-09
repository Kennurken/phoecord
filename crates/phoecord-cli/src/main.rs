//! `phoecord`: command line front end. Thin: every command calls library code.
//!
//! Every user-facing string comes from the `.ftl` bundles of `phoecord-i18n` through one `Localizer`.

mod catalog;
mod check;
mod detach;
mod dev;
mod help;
mod log;
mod selftest;
mod signatures;
mod sigs;
mod theme;
mod upgrade;

use anyhow::{Context, Result};
use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
use phoecord_i18n::{Args, Localizer, Resolved, resolve_language};
use phoecord_installer::launch::Occupant;
use phoecord_installer::log::Step;
use phoecord_installer::shortcut::Outcome;
use phoecord_installer::uninstall::Kept;
use phoecord_plugin_runtime::Chain;
use phoecord_plugin_runtime::package::PackageSet;
use phoecord_plugin_runtime::wasm::WasmRuntime;
use phoecord_proxy::config::{Config, Paths, PhoenixTransport};
use phoecord_proxy::{Proxy, ca, server, trust};
use std::path::Path;
use std::time::{Duration, Instant};

/// Help texts are set at run time by `help::localize`: clap wants `&'static str` here.
#[derive(Parser)]
#[command(
    name = "phoecord",
    version,
    disable_help_flag = true,
    disable_version_flag = true,
    disable_help_subcommand = true
)]
struct Cli {
    #[arg(long, global = true, value_name = "CODE")]
    lang: Option<String>,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

/// The Discord channels `--channel` accepts.
#[derive(Clone, Copy, clap::ValueEnum)]
enum ChannelArg {
    Stable,
    Ptb,
    Canary,
    Phoenix,
}

impl From<ChannelArg> for phoecord_installer::Channel {
    fn from(c: ChannelArg) -> Self {
        match c {
            ChannelArg::Stable => Self::Stable,
            ChannelArg::Ptb => Self::Ptb,
            ChannelArg::Canary => Self::Canary,
            ChannelArg::Phoenix => Self::Phoenix,
        }
    }
}

/// `--transport`: how a Desktop Phoenix launch carries its traffic (2.2.8).
#[derive(Clone, Copy, clap::ValueEnum)]
enum TransportArg {
    Auto,
    Proxy,
    InProcess,
}

impl From<TransportArg> for PhoenixTransport {
    fn from(t: TransportArg) -> Self {
        match t {
            TransportArg::Auto => Self::Auto,
            TransportArg::Proxy => Self::Proxy,
            TransportArg::InProcess => Self::InProcess,
        }
    }
}

/// What `launch` was asked to start: an explicit command, or a channel (none: the only client).
struct Launch {
    command: Vec<String>,
    channel: Option<phoecord_installer::Channel>,
    /// `--transport`; `None`: `[phoenix] transport` from the config.
    transport: Option<PhoenixTransport>,
    /// `--also-inject`; empty: `[phoenix] also_inject` from the config.
    also_inject: Vec<std::path::PathBuf>,
}

#[derive(Subcommand)]
enum Cmd {
    Run,
    Launch {
        #[arg(
            long,
            value_enum,
            conflicts_with = "command",
            hide_possible_values = true
        )]
        channel: Option<ChannelArg>,
        #[arg(
            long,
            value_enum,
            conflicts_with = "command",
            hide_possible_values = true
        )]
        transport: Option<TransportArg>,
        /// Another DLL to load into Discord Phoenix after PhoeCord's loader (repeat for more), for
        /// a mod you run alongside, such as Sunbird's phoenix.dll. Replaces `[phoenix] also_inject`.
        #[arg(long, value_name = "DLL", conflicts_with = "command")]
        also_inject: Vec<std::path::PathBuf>,
        /// First wait for this process to end: how the loader restarts the client it is in.
        #[arg(long, value_name = "PID", hide = true)]
        after_exit: Option<u32>,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<String>,
    },
    Setup {
        #[arg(long)]
        accept_terms: bool,
        #[arg(long, value_enum, hide_possible_values = true)]
        channel: Option<ChannelArg>,
        #[arg(long)]
        loader: bool,
    },
    Uninstall,
    Stop,
    Upgrade,
    Trust,
    Untrust,
    Plugins,
    Install {
        target: String,
        #[arg(long)]
        yes: bool,
    },
    Update {
        id: Option<String>,
        #[arg(long)]
        yes: bool,
    },
    Remove {
        id: String,
    },
    Catalog,
    Enable {
        name: String,
    },
    Disable {
        name: String,
    },
    Toggle {
        name: String,
    },
    Log {
        #[arg(short, default_value_t = 20)]
        n: usize,
    },
    ImportVencord {
        #[arg(long, value_name = "FILE")]
        path: Option<std::path::PathBuf>,
    },
    Selftest,
    Check {
        exe: std::path::PathBuf,
        #[arg(long, value_name = "DIR", default_value = "signatures")]
        signatures: std::path::PathBuf,
        #[arg(long)]
        no_addresses: bool,
    },
    Sigs {
        exe: std::path::PathBuf,
        #[arg(long)]
        no_addresses: bool,
    },
    Paths,
    Signatures {
        #[command(subcommand)]
        cmd: signatures::SignaturesCmd,
    },
    Theme {
        #[command(subcommand)]
        cmd: theme::ThemeCmd,
    },
    Dev {
        #[command(subcommand)]
        cmd: dev::DevCmd,
    },
}

/// A message with `{ $name }` variables, from `(name, value)` pairs.
fn tf(l: &Localizer, key: &str, vars: &[(&str, &str)]) -> String {
    let mut a = Args::new();
    for (k, v) in vars {
        a.set(*k, v.to_string());
    }
    l.t_args(key, &a)
}

fn chain() -> Chain {
    Chain::new(phoecord_plugins::builtin())
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("PHOECORD_LOG")
                .unwrap_or_else(|_| "phoecord_proxy=info,phoecord=info".into()),
        )
        .with_target(false)
        .init();
    let paths = Paths::resolve();
    // The language is needed before clap runs, so that `--help` is already translated.
    let raw: Vec<String> = std::env::args().collect();
    let resolved = language(&paths, help::lang_from_args(&raw).as_deref());
    let l10n = Localizer::new(&resolved.lang);
    for w in &resolved.warnings {
        eprintln!("{}: {w}", l10n.t("cli-warning-prefix"));
    }
    let matches = help::localize(Cli::command(), &l10n).get_matches();
    let cli = Cli::from_arg_matches(&matches).unwrap_or_else(|e| e.exit());
    if let Err(e) = dispatch(cli, paths, &resolved, &l10n) {
        eprintln!(
            "{}: {}",
            l10n.t("cli-error-prefix"),
            describe_error(&e, &l10n)
        );
        std::process::exit(1);
    }
}

/// The error chain as one line; a few known errors get their localized text.
fn describe_error(e: &anyhow::Error, l10n: &Localizer) -> String {
    if let Some(c) = e.downcast_ref::<phoecord_installer::launch::ChooseError>() {
        use phoecord_installer::launch::ChooseError;
        return match c {
            ChooseError::NotInstalled(phoecord_installer::Channel::Phoenix) => {
                l10n.t("cli-err-phoenix-not-installed")
            }
            ChooseError::NotInstalled(ch) => tf(
                l10n,
                "cli-err-channel-not-installed",
                &[("channel", ch.name())],
            ),
            ChooseError::Several(list) => {
                let list: Vec<String> = list
                    .iter()
                    .map(|(ch, root)| format!("  --channel {:<6} {}", ch.name(), root.display()))
                    .collect();
                tf(
                    l10n,
                    "cli-err-several-clients",
                    &[(
                        "list",
                        &list.join(
                            "
",
                        ),
                    )],
                )
            }
        };
    }
    if e.downcast_ref::<phoecord_installer::launch::NoDiscord>()
        .is_some()
    {
        let key = if cfg!(windows) {
            "cli-err-no-discord-windows"
        } else if cfg!(target_os = "macos") {
            "cli-err-no-discord-macos"
        } else {
            "cli-err-no-discord-linux"
        };
        return l10n.t(key);
    }
    format!("{e:#}")
}

fn dispatch(cli: Cli, paths: Paths, resolved: &Resolved, l10n: &Localizer) -> Result<()> {
    // No subcommand: say what this is and start nothing. Autostart, shortcuts and the installer
    // window all pass `run` or `launch` explicitly, so this is only someone opening the program.
    let Some(cmd) = cli.cmd else {
        println!("{}", l10n.t("cli-intro").trim_end());
        return Ok(());
    };
    // A shortcut, autostart or double click gives `run` and `launch` a console window of their own:
    // they start again without one (`detach`).
    if matches!(cmd, Cmd::Run | Cmd::Launch { .. }) && detach::relaunch_hidden(&paths.data) {
        return Ok(());
    }
    match cmd {
        Cmd::Run => runtime()?.block_on(run(paths, None, l10n, lang_flag(resolved))),
        Cmd::Launch {
            command,
            channel,
            transport,
            also_inject,
            after_exit,
        } => {
            if let Some(pid) = after_exit {
                wait_for_old_client(pid);
            }
            let launch = Launch {
                command,
                channel: channel.map(Into::into),
                transport: transport.map(Into::into),
                also_inject,
            };
            runtime()?.block_on(run(paths, Some(launch), l10n, lang_flag(resolved)))
        }
        Cmd::Setup {
            accept_terms,
            channel,
            loader,
        } => setup(
            &paths,
            l10n,
            &resolved.lang,
            accept_terms,
            channel.map(Into::into),
            loader,
        ),
        Cmd::Uninstall => uninstall(l10n),
        Cmd::Stop => upgrade::stop(l10n),
        Cmd::Upgrade => upgrade::run(&paths, l10n),
        Cmd::Trust => {
            let ca = ca::Authority::load_or_create(&paths.data)?;
            trust::install(&ca.ca_pem_path)
        }
        Cmd::Untrust => trust::uninstall(),
        Cmd::Plugins => plugins(&paths, l10n),
        Cmd::Install { target, yes } => catalog::install(&paths, l10n, &target, yes),
        Cmd::Update { id, yes } => catalog::update(&paths, l10n, id.as_deref(), yes),
        Cmd::Remove { id } => catalog::remove(&paths, l10n, &id),
        Cmd::Catalog => catalog::list(&paths, l10n),
        Cmd::Enable { name } => switch(&paths, &name, Some(true), l10n),
        Cmd::Disable { name } => switch(&paths, &name, Some(false), l10n),
        Cmd::Toggle { name } => switch(&paths, &name, None, l10n),
        Cmd::Log { n } => log::run(&paths, n, l10n),
        Cmd::ImportVencord { path } => import_vencord(&paths, path, l10n),
        Cmd::Dev { cmd } => dev::run(cmd, &paths, l10n),
        Cmd::Signatures { cmd } => signatures::run(cmd, l10n),
        Cmd::Theme { cmd } => theme::run(cmd, l10n),
        Cmd::Selftest => runtime()?.block_on(selftest::run(paths, l10n)),
        Cmd::Check {
            exe,
            signatures,
            no_addresses,
        } => check::run(&exe, &signatures, !no_addresses, l10n),
        Cmd::Sigs { exe, no_addresses } => sigs::run(&exe, !no_addresses, l10n),
        Cmd::Paths => {
            for (key, p) in [
                ("cli-paths-config", paths.config.clone()),
                ("cli-paths-ca", paths.data.join("ca.pem")),
                ("cli-paths-plugins", paths.data.join("plugins")),
            ] {
                println!("{}", paths_line(&l10n.t(key), &p.display().to_string()));
            }
            let extra = Config::load(&paths.config)
                .map(|c| c.clients)
                .unwrap_or_default();
            // Phoenix is a Windows client: elsewhere its line would only show a Windows path.
            if cfg!(windows) {
                println!(
                    "{}",
                    phoenix_line(l10n, &phoecord_installer::discover::discover_with(&extra))
                );
            }
            let source = l10n.t(&format!("lang-source-{}", resolved.source.id()));
            println!(
                "{}",
                paths_line(
                    &l10n.t("cli-paths-language"),
                    &format!("{} ({source})", l10n.language())
                )
            );
            Ok(())
        }
    }
}

/// The `phoecord paths` line for Desktop Phoenix: its install folder and build, or that it was
/// not found.
fn phoenix_line(l10n: &Localizer, clients: &[phoecord_installer::discover::Client]) -> String {
    let value = match clients
        .iter()
        .find(|c| c.channel == phoecord_installer::Channel::Phoenix)
    {
        Some(c) => match &c.version {
            Some(v) => format!("{} ({v})", c.root.display()),
            None => c.root.display().to_string(),
        },
        None => l10n.t("cli-paths-phoenix-missing"),
    };
    paths_line(&l10n.t("cli-paths-phoenix"), &value)
}

fn paths_line(label: &str, value: &str) -> String {
    let pad = 10usize.saturating_sub(label.chars().count());
    format!("{label}{}{value}", " ".repeat(pad))
}

/// `--lang`, then `language` in config.toml (read without creating the file), then the OS.
fn language(paths: &Paths, flag: Option<&str>) -> Resolved {
    let cfg = if paths.config.exists() {
        Config::load(&paths.config).ok().and_then(|c| c.language)
    } else {
        None
    };
    resolve_language(
        flag,
        cfg.as_deref(),
        phoecord_i18n::detect_os_language().as_deref(),
    )
}

fn runtime() -> Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Runtime::new()?)
}

/// The warning for `run` and `launch` when the CA they load is not in the OS trust stores.
fn ca_warning(ca_pem: &std::path::Path, l10n: &Localizer) -> Option<String> {
    phoecord_installer::ca::is_untrusted(&phoecord_installer::system::RealSystem, ca_pem).then(
        || {
            tf(
                l10n,
                "cli-warn-ca-untrusted",
                &[("path", &ca_pem.display().to_string())],
            )
        },
    )
}

/// Put the loader DLL back into the newest build of every client the user opted in for (Discord
/// moves to a new `app-x.y.z` folder on each update). Never fails the caller: problems are logged.
fn reconcile_loader(l10n: &Localizer) {
    use phoecord_installer::loader::{self, Outcome};
    let Ok(env) = phoecord_installer::system::Env::system() else {
        return;
    };
    for r in loader::ensure_loader(&env, &loader::default_source(&env)) {
        match &r.outcome {
            Outcome::UpToDate { .. } | Outcome::Unsupported(_) => {}
            Outcome::Installed { .. } => {
                tracing::info!("{}", loader_line(l10n, &r.channel, &r.outcome))
            }
            _ => tracing::warn!("{}", loader_line(l10n, &r.channel, &r.outcome)),
        }
    }
}

/// What happened to the loader of Discord `channel`, in words.
fn loader_line(
    l10n: &Localizer,
    channel: &str,
    outcome: &phoecord_installer::loader::Outcome,
) -> String {
    use phoecord_installer::loader::Outcome;
    let (key, path) = match outcome {
        Outcome::Unsupported(_) => return l10n.t("cli-loader-unsupported"),
        Outcome::Installed { path } => ("cli-loader-installed", path),
        Outcome::UpToDate { path } => ("cli-loader-up-to-date", path),
        Outcome::Foreign { path } => ("cli-loader-foreign", path),
        Outcome::SourceMissing { source } => ("cli-loader-source-missing", source),
        Outcome::NoBuild { client_dir } => ("cli-loader-no-build", client_dir),
        // No channel: install.log itself could not be read.
        Outcome::Failed(why) if channel.is_empty() => {
            return tf(l10n, "cli-loader-check-failed", &[("why", why)]);
        }
        Outcome::Failed(why) => {
            return tf(
                l10n,
                "cli-loader-failed",
                &[("channel", channel), ("why", why)],
            );
        }
    };
    tf(
        l10n,
        key,
        &[("channel", channel), ("path", &path.display().to_string())],
    )
}

/// The language when it came from `--lang`, for `Host::t` (the config and the OS are read live).
fn lang_flag(resolved: &Resolved) -> Option<String> {
    (resolved.source == phoecord_i18n::Source::Flag).then(|| resolved.lang.clone())
}

async fn run(
    paths: Paths,
    launch: Option<Launch>,
    l10n: &Localizer,
    lang_flag: Option<String>,
) -> Result<()> {
    // Autostart's `run` is the moment to install a downloaded PhoeCord update (2.4.5): nothing is
    // running through it yet. `launch` never updates, a client is about to start.
    if launch.is_none() && upgrade::at_run_start(&paths, l10n) {
        return Ok(());
    }
    // `run` is what autostart starts and `launch` starts the client: both keep the loader in place,
    // before Discord can load the DLL.
    reconcile_loader(l10n);
    let cfg = Config::load_or_init(&paths.config)?;
    let listen = cfg.listen.clone();
    // Pick the client (and for Phoenix its transport) before anything starts: a wrong or missing
    // choice must change nothing.
    let mut client_start = match &launch {
        Some(l) => {
            let start = client_start(l, &cfg, &paths, &listen, l10n)?;
            // In-process: no proxy process at all, not even an idle one (2.2.8).
            if let ClientStart::InProcess(s) = &start {
                return start_injected(s, l10n).map(drop);
            }
            Some(start)
        }
        None => None,
    };
    if client_start.is_some() {
        match phoecord_installer::launch::probe_proxy(&listen) {
            Occupant::PhoeCord(version) => {
                if let Some(start) = client_start.take() {
                    return reuse_proxy(start, &listen, &version, l10n);
                }
            }
            Occupant::Other => {
                anyhow::bail!(tf(l10n, "cli-err-port-taken", &[("listen", &listen)]))
            }
            Occupant::Nobody => {}
        }
    }
    let proxy = Proxy::new(paths, cfg, chain(), false)?;
    proxy.publish_dev_token()?;
    proxy.shared.set_language_flag(lang_flag);
    phoecord_plugins::register_strings(&proxy.shared.strings);
    // 2.3.18: on the proxy transport the client's message menu runs plugins here, so
    // PictureInPicture's window is opened by this process (on Windows; elsewhere it says no).
    phoecord_plugins::outside::set_player(phoecord_loader::video_window::open);
    if let Some(w) = ca_warning(&proxy.paths.data.join("ca.pem"), l10n) {
        eprintln!("{w}");
    }
    // WASM plugin packages in `<data>/plugins/<id>/`: loaded now, and again on every folder scan.
    match WasmRuntime::new() {
        Ok(rt) => proxy.watch_packages(
            PackageSet::new(rt, proxy.paths.data.join("plugins"))
                .with_strings(proxy.shared.strings.clone()),
        ),
        Err(e) => tracing::warn!("WASM plugins are off: {e:#}"),
    }
    proxy.spawn_reloader();
    // The loader inside the client reports here (Windows only; elsewhere this does nothing).
    // Its message-menu hook (2.3.5) lists and runs plugin entries through this proxy's chain.
    phoecord_proxy::ipc::set_ui(proxy.clone());
    phoecord_proxy::ipc::spawn(proxy.paths.config.clone());
    let listener = server::bind(&listen)
        .await
        .with_context(|| tf(l10n, "cli-err-listen", &[("listen", &listen)]))?;
    tracing::info!(
        "{}",
        tf(
            l10n,
            "cli-listening",
            &[
                ("listen", &listen),
                ("plugins", &proxy.chain.enabled_ids().join(", "))
            ]
        )
    );
    let mut server = tokio::spawn(server::serve(proxy.clone(), listener));

    if let Some(ClientStart::Injected(s)) = &client_start {
        let pid = start_injected(s, l10n)?;
        let started = Instant::now();
        // This proxy serves the Phoenix it started: it stops when that Phoenix ends, however it
        // ends (closed, crashed, killed in Task Manager), like a launch of an Electron client.
        let exited =
            tokio::task::spawn_blocking(move || phoecord_installer::phoenix::wait_exit(pid));
        tokio::select! {
            r = &mut server => return r?,
            _ = interrupted() => return Ok(()),
            w = exited => match w.map_err(anyhow::Error::from).and_then(|r| r) {
                Ok(code) if started.elapsed() >= Duration::from_secs(15) => {
                    tracing::info!(
                        "{}",
                        tf(l10n, "cli-client-exited", &[("status", &format!("exit code: {code}"))])
                    );
                    return Ok(());
                }
                // Exited at once: handed over to a Phoenix that was already running.
                Ok(code) => tracing::info!(
                    "{}",
                    tf(l10n, "cli-launcher-exited", &[("status", &format!("exit code: {code}"))])
                ),
                Err(e) => tracing::warn!("cannot follow Discord Phoenix: {e:#}"),
            },
        }
        tokio::select! {
            r = server => r??,
            _ = interrupted() => {}
        }
        return Ok(());
    }
    if let Some(ClientStart::Command(cmd)) = client_start {
        tracing::info!(
            "{}",
            tf(
                l10n,
                "cli-starting",
                &[("program", &format!("{:?}", cmd.get_program()))]
            )
        );
        let started = Instant::now();
        let mut child = tokio::process::Command::from(cmd)
            .spawn()
            .with_context(|| l10n.t("cli-err-start-discord"))?;
        tokio::select! {
            status = child.wait() => {
                let status = status?.to_string();
                // Launchers (Update.exe, flatpak) hand off and exit at once: keep serving then.
                if started.elapsed() < Duration::from_secs(15) {
                    tracing::info!("{}", tf(l10n, "cli-launcher-exited", &[("status", &status)]));
                    tokio::select! {
                        r = server => r??,
                        _ = interrupted() => {}
                    }
                } else {
                    tracing::info!("{}", tf(l10n, "cli-client-exited", &[("status", &status)]));
                }
            }
            _ = interrupted() => {}
        }
        return Ok(());
    }
    tokio::select! {
        r = server => r??,
        _ = interrupted() => {}
    }
    Ok(())
}

/// `--after-exit`: returns once the client that asked for the restart is gone. One that is
/// already gone cannot be waited for, which is the same thing. The pause lets its single-instance
/// lock, and the proxy of its own launch, go too.
fn wait_for_old_client(pid: u32) {
    if let Err(e) = phoecord_installer::phoenix::wait_exit(pid) {
        tracing::debug!("not waiting for process {pid}: {e:#}");
    }
    std::thread::sleep(Duration::from_secs(2));
}

/// Ctrl+C. Without a console (started by the installer window) there is no Ctrl+C to wait for and
/// `ctrl_c()` may fail at once: then this never resolves, so the proxy keeps serving instead of
/// exiting the moment it started.
async fn interrupted() {
    if tokio::signal::ctrl_c().await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// A PhoeCord proxy already serves `listen` (autostart, another `launch`): only start the client.
fn reuse_proxy(start: ClientStart, listen: &str, version: &str, l10n: &Localizer) -> Result<()> {
    println!(
        "{}",
        tf(
            l10n,
            "cli-proxy-reused",
            &[("listen", listen), ("version", version)]
        )
    );
    match start {
        ClientStart::Command(mut cmd) => {
            cmd.spawn()
                .with_context(|| l10n.t("cli-err-start-discord"))?;
            Ok(())
        }
        ClientStart::Injected(s) | ClientStart::InProcess(s) => start_injected(&s, l10n).map(drop),
    }
}
/// How `launch` starts the client.
enum ClientStart {
    /// A plain process (Electron clients, an explicit command, Phoenix without the loader).
    Command(std::process::Command),
    /// Phoenix on the proxy transport, with the loader injected for the UI.
    Injected(phoecord_installer::phoenix::Injected),
    /// Phoenix in-process: the loader runs the plugin chain and no proxy is started.
    InProcess(phoecord_installer::phoenix::Injected),
}

/// The client `launch` starts and, for Desktop Phoenix, the transport it gets (2.2.8).
fn client_start(
    l: &Launch,
    cfg: &Config,
    paths: &Paths,
    listen: &str,
    l10n: &Localizer,
) -> Result<ClientStart> {
    use phoecord_installer::{Channel, phoenix};
    let clients = phoecord_installer::discover::discover_with(&cfg.clients);
    let is_phoenix = l.command.is_empty() && l.channel == Some(Channel::Phoenix);
    if !is_phoenix {
        // Only Phoenix has another transport; `auto` and `proxy` are what every other client gets.
        if l.transport == Some(PhoenixTransport::InProcess) {
            anyhow::bail!(l10n.t("cli-err-transport-phoenix-only"));
        }
        return Ok(ClientStart::Command(phoecord_installer::launch::command(
            &l.command, l.channel, &clients, listen,
        )?));
    }
    let mut client = phoecord_installer::launch::choose(&clients, l.channel)?;
    if apply_staged_build(&paths.data, &client.root, l10n) {
        // The executable may have a new name or version: find it again.
        let clients = phoecord_installer::discover::discover_with(&cfg.clients);
        client = phoecord_installer::launch::choose(&clients, l.channel)?;
    }
    let env = phoecord_installer::system::Env::system()?;
    let loader = phoecord_installer::loader::default_source(&env);
    let signatures = cfg!(windows)
        .then(|| std::env::var_os("LOCALAPPDATA"))
        .and_then(phoecord_loader::signatures::default_dir);
    let cache = paths.data.join(phoenix::CACHE_FILE);
    let inputs = phoenix::Inputs {
        os: env.os,
        requested: l.transport.unwrap_or(cfg.phoenix.transport),
        exe: &client.exe,
        loader: &loader,
        signatures: signatures.as_deref(),
        cache: &cache,
    };
    let choice = phoenix::choose(&inputs, &mut phoenix::DiskProbe::default())
        .map_err(|e| anyhow::anyhow!(unavailable_line(l10n, &e)))?;
    println!("{}", choice_line(l10n, &choice));
    if let Some(e) = &choice.cache_error {
        eprintln!("{}", tf(l10n, "cli-phoenix-cache-failed", &[("why", e)]));
    }
    let in_process = choice.mode == phoecord_loader::choice::Mode::InProcess;
    let proxy = (!in_process).then_some(listen);
    let also = if l.also_inject.is_empty() {
        &cfg.phoenix.also_inject
    } else {
        &l.also_inject
    };
    // A wrong path must stop the launch, not start Phoenix without the mod the user counts on.
    if let Some(missing) = also.iter().find(|p| !p.is_file()) {
        anyhow::bail!(tf(
            l10n,
            "cli-err-also-inject-missing",
            &[("path", &missing.display().to_string())]
        ));
    }
    Ok(
        match (
            phoenix::injected(&client, &choice, proxy, &cache, also),
            in_process,
        ) {
            (Some(s), true) => ClientStart::InProcess(s),
            (Some(s), false) => ClientStart::Injected(s),
            (None, _) => {
                ClientStart::Command(phoecord_installer::launch::client_command(&client, listen))
            }
        },
    )
}

/// Installs the supported Discord build the PhoeCord app downloaded (2.4.22) before Phoenix
/// starts; `true` when it went in. A failure is printed and the installed build starts as it is.
fn apply_staged_build(data: &Path, app: &Path, l10n: &Localizer) -> bool {
    use phoecord_installer::discord_build::{Applied, apply};
    match apply(data, app) {
        Ok(Applied::Installed(v)) => {
            println!(
                "{}",
                tf(l10n, "cli-discord-build-installed", &[("version", &v)])
            );
            true
        }
        Ok(Applied::Running(v)) => {
            eprintln!(
                "{}",
                tf(l10n, "cli-discord-build-running", &[("version", &v)])
            );
            false
        }
        Ok(Applied::Nothing | Applied::Kept(_)) => false,
        Err(e) => {
            eprintln!(
                "{}",
                tf(
                    l10n,
                    "cli-discord-build-failed",
                    &[("why", &format!("{e:#}"))]
                )
            );
            false
        }
    }
}

/// The line `launch` prints about Phoenix's transport.
fn choice_line(l10n: &Localizer, c: &phoecord_installer::phoenix::Choice) -> String {
    use phoecord_installer::phoenix::Why;
    let why = match &c.why {
        Why::Forced => l10n.t("cli-phoenix-why-forced"),
        Why::NotWindows => l10n.t("cli-phoenix-why-not-windows"),
        Why::NoLoader(p) => tf(
            l10n,
            "cli-phoenix-why-no-loader",
            &[("path", &p.display().to_string())],
        ),
        Why::NoSignatures => l10n.t("cli-phoenix-why-no-signatures"),
        Why::CheckFailed(e) => tf(l10n, "cli-phoenix-why-check-failed", &[("why", e)]),
        Why::MarkedFailed => l10n.t("cli-phoenix-why-marked-failed"),
        Why::Cached => l10n.t("cli-phoenix-why-cached"),
        Why::Checked => l10n.t("cli-phoenix-why-checked"),
    };
    let key = match c.mode {
        phoecord_loader::choice::Mode::InProcess => "cli-phoenix-in-process",
        phoecord_loader::choice::Mode::Proxy => "cli-phoenix-proxy",
    };
    let mut line = tf(l10n, key, &[("why", &why)]);
    if !c.missing.is_empty() {
        line.push_str(&tf(
            l10n,
            "cli-phoenix-missing",
            &[("list", &c.missing.join("; "))],
        ));
    }
    line
}

/// Why `--transport in-process` cannot run here, in words.
fn unavailable_line(l10n: &Localizer, e: &phoecord_installer::phoenix::Unavailable) -> String {
    use phoecord_installer::phoenix::Why;
    match &e.0 {
        Why::NoLoader(p) => tf(
            l10n,
            "cli-err-in-process-no-loader",
            &[("path", &p.display().to_string())],
        ),
        _ => l10n.t("cli-err-in-process-windows-only"),
    }
}

/// Start Phoenix with the loader injected (`phoecord_loader::inject`, 2.1.7).
/// Starts Phoenix with the loader injected; returns its process id.
fn start_injected(s: &phoecord_installer::phoenix::Injected, l10n: &Localizer) -> Result<u32> {
    let pid =
        phoecord_installer::phoenix::spawn(s).with_context(|| l10n.t("cli-err-start-discord"))?;
    println!(
        "{}",
        tf(
            l10n,
            "cli-phoenix-started",
            &[
                ("pid", &pid.to_string()),
                ("dll", &s.dll.display().to_string())
            ]
        )
    );
    Ok(pid)
}

fn config_line(l10n: &Localizer, paths: &Paths) -> String {
    tf(
        l10n,
        "cli-config-line",
        &[("path", &paths.config.display().to_string())],
    )
}

/// Show the terms and ask for `yes` (also `да` in Russian) unless this version was accepted already.
fn ask_terms(l10n: &Localizer, lang: &str, flag: bool) -> Result<()> {
    use phoecord_installer::terms;
    let env = phoecord_installer::system::Env::system()?;
    if !terms::needs_acceptance(&env) {
        return Ok(());
    }
    if !flag {
        println!("{}\n", terms::text(lang));
        print!("{} ", l10n.t("terms-prompt"));
        std::io::Write::flush(&mut std::io::stdout())?;
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        let a = answer.trim().to_lowercase();
        if !(a == "yes" || (lang == "ru" && a == "да")) {
            anyhow::bail!(l10n.t("terms-declined"));
        }
    }
    terms::accept(&env, terms::TERMS_VERSION)
}

fn setup(
    paths: &Paths,
    l10n: &Localizer,
    lang: &str,
    accept_terms: bool,
    want: Option<phoecord_installer::Channel>,
    loader: bool,
) -> Result<()> {
    // Same rules as `launch`: `--channel` must be installed (checked before anything changes); with
    // no flag the only installed client gets the shortcut, and with none or several setup goes on
    // without one and says so, instead of refusing to install the proxy.
    let extra = Config::load(&paths.config)
        .map(|c| c.clients)
        .unwrap_or_default();
    let clients = phoecord_installer::discover::discover_with(&extra);
    let chosen = match phoecord_installer::launch::choose(&clients, want) {
        Ok(c) => Some(c),
        Err(e) if want.is_some() => return Err(e),
        Err(e) => {
            let why = describe_error(&e, l10n);
            println!("{}", tf(l10n, "cli-shortcut-skipped", &[("why", &why)]));
            if loader {
                println!("{}", tf(l10n, "cli-loader-skipped", &[("why", &why)]));
            }
            None
        }
    };
    let channel = chosen.as_ref().map(|c| c.channel);
    ask_terms(l10n, lang, accept_terms)?;
    Config::load_or_init(&paths.config)?;
    println!("{}", config_line(l10n, paths));
    // CA, trust and autostart, each step recorded in `install.log` so `uninstall` can undo it.
    let env = phoecord_installer::system::Env::system()?;
    let report = phoecord_installer::install::install_with(
        &env,
        &phoecord_installer::system::RealSystem,
        channel,
    )?;
    println!(
        "{}",
        tf(
            l10n,
            "cli-ca-line",
            &[
                ("path", &report.ca_pem.display().to_string()),
                ("hosts", &ca::CONSTRAINED_TO.join(", "))
            ]
        )
    );
    match &report.shortcut {
        Outcome::Created { name, path } => println!(
            "{}",
            tf(
                l10n,
                "cli-shortcut-created",
                &[("name", name), ("path", &path.display().to_string())]
            )
        ),
        Outcome::Unsupported(_) => println!(
            "{}",
            tf(
                l10n,
                "cli-shortcut-unsupported",
                &[("channel", channel.map_or("", |c| c.name()))]
            )
        ),
        Outcome::NotRequested => {}
    }
    // The loader DLL (opt-in): recorded in install.log, so every later start keeps it in place.
    if loader && let Some(client) = &chosen {
        use phoecord_installer::loader;
        let o = loader::install_loader(
            &env,
            &phoecord_installer::log::InstallLog::in_dir(&env.data_dir),
            client,
            &loader::default_source(&env),
        )?;
        println!("{}", loader_line(l10n, client.channel.name(), &o));
    }
    let entries = phoecord_installer::log::InstallLog::in_dir(&env.data_dir).read()?;
    let added = report.added + entries.len().saturating_sub(report.log.len());
    let mut a = Args::new();
    a.set("count", added);
    println!("{}", l10n.t_args("cli-setup-steps", &a));
    println!("\n{}", l10n.t("cli-setup-done"));
    Ok(())
}

/// What an install step was, in words.
fn describe_step(l10n: &Localizer, step: &Step) -> String {
    match step {
        Step::Dir { path } => tf(
            l10n,
            "cli-step-dir",
            &[("path", &path.display().to_string())],
        ),
        Step::File { path } => tf(
            l10n,
            "cli-step-file",
            &[("path", &path.display().to_string())],
        ),
        Step::CaTrusted { ca_pem, .. } => tf(
            l10n,
            "cli-step-ca-trusted",
            &[("path", &ca_pem.display().to_string())],
        ),
        Step::RunKey { name, .. } => tf(l10n, "cli-step-run-key", &[("name", name)]),
        Step::LaunchAgent { label, .. } => tf(l10n, "cli-step-launch-agent", &[("label", label)]),
        Step::SystemdUnit { unit } => tf(l10n, "cli-step-systemd-unit", &[("unit", unit)]),
        Step::LoaderWanted { channel, .. } => {
            tf(l10n, "cli-step-loader-wanted", &[("channel", channel)])
        }
        Step::LoaderCopy { path, .. } => tf(
            l10n,
            "cli-step-loader-copy",
            &[("path", &path.display().to_string())],
        ),
    }
}

fn describe_kept(l10n: &Localizer, why: Kept) -> String {
    l10n.t(match why {
        Kept::AlreadyGone => "cli-kept-already-gone",
        Kept::NotEmpty => "cli-kept-not-empty",
        Kept::HoldsLog => "cli-kept-holds-log",
        Kept::NotOurs => "cli-kept-not-ours",
    })
}

fn uninstall(l10n: &Localizer) -> Result<()> {
    let env = phoecord_installer::system::Env::system()?;
    let r = phoecord_installer::uninstall::uninstall_all(
        &env,
        &phoecord_installer::system::RealSystem,
    )?;
    for pid in &r.stopped {
        println!(
            "{}",
            tf(l10n, "cli-uninstall-stopped", &[("pid", &pid.to_string())])
        );
    }
    if let Some(why) = &r.stop_failed {
        eprintln!("{}", tf(l10n, "cli-uninstall-stop-failed", &[("why", why)]));
    }
    for step in &r.removed {
        let what = describe_step(l10n, step);
        println!("{}", tf(l10n, "cli-uninstall-removed", &[("what", &what)]));
    }
    for (step, why) in &r.kept {
        let what = describe_step(l10n, step);
        let why = describe_kept(l10n, *why);
        println!(
            "{}",
            tf(l10n, "cli-kept-line", &[("what", &what), ("why", &why)])
        );
    }
    for (step, why) in &r.failed {
        let what = describe_step(l10n, step);
        eprintln!(
            "{}",
            tf(
                l10n,
                "cli-uninstall-failed",
                &[("what", &what), ("why", why)]
            )
        );
    }
    if !r.is_clean() {
        anyhow::bail!(l10n.t("cli-uninstall-incomplete"));
    }
    println!("\n{}", l10n.t("cli-uninstall-done"));
    Ok(())
}

/// The description of a plugin: translated when the bundles have `plugin-desc-<id>`, else the
/// manifest's own text (plugins from packages bring their own).
fn plugin_description(l10n: &Localizer, id: &str, fallback: &str) -> String {
    l10n.try_t(&format!("plugin-desc-{id}"))
        .unwrap_or_else(|| fallback.to_string())
}

fn plugins(paths: &Paths, l10n: &Localizer) -> Result<()> {
    let cfg = Config::load_or_init(&paths.config)?;
    let (on_text, off_text) = (l10n.t("cli-plugin-on"), l10n.t("cli-plugin-off"));
    let width = on_text.chars().count().max(off_text.chars().count());
    for m in chain().manifests() {
        let state = if cfg.is_enabled(&m.id) {
            &on_text
        } else {
            &off_text
        };
        let state = format!("{state:<width$}");
        let vencord = m
            .vencord
            .as_deref()
            .map(|v| format!("  {}", tf(l10n, "cli-plugins-vencord", &[("name", v)])))
            .unwrap_or_default();
        println!(
            "{state}  {:<22} {}{vencord}",
            m.id,
            plugin_description(l10n, &m.id, &m.description)
        );
    }
    println!("\n{}", config_line(l10n, paths));
    Ok(())
}

fn import_vencord(paths: &Paths, path: Option<std::path::PathBuf>, l10n: &Localizer) -> Result<()> {
    use phoecord_installer::vencord;
    let file = match path {
        Some(p) => p,
        None => {
            let config = dirs::config_dir().unwrap_or_default();
            let home = dirs::home_dir();
            let found = vencord::find(&config, home.as_deref());
            let Some((name, p)) = found.into_iter().next() else {
                anyhow::bail!(l10n.t("cli-import-none"));
            };
            println!(
                "{}",
                tf(
                    l10n,
                    "cli-import-found",
                    &[("name", name), ("path", &p.display().to_string())]
                )
            );
            p
        }
    };
    let text = std::fs::read_to_string(&file).with_context(|| {
        tf(
            l10n,
            "cli-import-read",
            &[("path", &file.display().to_string())],
        )
    })?;
    let enabled = vencord::enabled_plugins(&text)?;
    let mut cfg = Config::load_or_init(&paths.config)?;
    let known: Vec<_> = chain()
        .manifests()
        .iter()
        .map(|m| (m.id.clone(), m.vencord.clone(), cfg.is_enabled(&m.id)))
        .collect();
    let plan = vencord::plan(&enabled, &known);
    for id in &plan.enable {
        cfg.set_enabled(id, true)?;
        println!("{}", tf(l10n, "cli-plugin-state-on", &[("name", id)]));
    }
    if !plan.enable.is_empty() {
        cfg.save(&paths.config)?;
    }
    println!(
        "\n{}",
        tf(
            l10n,
            "cli-import-summary",
            &[
                ("enabled", &plan.enable.len().to_string()),
                ("already", &plan.already_on.len().to_string()),
                ("unmatched", &plan.unmatched.len().to_string()),
            ]
        )
    );
    Ok(())
}

fn switch(paths: &Paths, name: &str, to: Option<bool>, l10n: &Localizer) -> Result<()> {
    let chain = chain();
    if !chain.ids().iter().any(|id| id == name) {
        anyhow::bail!(tf(l10n, "cli-no-such-plugin", &[("name", name)]));
    }
    let mut cfg = Config::load_or_init(&paths.config)?;
    let was = cfg.is_enabled(name);
    let on = to.unwrap_or(!was);
    cfg.set_enabled(name, on)?;
    cfg.save(&paths.config)?;
    let key = if on {
        "cli-plugin-state-on"
    } else {
        "cli-plugin-state-off"
    };
    println!("{}", tf(l10n, key, &[("name", name)]));
    if on && !was && chain.uses_gateway(name) {
        // Gateway plugins only see a connection that started after they were switched on.
        println!("{}", l10n.t("cli-gateway-note"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every `"cli-…"`, `"cmd-…"` and `"plugin-desc-…"` literal in the CLI sources.
    fn requested_keys() -> Vec<String> {
        let mut keys = Vec::new();
        for src in [
            include_str!("main.rs"),
            include_str!("log.rs"),
            include_str!("selftest.rs"),
            include_str!("help.rs"),
            include_str!("check.rs"),
            include_str!("signatures.rs"),
        ] {
            for part in src.split('"').skip(1).step_by(2) {
                let ok = part.starts_with("cli-")
                    && !part.ends_with('-')
                    && part
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
                if ok {
                    keys.push(part.to_string());
                }
            }
        }
        keys
    }

    #[test]
    fn every_requested_key_exists_in_english_and_russian() {
        let keys = requested_keys();
        assert!(keys.len() > 40, "scan found only {}", keys.len());
        let (en, ru) = (Localizer::new("en"), Localizer::new("ru"));
        for k in keys {
            assert!(en.try_t(&k).is_some(), "key {k} is missing in en");
            assert!(ru.try_t(&k).is_some(), "key {k} is missing in ru");
        }
        for id in ["fake_nitro", "message_logger", "commands"] {
            assert!(en.try_t(&format!("plugin-desc-{id}")).is_some());
        }
        for source in ["flag", "config", "os", "default"] {
            assert!(en.try_t(&format!("lang-source-{source}")).is_some());
        }
    }

    #[test]
    fn paths_shows_the_phoenix_folder_or_says_it_is_missing() {
        use phoecord_installer::Channel;
        use phoecord_installer::discover::{Client, Source};
        let phoenix = |version: Option<&str>| Client {
            channel: Channel::Phoenix,
            source: Source::Native,
            root: "/home/u/DiscordPhoenix/app".into(),
            exe: "/home/u/DiscordPhoenix/app/Discord.exe".into(),
            version: version.map(str::to_string),
        };
        let other = Client {
            channel: Channel::Stable,
            ..phoenix(None)
        };
        let en = Localizer::new("en");
        let line = phoenix_line(&en, &[other.clone(), phoenix(Some("0.1.0.2208"))]);
        assert!(line.starts_with("Phoenix"), "{line}");
        assert!(line.contains("DiscordPhoenix"), "{line}");
        assert!(line.ends_with("(0.1.0.2208)"), "{line}");
        // No version: the folder alone. Not installed: a message, in both languages.
        assert!(!phoenix_line(&en, &[phoenix(None)]).contains('('));
        for lang in ["en", "ru"] {
            let l = Localizer::new(lang);
            let line = phoenix_line(&l, std::slice::from_ref(&other));
            assert!(line.contains("%LOCALAPPDATA%"), "{line}");
            assert!(!line.contains("cli-paths"), "{line}");
        }
        assert!(phoenix_line(&Localizer::new("ru"), &[]).contains("не найден"));
    }

    #[test]
    fn a_missing_phoenix_has_its_own_message_not_the_generic_one() {
        use phoecord_installer::launch::ChooseError;
        let en = Localizer::new("en");
        let e = anyhow::Error::new(ChooseError::NotInstalled(
            phoecord_installer::Channel::Phoenix,
        ));
        let said = describe_error(&e, &en);
        assert!(said.contains("DiscordPhoenix"), "{said}");
        let e = anyhow::Error::new(ChooseError::NotInstalled(
            phoecord_installer::Channel::Canary,
        ));
        assert!(describe_error(&e, &en).contains("canary"));
    }

    #[test]
    fn transport_is_a_launch_flag_and_not_for_an_explicit_command() {
        let parsed = |args: &[&str]| {
            Cli::try_parse_from(args).map(|c| match c.cmd {
                Some(Cmd::Launch { transport, .. }) => transport.map(PhoenixTransport::from),
                _ => panic!("not launch"),
            })
        };
        assert_eq!(
            parsed(&[
                "phoecord",
                "launch",
                "--channel",
                "phoenix",
                "--transport",
                "in-process"
            ])
            .unwrap(),
            Some(PhoenixTransport::InProcess)
        );
        assert_eq!(
            parsed(&["phoecord", "launch", "--transport", "proxy"]).unwrap(),
            Some(PhoenixTransport::Proxy)
        );
        assert_eq!(parsed(&["phoecord", "launch"]).unwrap(), None);
        assert!(parsed(&["phoecord", "launch", "--transport", "fast"]).is_err());
        assert!(parsed(&["phoecord", "launch", "--transport", "proxy", "C:\\x.exe"]).is_err());
    }

    #[test]
    fn in_process_is_refused_for_every_client_but_phoenix() {
        let t = tempfile::tempdir().unwrap();
        let paths = Paths {
            config: t.path().join("config.toml"),
            data: t.path().to_path_buf(),
        };
        let l10n = Localizer::new("en");
        let launch = Launch {
            command: Vec::new(),
            channel: Some(phoecord_installer::Channel::Stable),
            transport: Some(PhoenixTransport::InProcess),
            also_inject: Vec::new(),
        };
        let e = match client_start(&launch, &Config::default(), &paths, "127.0.0.1:1", &l10n) {
            Err(e) => e,
            Ok(_) => panic!("in-process accepted for Stable"),
        };
        assert_eq!(e.to_string(), l10n.t("cli-err-transport-phoenix-only"));
    }

    #[test]
    fn the_choice_line_says_the_mode_why_and_what_is_missing() {
        use phoecord_installer::phoenix::{Choice, Why};
        use phoecord_loader::choice::Mode;
        let choice = Choice {
            mode: Mode::Proxy,
            why: Why::Checked,
            missing: vec!["send: no outgoing send locator".into()],
            loader: None,
            signatures_hash: None,
            cache_error: None,
        };
        let en = choice_line(&Localizer::new("en"), &choice);
        assert!(en.contains("through the PhoeCord proxy"), "{en}");
        assert!(en.contains("checked this build now"), "{en}");
        assert!(
            en.ends_with("not found: send: no outgoing send locator"),
            "{en}"
        );
        let ru = choice_line(
            &Localizer::new("ru"),
            &Choice {
                mode: Mode::InProcess,
                why: Why::Cached,
                missing: Vec::new(),
                ..choice
            },
        );
        assert!(
            ru.contains("без прокси") && !ru.contains("не найдено"),
            "{ru}"
        );
    }

    #[test]
    fn every_builtin_plugin_has_a_description_key() {
        let en = Localizer::new("en");
        for m in chain().manifests() {
            assert!(
                en.try_t(&format!("plugin-desc-{}", m.id)).is_some(),
                "plugin-desc-{} is missing",
                m.id
            );
        }
    }
}
