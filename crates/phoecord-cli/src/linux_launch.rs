//! `phoecord launch --channel phoenix` on Linux (task 3.4.3): Discord Phoenix started with
//! PhoeCord's loader preloaded (`LD_PRELOAD`), the same `PHOECORD_*` variables as the Windows
//! launch, and the proxy in front of it.
//!
//! The client itself (`Client { exe, root }`) is what discovery found (task 3.4.5); this module only
//! starts it. The pieces are plain functions, tested on every OS; `main.rs` calls them on Linux.
//!
//! - **Loader.** `libphoecord_loader.so` beside the `phoecord` binary, in its `loader` folder (the
//!   release archive), or in `../lib/phoecord` (the `.deb` / `.rpm`): [`loader_path`].
//! - **Transport.** `auto` and `proxy` are the proxy (`--proxy-server`, `HTTPS_PROXY` and
//!   `ALL_PROXY`); the loader's in-process transport needs the network detours' System V entries
//!   (3.4.4), so `auto` does not pick it yet. `in-process`, asked for explicitly, is passed on as
//!   on Windows and the loader logs that it cannot run it.
//! - **Gate-only.** `--gate-only`, `[phoenix] gate_only = "on"` or a gate-only start being
//!   restarted; `"auto"` stays a full start (the check behind it reads PE files).
//! - **Process.** Started from its install folder; the `Child` is kept so `launch` can wait for
//!   it ([`wait_exit`]); a process that is not our child (a restart's `--after-exit`) is waited
//!   for through `/proc`.

use anyhow::{Context, Result};
use phoecord_installer::phoenix::{Choice, Injected, Why};
use phoecord_loader::choice::{ENV_GATE_ONLY, ENV_LAUNCHER, Mode};
use phoecord_proxy::config::PhoenixTransport;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// The loader's file name on Linux.
pub const LOADER_FILE: &str = "libphoecord_loader.so";

/// Where the loader may be for a `phoecord` binary at `proxy_exe`, in order.
pub fn loader_candidates(proxy_exe: &Path) -> Vec<PathBuf> {
    let Some(dir) = proxy_exe.parent() else {
        return vec![PathBuf::from(LOADER_FILE)];
    };
    let mut out = vec![dir.join(LOADER_FILE), dir.join("loader").join(LOADER_FILE)];
    if let Some(prefix) = dir.parent() {
        out.push(prefix.join("lib").join("phoecord").join(LOADER_FILE));
    }
    out
}

/// The first candidate that exists, else the `loader` folder's (the place the error names).
pub fn loader_path(proxy_exe: &Path) -> PathBuf {
    let all = loader_candidates(proxy_exe);
    all.iter()
        .find(|p| p.is_file())
        .or_else(|| all.get(1))
        .or_else(|| all.first())
        .cloned()
        .unwrap_or_else(|| PathBuf::from(LOADER_FILE))
}

/// The transport of a full Linux start: `None` when in-process was asked for and there is no
/// loader to run it.
pub fn mode(requested: PhoenixTransport, has_loader: bool) -> Option<Mode> {
    match requested {
        PhoenixTransport::InProcess if !has_loader => None,
        PhoenixTransport::InProcess => Some(Mode::InProcess),
        PhoenixTransport::Proxy | PhoenixTransport::Auto => Some(Mode::Proxy),
    }
}

/// The start of a full launch: [`phoecord_installer::phoenix::injected`]'s variables
/// (`PHOECORD_TRANSPORT`, the proxy's address in `--proxy-server` and `HTTPS_PROXY`, or the check
/// cache in-process), with `ALL_PROXY` on top for clients that only read that one.
pub fn full(
    client: &phoecord_installer::discover::Client,
    mode: Mode,
    loader: &Path,
    proxy: Option<&str>,
    cache: &Path,
    also: &[PathBuf],
) -> Option<Injected> {
    let choice = Choice {
        mode,
        why: Why::Forced,
        missing: Vec::new(),
        loader: Some(loader.to_path_buf()),
        signatures_hash: None,
        cache_error: None,
    };
    let mut s = phoecord_installer::phoenix::injected(client, &choice, proxy, cache, also)?;
    if let (Mode::Proxy, Some(addr)) = (mode, proxy) {
        for k in ["ALL_PROXY", "all_proxy"] {
            s.env.push((k.to_string(), format!("http://{addr}")));
        }
    }
    Some(s)
}

/// The start of a gate-only launch: no proxy, the loader told to hook the gate only.
pub fn gate_only(
    client: &phoecord_installer::discover::Client,
    loader: &Path,
    also: &[PathBuf],
) -> Injected {
    Injected {
        exe: client.exe.clone(),
        args: Vec::new(),
        env: vec![(ENV_GATE_ONLY.to_string(), "1".to_string())],
        dll: loader.to_path_buf(),
        also: also.to_vec(),
    }
}

