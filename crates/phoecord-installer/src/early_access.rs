//! Discord Phoenix as early access inside ordinary Stable Discord (2026-12-11).
//!
//! Turning on early access (User Settings → Phoenix → Switch to Phoenix) makes Discord install
//! Phoenix into `%LOCALAPPDATA%\Discord\phoenix-<version>\` next to the Electron `app-<version>`
//! folders; Discord's own launcher (its usual Start menu and desktop shortcut) then starts that
//! exe, as `launcher_settings.toml` (`distribution = "phoenix"`) says. Users keep opening their
//! ordinary Discord, so PhoeCord gets in the way the Electron loader always did: its `version.dll`
//! sits next to the exe and the client loads it at start.
//!
//! - [`ensure`] puts `version.dll` into the newest `phoenix-<version>` folder, after it wrote
//!   [`BESIDE_FILE`] there: what the loader does in a client nobody started through `phoecord
//!   launch` (in-process, proxy, or the access gate only for a build that does not pass `phoecord
//!   check`). Each copy is logged as a [`Step::LoaderCopy`], each file beside it as a
//!   [`Step::File`], so `uninstall` removes them; [`remove_all`] sweeps every `phoenix-*` folder
//!   on top. Discord's updater makes a new folder for each update: `phoecord run` (autostart)
//!   calls [`ensure`] at its start and every few minutes, and [`seen`] tells a new version, which
//!   the user is told about once ([`Notice`]).
//! - [`adopt_phoecord_install`] moves PhoeCord's own install (`%LOCALAPPDATA%\DiscordPhoenix\app`,
//!   no longer discovered by default) into the config's `clients`, once.
//! - [`retire_shortcuts`]: the "Discord Phoenix (PhoeCord)" shortcuts are for PhoeCord's own
//!   install only; with early access they go, or start that install by its folder.

use crate::discover::{self, Client};
use crate::loader::{Outcome, place_into};
use crate::log::{Entry, InstallLog, Step};
use crate::system::{Env, Os, System};
use anyhow::Result;
use phoecord_loader::choice::{BESIDE_FILE, Beside, BesideMode};
use phoecord_proxy::config::GateOnly;
use std::path::{Path, PathBuf};

/// The `channel` of the [`Step::LoaderWanted`] that asks for the loader in early-access Phoenix;
/// its `client_dir` is `%LOCALAPPDATA%\Discord`.
pub const CHANNEL: &str = "phoenix-early-access";
/// In PhoeCord's data folder: marks that an existing PhoeCord install was added to `clients`.
const ADOPTED: &str = "phoenix-install-adopted";
/// In PhoeCord's data folder: the early-access versions PhoeCord has seen, one per line.
const SEEN: &str = "phoenix-early-access-seen";
/// In PhoeCord's data folder: what [`retire_shortcuts`] last did (`removed`, `client=<path>`).
const SHORTCUTS: &str = "phoenix-shortcuts-retired";

/// Whether the user turned the loader on for early-access Phoenix in `discord_dir`.
pub fn wanted(entries: &[Entry]) -> Option<PathBuf> {
    entries.iter().find_map(|e| match &e.step {
        Step::LoaderWanted {
            channel,
            client_dir,
        } if channel == CHANNEL => Some(client_dir.clone()),
        _ => None,
    })
}

/// Records that PhoeCord loads into the early-access Phoenix of `discord_dir` (setup, the
/// window's install, and `run` for a PC set up before early access existed). Windows only.
pub fn want(env: &Env, log: &InstallLog, discord_dir: &Path) -> Result<bool> {
    if env.os != Os::Windows {
        return Ok(false);
    }
    std::fs::create_dir_all(&env.data_dir)?;
    log.record(Step::LoaderWanted {
        channel: CHANNEL.to_string(),
        client_dir: discord_dir.to_path_buf(),
    })
}

/// What the loader in an early-access build should do, from `[phoenix] gate_only`, whether the
/// build passes `phoecord check` (`passed`) and the transport a full start would get (`chosen`;
/// `None` when it cannot run at all). A build that does not pass gets the access gate only,
/// unless gate-only is off.
#[must_use]
pub fn decide(gate_only: GateOnly, passed: bool, chosen: Option<BesideMode>) -> BesideMode {
    match (gate_only, passed, chosen) {
        (GateOnly::On, _, _) | (GateOnly::Auto, false, _) | (_, _, None) => BesideMode::GateOnly,
        (_, _, Some(mode)) => mode,
    }
}

