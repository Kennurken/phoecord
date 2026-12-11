//! `run` and `launch`'s side of early-access Phoenix inside ordinary Stable Discord
//! (`phoecord_installer::early_access`): adopt PhoeCord's own install into `clients` once, keep
//! the loader in the newest `Discord\phoenix-x.y.z` folder (now, and every few minutes while
//! `run` serves), and tell the user once per Discord update.

use crate::tf;
use phoecord_i18n::Localizer;
use phoecord_installer::discover;
use phoecord_installer::early_access::{self, Notice, Placed};
use phoecord_installer::log::{InstallLog, Step};
use phoecord_installer::system::{Env, RealSystem};
use phoecord_proxy::config::{Config, Paths};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How often `run` looks for a new early-access build (Discord's updater makes one while
/// Discord runs; the loader should be there before the next start).
pub(crate) const EVERY: Duration = Duration::from_secs(120);

fn local_app_data() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
}

/// Once per start of `run` or `launch` (Windows): moves PhoeCord's own Phoenix install into
/// `clients` the first time (saving the config), and turns the loader on for the early-access
/// Phoenix of a PC where PhoeCord is set up. With `place_now` (`launch`, `setup`) the loader is
/// placed before this returns; `run` leaves it to [`watch`], so the check of a new build (seconds,
/// once) does not hold up the proxy. Returns the config to go on with when it changed.
pub(crate) fn startup(
    paths: &Paths,
    cfg: &Config,
    l10n: &Localizer,
    place_now: bool,
) -> Option<Config> {
    if !cfg!(windows) {
        return None;
    }
    let local = local_app_data()?;
    let mut changed = None;
    let mut clients = cfg.clients.clone();
    if early_access::adopt_phoecord_install(&local, &paths.data, &mut clients) {
        let mut moved = cfg.clone();
        moved.clients = clients;
        match moved.save(&paths.config) {
            Ok(()) => {
                let app = discover::phoenix_app_dir(&local);
                println!(
                    "{}",
                    tf(
                        l10n,
                        "cli-phoenix-install-adopted",
                        &[("path", &app.display().to_string())]
                    )
                );
                changed = Some(moved);
            }
            Err(e) => tracing::warn!("{}: {e:#}", paths.config.display()),
        }
    }
    let cfg = changed.as_ref().unwrap_or(cfg);
    let discord_dir = discover::early_access_dir(&local);
    if discover::early_access_in(&discord_dir).is_some()
        && let Ok(env) = Env::system()
    {
        let log = InstallLog::in_dir(&env.data_dir);
        let set_up = log.read().is_ok_and(|e| {
            e.iter()
                .any(|e| matches!(e.step, Step::CaTrusted { .. } | Step::RunKey { .. }))
        });
        if set_up {
            let _ = early_access::want(&env, &log, &discord_dir);
            retire_shortcuts(&env, cfg);
        }
    }
    if place_now {
        place(paths, cfg, l10n);
    }
    changed
}

/// The "Discord Phoenix (PhoeCord)" shortcuts: ordinary Discord starts the early-access Phoenix
/// with PhoeCord in it, so they go, or start PhoeCord's own install when that is still listed.
fn retire_shortcuts(env: &Env, cfg: &Config) {
    let clients = discover::discover_with(&cfg.clients);
    let own = clients
        .iter()
        .find(|c| discover::is_phoecord_install(c))
        .map(|c| c.root.clone());
    match early_access::retire_shortcuts(
        env,
        &RealSystem,
        dirs::desktop_dir().as_deref(),
        own.as_deref(),
    ) {
        Ok(files) if !files.is_empty() => {
            tracing::info!("Phoenix shortcuts for early access: {files:?}");
        }
        Ok(_) => {}
        Err(e) => tracing::warn!("Phoenix shortcuts: {e:#}"),
    }
}

/// Puts the loader into the newest early-access build, says what it did and tells the user about
/// a Discord update once. Never fails the caller.
pub(crate) fn place(paths: &Paths, cfg: &Config, l10n: &Localizer) -> Option<Placed> {
    let env = Env::system().ok()?;
    let source = phoecord_installer::loader::default_source(&env);
    let signatures = cfg!(windows)
        .then(local_app_data)
        .flatten()
        .and_then(|l| phoecord_loader::signatures::default_dir(Some(l.into())));
    let placed = early_access::ensure(&env, &source, &mut |client| {
        early_access::beside_for(client, cfg, &paths.data, &source, signatures.as_deref())
    });
    let placed = match placed {
        Ok(p) => p?,
        Err(e) => {
            tracing::warn!(
                "{}",
                tf(
                    l10n,
                    "cli-phoenix-early-failed",
                    &[("why", &format!("{e:#}"))]
                )
            );
            return None;
        }
    };
    let line = tf(
        l10n,
        "cli-phoenix-early-placed",
        &[
            ("version", &placed.version),
            ("mode", placed.mode.name()),
            ("path", &placed.dir.display().to_string()),
        ],
    );
    match &placed.outcome {
        phoecord_installer::loader::Outcome::Installed { .. } => tracing::info!("{line}"),
        phoecord_installer::loader::Outcome::UpToDate { .. } => tracing::debug!("{line}"),
        other => tracing::warn!("{}", crate::loader_line(l10n, early_access::CHANNEL, other)),
    }
    if let Some(notice) = &placed.notice {
        let (title, body) = notice_text(l10n, notice);
        tracing::info!("{title}: {body}");
        early_access::notify(&title, &body);
    }
    Some(placed)
}

/// The notification for a Discord update: title and text.
pub(crate) fn notice_text(l10n: &Localizer, notice: &Notice) -> (String, String) {
    let (key, version) = match notice {
        Notice::Ready(v) => ("cli-phoenix-updated-ready", v),
        Notice::Unsupported(v) => ("cli-phoenix-updated-unsupported", v),
    };
    (
        l10n.t("cli-phoenix-updated-title"),
        tf(l10n, key, &[("version", version)]),
    )
}

/// `run`: places the loader now and again every [`EVERY`] on a thread of its own, with the config
/// read fresh each time (a changed `[phoenix]` setting changes what the loader does there).
pub(crate) fn watch(paths: Paths, lang: String) {
    if !cfg!(windows) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("phoenix-early-access".into())
        .spawn(move || {
            let l10n = Localizer::new(&lang);
            loop {
                if let Ok(cfg) = Config::load(&paths.config) {
                    place(&paths, &cfg, &l10n);
                }
                std::thread::sleep(EVERY);
            }
        });
}

/// The early-access Phoenix that a Stable launch stands for (`launcher_settings.toml` says
/// `distribution = "phoenix"`), said in the launch log. `None`: start Electron as always.
pub(crate) fn stable_runs_phoenix(
    client: &discover::Client,
    l10n: &Localizer,
) -> Option<discover::Client> {
    let phoenix = discover::switched_to_phoenix(client)?;
    let dir = client.root.parent().unwrap_or(Path::new(""));
    println!(
        "{}",
        tf(
            l10n,
            "cli-stable-is-phoenix",
            &[
                ("path", &dir.display().to_string()),
                ("version", phoenix.version.as_deref().unwrap_or("?")),
            ]
        )
    );
    Some(phoenix)
}