/// `LD_PRELOAD` for a start: PhoeCord's loader first, then the user's other libraries, then what
/// the variable already held (colon or space separated, as `ld.so` reads it).
pub fn preload(dll: &Path, also: &[PathBuf], existing: Option<&str>) -> String {
    let mut parts: Vec<String> = std::iter::once(dll)
        .chain(also.iter().map(PathBuf::as_path))
        .map(|p| p.display().to_string())
        .collect();
    for p in existing
        .unwrap_or("")
        .split([':', ' '])
        .filter(|p| !p.is_empty())
    {
        if !parts.iter().any(|q| q == p) {
            parts.push(p.to_string());
        }
    }
    parts.join(":")
}

/// The folder the client starts in: its install folder (`phoenix-x.y.z`), the parent of `bin` for
/// the ELF itself.
pub fn work_dir(exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?;
    match (dir.file_name(), dir.parent()) {
        (Some(n), Some(up)) if n == "bin" => Some(up.to_path_buf()),
        _ => Some(dir.to_path_buf()),
    }
}

/// The command for `s`: its exe, arguments and variables, `LD_PRELOAD`, and where the settings
/// page's "Restart Discord" finds this program again ([`ENV_LAUNCHER`]).
pub fn command(
    s: &Injected,
    existing_preload: Option<&str>,
    launcher: Option<&Path>,
) -> std::process::Command {
    let mut c = std::process::Command::new(&s.exe);
    c.args(&s.args);
    c.envs(s.env.iter().map(|(k, v)| (k, v)));
    c.env("LD_PRELOAD", preload(&s.dll, &s.also, existing_preload));
    if let Some(l) = launcher {
        c.env(ENV_LAUNCHER, l);
    }
    if let Some(d) = work_dir(&s.exe) {
        c.current_dir(d);
    }
    c
}

/// The clients this process started, so [`wait_exit`] can reap them.
fn children() -> &'static Mutex<HashMap<u32, std::process::Child>> {
    static C: std::sync::OnceLock<Mutex<HashMap<u32, std::process::Child>>> =
        std::sync::OnceLock::new();
    C.get_or_init(Default::default)
}

/// Starts `s` with the loader preloaded; returns the process id.
pub fn spawn(s: &Injected) -> Result<u32> {
    let launcher = std::env::current_exe().ok();
    let existing = std::env::var("LD_PRELOAD").ok();
    let child = command(s, existing.as_deref(), launcher.as_deref())
        .spawn()
        .with_context(|| format!("starting {}", s.exe.display()))?;
    let pid = child.id();
    if let Ok(mut c) = children().lock() {
        c.insert(pid, child);
    }
    Ok(pid)
}

/// Blocks until the process `pid` ends; its exit code when it was started by [`spawn`] (a
/// signal's end is `128 + signal`, as a shell says it), else 0 once it is gone.
pub fn wait_exit(pid: u32) -> Result<u32> {
    let child = children().lock().ok().and_then(|mut c| c.remove(&pid));
    if let Some(mut child) = child {
        let status = child
            .wait()
            .with_context(|| format!("waiting for process {pid}"))?;
        use std::os::unix::process::ExitStatusExt;
        let code = status
            .code()
            .or_else(|| status.signal().map(|s| 128 + s))
            .unwrap_or(0);
        return Ok(u32::try_from(code).unwrap_or(0));
    }
    let proc = PathBuf::from(format!("/proc/{pid}"));
    while proc.exists() && !is_zombie(&proc) {
        std::thread::sleep(Duration::from_millis(250));
    }
    Ok(0)
}