/// What the loader beside `client` does, for real: `phoecord check` of the build (cached in
/// `data_dir` like a launch's), then the transport `phoenix::choose` gives a full start (its
/// cache in `data_dir` too), then [`decide`]. `loader` is the DLL that goes there.
#[must_use]
pub fn beside_for(
    client: &Client,
    cfg: &phoecord_proxy::config::Config,
    data_dir: &Path,
    loader: &Path,
    signatures: Option<&Path>,
) -> Beside {
    use crate::phoenix::{self, CACHE_FILE, DiskProbe, Inputs};
    use crate::phoenix_release::{Build, cached_check, passes_check};
    let sigs = signatures.map(Path::to_path_buf).unwrap_or_default();
    let build = Build {
        version: client.version.clone().unwrap_or_default(),
        exe: client.exe.clone(),
        installed: true,
    };
    let passed = cached_check(data_dir, &sigs, &build, |exe| passes_check(exe, &sigs));
    let cache = data_dir.join(CACHE_FILE);
    let choice = phoenix::choose(
        &Inputs {
            os: Os::current(),
            requested: cfg.phoenix.transport,
            exe: &client.exe,
            loader,
            signatures,
            cache: &cache,
        },
        &mut DiskProbe::default(),
    )
    .ok();
    let chosen = choice.as_ref().map(|c| match c.mode {
        phoecord_loader::choice::Mode::InProcess => BesideMode::InProcess,
        phoecord_loader::choice::Mode::Proxy => BesideMode::Proxy,
    });
    let mode = decide(cfg.phoenix.gate_only, passed, chosen);
    Beside {
        mode,
        cache: (mode == BesideMode::InProcess).then_some(cache),
        signatures_hash: choice.and_then(|c| c.signatures_hash),
        proxy: (mode == BesideMode::Proxy).then(|| cfg.listen.clone()),
    }
}

/// What [`ensure`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    /// The early-access build PhoeCord is set up for.
    pub version: String,
    pub dir: PathBuf,
    pub mode: BesideMode,
    pub outcome: Outcome,
    /// What the user is told, once per version: `None` for a version seen before, and for the
    /// first one PhoeCord ever sees (nothing was updated then).
    pub notice: Option<Notice>,
}

/// A Discord update PhoeCord noticed (a new early-access version).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    /// PhoeCord is set up for it; a client started before this needs a restart.
    Ready(String),
    /// It does not pass `phoecord check`: the access gate only until a PhoeCord update.
    Unsupported(String),
}

/// Puts the loader into the newest early-access build in `discord_dir`, if the user wants it
/// there ([`wanted`]): first [`BESIDE_FILE`] with what `decide_for` says, then `version.dll`.
/// `Ok(None)` when it is not wanted or there is no early-access Phoenix.
pub fn ensure(
    env: &Env,
    source: &Path,
    decide_for: &mut dyn FnMut(&Client) -> Beside,
) -> Result<Option<Placed>> {
    if env.os != Os::Windows {
        return Ok(None);
    }
    let log = InstallLog::in_dir(&env.data_dir);
    let Some(discord_dir) = wanted(&log.read()?) else {
        return Ok(None);
    };
    let Some(client) = discover::early_access_in(&discord_dir) else {
        return Ok(None);
    };
    let version = client.version.clone().unwrap_or_default();
    let beside = decide_for(&client);
    let file = client.root.join(BESIDE_FILE);
    let text = beside.render();
    if std::fs::read_to_string(&file).ok().as_deref() != Some(text.as_str()) {
        // Written in one rename, before the DLL: a loader never runs there without it.
        let tmp = client.root.join(format!("{BESIDE_FILE}.phoecord-new"));
        std::fs::write(&tmp, &text).and_then(|()| std::fs::rename(&tmp, &file))?;
        log.record(Step::File { path: file })?;
    }
    let outcome = place_into(&log, &client.root, source)?;
    let notice = seen(&env.data_dir, &version).then(|| match beside.mode {
        BesideMode::GateOnly => Notice::Unsupported(version.clone()),
        _ => Notice::Ready(version.clone()),
    });
    Ok(Some(Placed {
        version,
        dir: client.root,
        mode: beside.mode,
        outcome,
        notice,
    }))
}

/// Records `version` as seen; `true` when it is new and an earlier one was seen before (Discord
/// updated Phoenix), so the user is told once per version.
pub fn seen(data_dir: &Path, version: &str) -> bool {
    let file = data_dir.join(SEEN);
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    if version.is_empty() || text.lines().any(|l| l.trim() == version) {
        return false;
    }
    let updated = text.lines().any(|l| !l.trim().is_empty());
    let _ = std::fs::create_dir_all(data_dir)
        .and_then(|()| std::fs::write(&file, format!("{text}{version}\n")));
    updated
}

/// Removes PhoeCord's `version.dll` (by the hashes `entries` logged for it) and [`BESIDE_FILE`]
/// from every `phoenix-*` folder in `discord_dir`, whatever was logged: Discord may have made
/// folders PhoeCord placed the DLL in and the log missed. Returns what was removed.
pub fn remove_all(discord_dir: &Path, entries: &[Entry]) -> Vec<PathBuf> {
    let ours: Vec<&str> = entries
        .iter()
        .filter_map(|e| match &e.step {
            Step::LoaderCopy { sha256, .. } => Some(sha256.as_str()),
            _ => None,
        })
        .collect();
    let mut removed = Vec::new();
    for dir in std::fs::read_dir(discord_dir)
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = dir.file_name().to_string_lossy().into_owned();
        if !phoecord_loader::version::is_early_access_dir(&name) {
            continue;
        }
        let dll = dir.path().join(crate::loader::DLL_NAME);
        if crate::loader::file_sha256(&dll)
            .ok()
            .flatten()
            .is_some_and(|h| ours.contains(&h.as_str()))
            && std::fs::remove_file(&dll).is_ok()
        {
            removed.push(dll);
        }
        let beside = dir.path().join(BESIDE_FILE);
        if std::fs::remove_file(&beside).is_ok() {
            removed.push(beside);
        }
    }
    removed
}

/// Removes the small marker files this module keeps in PhoeCord's data folder (uninstall; never
/// logged, PhoeCord's by definition). Returns those that were there.
pub fn remove_markers(data_dir: &Path) -> Vec<PathBuf> {
    [ADOPTED, SEEN, SHORTCUTS]
        .iter()
        .map(|n| data_dir.join(n))
        .filter(|p| std::fs::remove_file(p).is_ok())
        .collect()
}

/// Adds PhoeCord's own Phoenix (`%LOCALAPPDATA%\DiscordPhoenix\app`, discovered by default up to
/// 0.10.x) to `clients` once, so a PC that used it keeps it after the update: launches, its
/// kept builds and data, the shortcut. `true` when `clients` changed (the caller saves the
/// config). Asked again later (the marker is in `data_dir`), it changes nothing, so a folder the
/// user took out of `clients` stays out.
pub fn adopt_phoecord_install(
    local_app_data: &Path,
    data_dir: &Path,
    clients: &mut Vec<PathBuf>,
) -> bool {
    let marker = data_dir.join(ADOPTED);
    if marker.exists() {
        return false;
    }
    let app = discover::phoenix_app_dir(local_app_data);
    let has_client = crate::discord_build::client(&app).is_some();
    let listed = clients.iter().any(|c| {
        discover::clients_at(c)
            .iter()
            .any(discover::is_phoecord_install)
    });
    let added = has_client && !listed;
    if added {
        clients.push(app);
    }
    let _ = std::fs::create_dir_all(data_dir).and_then(|()| std::fs::write(&marker, b""));
    added
}

/// Adds PhoeCord's own Phoenix install in `app` to `clients` after PhoeCord installed it (it is
/// "installed somewhere else" for discovery). `true` when `clients` changed.
pub fn list_phoecord_install(app: &Path, clients: &mut Vec<PathBuf>) -> bool {
    if clients.iter().any(|c| c == app) {
        return false;
    }
    clients.push(app.to_path_buf());
    true
}