/// A process that has ended but was not reaped yet (`Z` in `/proc/<pid>/stat`).
fn is_zombie(proc: &Path) -> bool {
    std::fs::read_to_string(proc.join("stat"))
        .ok()
        .and_then(|s| {
            s.rsplit_once(')')
                .map(|(_, r)| r.trim_start().starts_with('Z'))
        })
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use phoecord_installer::Channel;
    use phoecord_installer::discover::{Client, Source};

    fn client() -> Client {
        Client {
            channel: Channel::Phoenix,
            source: Source::Native,
            root: PathBuf::from("/home/u/.config/discord/phoenix-2.0.101321"),
            exe: PathBuf::from("/home/u/.config/discord/phoenix-2.0.101321/Discord"),
            version: Some("2.0.101321".into()),
        }
    }

    #[test]
    fn the_loader_is_looked_for_beside_the_binary_then_in_its_folders() {
        let c = loader_candidates(Path::new("/opt/phoecord/phoecord"));
        assert_eq!(
            c,
            vec![
                PathBuf::from("/opt/phoecord/libphoecord_loader.so"),
                PathBuf::from("/opt/phoecord/loader/libphoecord_loader.so"),
                PathBuf::from("/opt/lib/phoecord/libphoecord_loader.so"),
            ]
        );
        let pkg = loader_candidates(Path::new("/usr/bin/phoecord"));
        assert_eq!(
            pkg[2],
            PathBuf::from("/usr/lib/phoecord/libphoecord_loader.so")
        );
        assert_eq!(
            loader_path(Path::new("/nowhere/bin/phoecord")),
            PathBuf::from("/nowhere/bin/loader/libphoecord_loader.so"),
            "none there: the release archive's place"
        );
    }

    #[test]
    fn auto_is_the_proxy_on_linux() {
        assert_eq!(mode(PhoenixTransport::Auto, true), Some(Mode::Proxy));
        assert_eq!(mode(PhoenixTransport::Proxy, true), Some(Mode::Proxy));
        assert_eq!(
            mode(PhoenixTransport::InProcess, true),
            Some(Mode::InProcess)
        );
        assert_eq!(mode(PhoenixTransport::InProcess, false), None);
    }

    #[test]
    fn a_proxy_start_gets_the_windows_variables_and_all_proxy() {
        let so = Path::new("/opt/phoecord/loader/libphoecord_loader.so");
        let s = full(
            &client(),
            Mode::Proxy,
            so,
            Some("127.0.0.1:8080"),
            Path::new("/data/phoenix-check.json"),
            &[],
        )
        .unwrap();
        let env: HashMap<_, _> = s.env.iter().cloned().collect();
        assert_eq!(
            env.get("PHOECORD_TRANSPORT").map(String::as_str),
            Some("proxy")
        );
        assert_eq!(
            env.get("HTTPS_PROXY").map(String::as_str),
            Some("http://127.0.0.1:8080")
        );
        assert_eq!(
            env.get("ALL_PROXY").map(String::as_str),
            Some("http://127.0.0.1:8080")
        );
        assert!(
            s.args
                .contains(&"--proxy-server=http://127.0.0.1:8080".to_string())
        );
        assert_eq!(s.dll, so);
        let inproc = full(
            &client(),
            Mode::InProcess,
            so,
            None,
            Path::new("/c.json"),
            &[],
        )
        .unwrap();
        let env: HashMap<_, _> = inproc.env.iter().cloned().collect();
        assert_eq!(
            env.get("PHOECORD_TRANSPORT").map(String::as_str),
            Some("in-process")
        );
        assert_eq!(
            env.get("PHOECORD_CHECK_CACHE").map(String::as_str),
            Some("/c.json")
        );
        assert!(!env.contains_key("ALL_PROXY"));
        let gate = gate_only(&client(), so, &[]);
        assert_eq!(gate.env, vec![(ENV_GATE_ONLY.to_string(), "1".to_string())]);
    }

    #[test]
    fn ld_preload_puts_phoecord_first_and_keeps_the_rest() {
        let so = Path::new("/a/libphoecord_loader.so");
        assert_eq!(preload(so, &[], None), "/a/libphoecord_loader.so");
        assert_eq!(
            preload(
                so,
                &[PathBuf::from("/b/mod.so")],
                Some("/c/x.so /d/y.so:/a/libphoecord_loader.so")
            ),
            "/a/libphoecord_loader.so:/b/mod.so:/c/x.so:/d/y.so"
        );
    }

    #[test]
    fn the_client_starts_in_its_install_folder() {
        assert_eq!(
            work_dir(Path::new("/p/phoenix-2.0.1/bin/discord-phoenix")),
            Some(PathBuf::from("/p/phoenix-2.0.1"))
        );
        assert_eq!(
            work_dir(Path::new("/p/phoenix-2.0.1/Discord")),
            Some(PathBuf::from("/p/phoenix-2.0.1"))
        );
        let s = gate_only(&client(), Path::new("/a/l.so"), &[]);
        let c = command(&s, Some("/x.so"), Some(Path::new("/usr/bin/phoecord")));
        let envs: HashMap<String, String> = c
            .get_envs()
            .filter_map(|(k, v)| Some((k.to_str()?.into(), v?.to_str()?.into())))
            .collect();
        assert_eq!(envs["LD_PRELOAD"], "/a/l.so:/x.so");
        assert_eq!(envs[ENV_LAUNCHER], "/usr/bin/phoecord");
        assert_eq!(envs[ENV_GATE_ONLY], "1");
        assert_eq!(
            c.get_current_dir(),
            Some(Path::new("/home/u/.config/discord/phoenix-2.0.101321"))
        );
    }
}