/// The arguments of the "Discord Phoenix (PhoeCord)" shortcut that starts PhoeCord's own install
/// in `app` by its folder.
#[must_use]
pub fn install_shortcut_arguments(app: &Path) -> String {
    format!(
        "{} --client \"{}\"",
        crate::shortcut::arguments(crate::Channel::Phoenix),
        app.display()
    )
}

/// The "Discord Phoenix (PhoeCord)" shortcuts PhoeCord made (Start menu, and `desktop`'s), now
/// that ordinary Discord starts the early-access Phoenix with PhoeCord in it: removed, or, when
/// PhoeCord's own install is still one of the clients (`phoecord_install`), rewritten to start
/// that install by its folder. Only files the install log holds are touched. Returns them.
pub fn retire_shortcuts(
    env: &Env,
    sys: &dyn System,
    desktop: Option<&Path>,
    phoecord_install: Option<&Path>,
) -> Result<Vec<PathBuf>> {
    if env.os != Os::Windows {
        return Ok(Vec::new());
    }
    // Done once per state: a shortcut is not rewritten (a PowerShell start) on every start.
    let marker = env.data_dir.join(SHORTCUTS);
    let state = match phoecord_install {
        Some(app) => format!("client={}", app.display()),
        None => "removed".to_string(),
    };
    if std::fs::read_to_string(&marker).ok().as_deref() == Some(state.as_str()) {
        return Ok(Vec::new());
    }
    let log = InstallLog::in_dir(&env.data_dir);
    let entries = log.read()?;
    let name = crate::shortcut::name(crate::Channel::Phoenix);
    let mut files: Vec<PathBuf> = crate::shortcut::path(env, crate::Channel::Phoenix)
        .into_iter()
        .collect();
    if let Some(d) = desktop {
        files.push(d.join(format!("{name}.lnk")));
    }
    let mut changed = Vec::new();
    for file in files {
        let logged = entries
            .iter()
            .any(|e| matches!(&e.step, Step::File { path } if *path == file));
        if !logged || !file.exists() {
            continue;
        }
        match phoecord_install {
            Some(app) => sys.shortcut_create(
                &file,
                &env.proxy_exe,
                &install_shortcut_arguments(app),
                &format!("Start {name} through PhoeCord"),
            )?,
            None => std::fs::remove_file(&file)?,
        }
        changed.push(file);
    }
    let _ = std::fs::write(&marker, &state);
    Ok(changed)
}

/// Shows `title` and `body` as a Windows notification, through PowerShell's own notifier (no
/// extra dependency: PowerShell already makes PhoeCord's shortcuts). Best effort: a PC where it
/// cannot is told nothing, the log line stays.
pub fn notify(title: &str, body: &str) {
    if !cfg!(windows) {
        return;
    }
    let q = |s: &str| format!("'{}'", s.replace('\'', "''"));
    let script = format!(
        "[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] > $null; \
         $x = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02); \
         $t = $x.GetElementsByTagName('text'); \
         $t.Item(0).AppendChild($x.CreateTextNode({})) > $null; \
         $t.Item(1).AppendChild($x.CreateTextNode({})) > $null; \
         $n = [Windows.UI.Notifications.ToastNotification]::new($x); \
         [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('{{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}}\\WindowsPowerShell\\v1.0\\powershell.exe').Show($n)",
        q(title),
        q(body),
    );
    let _ = phoecord_proxy::process::command("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::fake::{FakeSystem, env};

    fn early(discord: &Path, version: &str) -> PathBuf {
        let dir = discord.join(format!("phoenix-{version}"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Discord.exe"), crate::pe_version::fake_pe(None)).unwrap();
        dir
    }

    fn world() -> (tempfile::TempDir, Env, PathBuf, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let e = env(Os::Windows, t.path());
        let source = t.path().join("phoecord/version.dll");
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        std::fs::write(&source, b"phoecord loader").unwrap();
        let discord = t.path().join("Local/Discord");
        std::fs::create_dir_all(discord.join("app-1.0.9273")).unwrap();
        (t, e, source, discord)
    }

    fn mode(m: BesideMode) -> impl FnMut(&Client) -> Beside {
        move |_| Beside {
            mode: m,
            cache: None,
            signatures_hash: None,
            proxy: None,
        }
    }

    #[test]
    fn a_build_that_fails_the_check_gets_the_gate_only_unless_it_is_off() {
        use BesideMode::{InProcess, Proxy};
        use GateOnly::{Auto, Off, On};
        let gate = BesideMode::GateOnly;
        assert_eq!(decide(Auto, true, Some(InProcess)), InProcess);
        assert_eq!(decide(Auto, true, Some(Proxy)), Proxy);
        assert_eq!(decide(Auto, false, Some(InProcess)), gate);
        assert_eq!(decide(On, true, Some(InProcess)), gate);
        assert_eq!(decide(Off, false, Some(InProcess)), InProcess);
        assert_eq!(decide(Off, true, None), gate);
    }

    #[test]
    fn the_loader_follows_discords_updates_into_each_new_phoenix_folder() {
        let (_t, e, source, discord) = world();
        let mut m = mode(BesideMode::InProcess);
        // Not wanted yet: nothing is written.
        early(&discord, "2.0.101321");
        assert_eq!(ensure(&e, &source, &mut m).unwrap(), None);
        let log = InstallLog::in_dir(&e.data_dir);
        assert!(want(&e, &log, &discord).unwrap());
        let first = ensure(&e, &source, &mut m).unwrap().unwrap();
        let dll = discord.join("phoenix-2.0.101321/version.dll");
        assert_eq!(first.outcome, Outcome::Installed { path: dll.clone() });
        assert_eq!(first.notice, None, "the first version seen is no update");
        let beside = Beside::read(&discord.join("phoenix-2.0.101321"));
        assert_eq!(beside.mode, BesideMode::InProcess);
        // The Electron build is left alone.
        assert!(!discord.join("app-1.0.9273/version.dll").exists());
        // Again: nothing new.
        let again = ensure(&e, &source, &mut m).unwrap().unwrap();
        assert_eq!(again.outcome, Outcome::UpToDate { path: dll.clone() });
        assert_eq!(again.notice, None);
        // Discord updates Phoenix into a new folder: the loader goes there, once told.
        early(&discord, "2.0.101400");
        let next = ensure(&e, &source, &mut m).unwrap().unwrap();
        assert_eq!(next.version, "2.0.101400");
        assert!(discord.join("phoenix-2.0.101400/version.dll").is_file());
        assert_eq!(next.notice, Some(Notice::Ready("2.0.101400".into())));
        assert_eq!(ensure(&e, &source, &mut m).unwrap().unwrap().notice, None);
        // A build that does not pass: gate-only, and the user is told it is not supported yet.
        early(&discord, "2.0.101500");
        let mut gate = mode(BesideMode::GateOnly);
        let unsupported = ensure(&e, &source, &mut gate).unwrap().unwrap();
        assert_eq!(unsupported.mode, BesideMode::GateOnly);
        assert_eq!(
            unsupported.notice,
            Some(Notice::Unsupported("2.0.101500".into()))
        );
        // Uninstall's sweep: every folder, not only the logged copies.
        let entries = log.read().unwrap();
        let removed = remove_all(&discord, &entries);
        assert_eq!(removed.len(), 6, "{removed:?}");
        for v in ["2.0.101321", "2.0.101400", "2.0.101500"] {
            let dir = discord.join(format!("phoenix-{v}"));
            assert!(!dir.join("version.dll").exists() && !dir.join(BESIDE_FILE).exists());
            assert!(dir.join("Discord.exe").is_file());
        }
    }

    #[test]
    fn a_foreign_version_dll_in_the_phoenix_folder_is_left_alone() {
        let (_t, e, source, discord) = world();
        let dir = early(&discord, "2.0.101321");
        std::fs::write(dir.join("version.dll"), b"someone else's").unwrap();
        let log = InstallLog::in_dir(&e.data_dir);
        want(&e, &log, &discord).unwrap();
        let placed = ensure(&e, &source, &mut mode(BesideMode::InProcess))
            .unwrap()
            .unwrap();
        assert!(matches!(placed.outcome, Outcome::Foreign { .. }));
        remove_all(&discord, &log.read().unwrap());
        assert_eq!(
            std::fs::read(dir.join("version.dll")).unwrap(),
            b"someone else's"
        );
    }

    #[test]
    fn an_existing_phoecord_install_is_added_to_the_clients_once() {
        let t = tempfile::tempdir().unwrap();
        let local = t.path().join("Local");
        let data = t.path().join("data");
        let mut clients = Vec::new();
        // No PhoeCord install: nothing added, and never asked again.
        assert!(!adopt_phoecord_install(&local, &data, &mut clients));
        assert!(clients.is_empty());
        let t = tempfile::tempdir().unwrap();
        let local = t.path().join("Local");
        let data = t.path().join("data");
        let app = discover::phoenix_app_dir(&local);
        std::fs::create_dir_all(&app).unwrap();
        std::fs::write(app.join("Discord.exe"), crate::pe_version::fake_pe(None)).unwrap();
        let mut clients = vec![t.path().join("Games/DiscordCanary")];
        assert!(adopt_phoecord_install(&local, &data, &mut clients));
        assert_eq!(clients.len(), 2);
        assert_eq!(clients[1], app);
        // Found through `clients` as before, and labelled as PhoeCord's.
        let found = discover::merge(Vec::new(), &clients);
        assert_eq!(found.len(), 1);
        assert!(discover::is_phoecord_install(&found[0]));
        // Once: taken out of `clients` by the user, it stays out.
        let mut clients = Vec::new();
        assert!(!adopt_phoecord_install(&local, &data, &mut clients));
        assert!(clients.is_empty());
        // Already listed (another way to write it): not added twice.
        let t2 = tempfile::tempdir().unwrap();
        let mut clients = vec![local.join("DiscordPhoenix")];
        assert!(!adopt_phoecord_install(&local, t2.path(), &mut clients));
        assert_eq!(clients.len(), 1);
    }

    #[test]
    fn the_phoenix_shortcuts_go_or_start_phoecords_own_install() {
        let t = tempfile::tempdir().unwrap();
        let e = env(Os::Windows, t.path());
        let sys = FakeSystem::default();
        let desktop = t.path().join("Desktop");
        std::fs::create_dir_all(&desktop).unwrap();
        crate::phoenix_release::create_shortcuts(&e, &sys, Some(&desktop)).unwrap();
        let start = crate::shortcut::path(&e, crate::Channel::Phoenix).unwrap();
        let on_desktop = desktop.join("Discord Phoenix (PhoeCord).lnk");
        // A file of the same name PhoeCord did not make is not touched.
        let foreign = t.path().join("Other/Discord Phoenix (PhoeCord).lnk");
        std::fs::create_dir_all(foreign.parent().unwrap()).unwrap();
        std::fs::write(&foreign, b"x").unwrap();
        let app = t.path().join("Local/DiscordPhoenix/app");
        let kept = retire_shortcuts(&e, &sys, Some(&desktop), Some(&app)).unwrap();
        assert_eq!(kept, vec![start.clone(), on_desktop.clone()]);
        assert!(start.exists() && on_desktop.exists());
        assert!(
            sys.calls()
                .iter()
                .any(|c| c.contains("--client") && c.contains("DiscordPhoenix")),
            "{:?}",
            sys.calls()
        );
        // Once per state: the next start rewrites nothing.
        let calls = sys.calls().len();
        assert!(
            retire_shortcuts(&e, &sys, Some(&desktop), Some(&app))
                .unwrap()
                .is_empty()
        );
        assert_eq!(sys.calls().len(), calls);
        let gone = retire_shortcuts(&e, &sys, Some(&desktop), None).unwrap();
        assert_eq!(gone.len(), 2);
        assert!(!start.exists() && !on_desktop.exists());
        assert!(foreign.exists());
    }

    #[test]
    fn a_version_is_new_once_and_the_first_is_no_update() {
        let t = tempfile::tempdir().unwrap();
        assert!(!seen(t.path(), "2.0.1"));
        assert!(!seen(t.path(), "2.0.1"));
        assert!(seen(t.path(), "2.0.2"));
        assert!(!seen(t.path(), "2.0.2"));
        assert!(!seen(t.path(), ""));
    }
}
