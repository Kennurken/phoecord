//! `DllMain` and the worker thread.
//!
//! `DllMain` runs under the loader lock, so it does the bare minimum: disable thread
//! notifications and, in the main client process only, start the worker with a raw
//! `CreateThread`. Electron child processes (`--type=` on the command line) load the DLL too, for
//! export forwarding, and then do nothing else. Everything else (log file, client
//! version, signatures, hooks) happens on the worker once the lock is released.

use crate::{
    ipc::{self, Msg},
    log::Logger,
    pipe, signatures, version,
};
use std::{
    ffi::c_void,
    panic,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::{CloseHandle, HMODULE, TRUE},
        System::{
            Environment::GetCommandLineW,
            LibraryLoader::{DisableThreadLibraryCalls, GetModuleHandleW},
            SystemServices::{DLL_PROCESS_ATTACH, DLL_PROCESS_DETACH},
            Threading::CreateThread,
        },
    },
    core::BOOL,
};

/// `DllMain`. Exported by name so the loader finds it; not part of the forwarded API.
///
/// # Safety
/// Called by the Windows loader only.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllMain(module: HMODULE, reason: u32, reserved: *mut c_void) -> BOOL {
    match reason {
        DLL_PROCESS_ATTACH => {
            // SAFETY: `module` is this DLL's handle; `worker` has the thread-start signature and
            // needs no argument. The thread handle is closed straight away (we never join).
            unsafe {
                DisableThreadLibraryCalls(module);
                if is_child() {
                    return TRUE;
                }
                // Gate-only (2.4.30): the access gate's hook and nothing else, for a build
                // PhoeCord was not checked on (`choice::ENV_GATE_ONLY`).
                let gate_only = crate::choice::gate_only_from_env();
                // `full_ready` (2.2.7): `IDENTIFY` leaves before the worker could hook it, so this
                // one hook goes in now, before the client's code runs (no logging here).
                #[cfg(target_arch = "x86_64")]
                if !gate_only {
                    crate::hooks::client_state::early_install();
                }
                // `access_gate` (2.4.26): searches live (no signature table entry involved,
                // `hooks::access_gate`'s module doc); installed early so it is in before the
                // client's own sign-in path runs, the same reasoning as `client_state` above.
                #[cfg(target_arch = "x86_64")]
                crate::hooks::access_gate::early_install();
                // 2.2.4: every outgoing frame, `IDENTIFY` too, in an in-process launch.
                #[cfg(target_arch = "x86_64")]
                if !gate_only {
                    crate::hooks::gateway_send_text::early_install();
                }
                // 2.3.19: the rail builds its rows from the first frames; the list detours pass
                // through until the worker turns them on.
                #[cfg(target_arch = "x86_64")]
                if !gate_only {
                    crate::hooks::lists::early_install();
                }
                let h = CreateThread(
                    std::ptr::null(),
                    0,
                    Some(worker),
                    std::ptr::null(),
                    0,
                    std::ptr::null_mut(),
                );
                if !h.is_null() {
                    CloseHandle(h);
                }
            }
        }
        // FreeLibrary (reserved == null), not process exit: hooks point into this image, so they
        // must be removed before it is unmapped. On process exit nothing needs undoing.
        DLL_PROCESS_DETACH if reserved.is_null() => {
            #[cfg(target_arch = "x86_64")]
            crate::hooks::detour::uninstall_poll();
            if let Ok(set) = crate::hook::global().try_lock() {
                let _ = set.uninstall_all();
            }
        }
        _ => {}
    }
    TRUE
}

/// Whether this process is an Electron child (command line has `--type=`).
fn is_child() -> bool {
    // SAFETY: `GetCommandLineW` returns a pointer to the process's own NUL-terminated command
    // line, valid for the life of the process; it takes no locks, so it is fine under the loader
    // lock. The length is found by scanning to the terminator.
    let cmd = unsafe {
        let p = GetCommandLineW();
        if p.is_null() {
            return false;
        }
        let mut n = 0;
        while *p.add(n) != 0 {
            n += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
    };
    version::is_child_process(&cmd)
}

/// Detects the build from the exe mapped in this process. `.text`'s hash is then taken from the
/// exe file on disk ([`version::file_text_hash`]) when it can be read, because another DLL loaded
/// before this worker runs (a mod such as Sunbird) may have patched code in memory already.
///
/// Returns the build and the mapped image when its code differs from the file's, which is when
/// [`analyze`] finds functions in the file's bytes instead (see [`version::file_text`]).
fn detect(
    log: &Logger,
    exe: &std::path::Path,
) -> Result<(version::ClientVersion, Option<&'static [u8]>), String> {
    let (mut v, image) = detect_in_memory()?;
    let mut patched = None;
    match version::file_text_hash(image, exe) {
        Ok(h) if h == v.text_hash => {}
        Ok(h) => {
            patched = Some(image);
            log.log(&format!(
                "in-memory .text differs from {} (sha256 {}): another DLL changed code before the \
                 loader; the build is identified by the file",
                exe.display(),
                v.text_hash
            ));
            v.text_hash = h;
        }
        Err(e) => log.log(&format!(
            "cannot hash .text of {}: {e}; using the in-memory hash",
            exe.display()
        )),
    }
    Ok((v, patched))
}

/// Detects the build from the exe already mapped in this process: no file read.
fn detect_in_memory() -> Result<(version::ClientVersion, &'static [u8]), String> {
    // SAFETY: a null module name returns the host exe's base, mapped for the life of the process.
    // The first page holds the PE headers (the loader maps whole pages); `SizeOfImage` bytes from
    // the base are the mapped image, and we read only the headers, `.text` and the version
    // resource, all of which are mapped.
    let image = unsafe {
        let base = GetModuleHandleW(std::ptr::null()) as *const u8;
        if base.is_null() {
            return Err("cannot get host module handle".into());
        }
        let size = crate::pe::Pe::image_size(std::slice::from_raw_parts(base, 0x1000))
            .map_err(|e| e.to_string())?;
        std::slice::from_raw_parts(base, size)
    };
    let v = version::detect_mapped(image).map_err(|e| e.to_string())?;
    Ok((v, image))
}

unsafe extern "system" fn worker(_: *mut c_void) -> u32 {
    // A panic must never unwind into the client's process.
    let _ = panic::catch_unwind(run);
    // 2.3.19: the lists' early order runs only once the worker confirmed it on this build; any
    // way out of `run` that did not (an unknown build, an early return, a panic) turns it off.
    #[cfg(all(windows, target_arch = "x86_64"))]
    let _ = panic::catch_unwind(|| {
        if crate::hooks::lists::settle() {
            Logger::from_env()
                .log("lists: early order off (the worker did not confirm it on this build)");
        }
    });
    0
}

/// What the worker tells the proxy about the UI layer.
struct Report {
    version: version::ClientVersion,
    detect_ms: u64,
    ui: bool,
    reason: Option<String>,
}

fn run() {
    let log = Logger::from_env();
    #[cfg(target_arch = "x86_64")]
    configure_restart(&log);
    #[cfg(target_arch = "x86_64")]
    configure_taskbar(&log);
    #[cfg(target_arch = "x86_64")]
    start_oneko(&log);
    #[cfg(target_arch = "x86_64")]
    configure_full_ready(&log);
    #[cfg(target_arch = "x86_64")]
    configure_access_gate(&log);
    // Logged here, not from inside `analyze`: `access_gate`'s search needs no signature table
    // entry, so its result must not depend on whether `analyze` can identify the build from one
    // (an unknown build is exactly the case worth seeing this hook's result on — and the one it
    // was live-verified on, module doc).
    #[cfg(target_arch = "x86_64")]
    report_access_gate(&log);
    if crate::choice::gate_only_from_env() {
        // Gate-only (2.4.30): the access gate and Phoenix's own restart through `phoecord
        // launch` (so the next start is gate-only too); no other hook, no plugins, no transport.
        return log.log(&format!(
            "phoecord-loader {} gate-only: the access gate is the only hook",
            env!("CARGO_PKG_VERSION")
        ));
    }
    if let Some(r) = analyze(&log) {
        report_to_proxy(&log, r);
    }
}

/// One log line when the running Phoenix is not the build `signatures/discord.json` supports
/// (2.4.22); the compiled-in manifest only, so the loader never reaches the network for it.
fn warn_unsupported(log: &Logger, installed: Option<&str>) {
    let manifest = crate::supported::Manifest::builtin();
    if let Some(line) = crate::supported::mismatch_line(installed, &manifest) {
        log.log(&line);
    }
}

/// Retries in the background (this is our own thread, never the client's), a few times, then
/// gives up quietly: no proxy means a client started without `phoecord run`, which is fine.
fn report_to_proxy(log: &Logger, r: Report) {
    let name = match pipe::current_pipe_name() {
        Ok(n) => n,
        Err(e) => return log.log(&format!("ipc: cannot name the pipe: {e}")),
    };
    let msgs = [
        Msg::Hello {
            loader_version: env!("CARGO_PKG_VERSION").to_string(),
            client_version: r.version.file_version.clone(),
            text_hash: r.version.text_hash.clone(),
            pid: std::process::id(),
            detect_ms: r.detect_ms,
        },
        Msg::Status {
            ui: r.ui,
            reason: r.reason,
        },
    ];
    let mut last = None;
    for (i, delay) in ipc::CONNECT_DELAYS_MS.iter().enumerate() {
        std::thread::sleep(Duration::from_millis(*delay));
        match pipe::send_all(&name, &msgs) {
            Ok(()) => {
                return log.log(&format!("ipc: reported to the proxy (attempt {})", i + 1));
            }
            Err(e) => last = Some(e),
        }
    }
    if let Some(e) = last {
        log.log(&format!(
            "ipc: no proxy reachable on {name} ({e}); giving up, the client runs without it"
        ));
    }
}

/// Identifies the build and resolves signatures; `None` when the build is unknown.
fn analyze(log: &Logger) -> Option<Report> {
    let exe = std::env::current_exe().unwrap_or_default();
    log.log(&format!(
        "phoecord-loader {} started in {}",
        env!("CARGO_PKG_VERSION"),
        exe.display()
    ));
    // Set by `phoecord launch --channel phoenix` (2.2.8): in `in-process` the loader starts the
    // transport itself (2.2.7, after the build is known).
    let launched = crate::choice::Launched::from_env();
    match &launched {
        Some(l) => log.log(&format!("launched with transport {}", l.mode.name())),
        None => log.log("no transport from phoecord launch: proxy-era behaviour"),
    }

    let started = Instant::now();
    let (v, patched_image) = match detect(log, &exe) {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("cannot identify client build: {e}"));
            return None;
        }
    };
    let detect_ms = started.elapsed().as_millis() as u64;
    log.log(&format!(
        "client build: version {} .text sha256 {} (detected in {detect_ms} ms)",
        v.file_version.as_deref().unwrap_or("unknown"),
        v.text_hash,
    ));
    if version::ClientKind::of(&exe.to_string_lossy(), v.file_version.as_deref())
        == version::ClientKind::Phoenix
    {
        warn_unsupported(log, v.file_version.as_deref());
    }
    let off = |v: version::ClientVersion, reason: &str| {
        Some(Report {
            version: v,
            detect_ms,
            ui: false,
            reason: Some(reason.to_string()),
        })
    };

    // The compiled-in public tables, with a hot-fix folder on top when there is one (2.2.10).
    let dir = signatures::default_dir(std::env::var_os("LOCALAPPDATA"));
    let (set, errors) = signatures::SignatureSet::load_with_builtin(dir.as_deref());
    for (file, e) in errors {
        log.log(&format!("signature file {file} skipped: {e}"));
    }
    if let Some(dir) = dir.as_deref() {
        for line in signatures::SignatureSet::shrinking_hot_fixes(dir) {
            log.log(&line);
        }
    }
    // A build without a table still gets what the structural locators find (2.4.22): the
    // in-process transport's targets; the UI hooks, which have no structural locator, stay off.
    let (key, sigs): (&str, &[signatures::Signature]) = match set.select(&v) {
        Some(found) => found,
        None => {
            log.log(
                "unknown client build: no signature table; structural locators only, the hooks that need a table stay off (theme and tweaks, which need none, still run, so the proxy may report the UI layer on)",
            );
            ("none (structural locators only)", &[])
        }
    };

    // SAFETY: a null module name returns the handle of the host exe, which is mapped for the
    // life of the process; `.text` is readable memory of `text_len` bytes at `base + text_rva`
    // (the section's virtual size from the exe's own headers).
    let text = unsafe {
        let base = GetModuleHandleW(std::ptr::null()) as *const u8;
        if base.is_null() {
            log.log("cannot get host module handle");
            return off(v, "cannot get host module handle");
        }
        std::slice::from_raw_parts(base.add(v.text_rva as usize), v.text_len as usize)
    };
    // Code another DLL patched in memory (Sunbird jumps out of the start of the functions it takes
    // over) cannot be matched by its own bytes: they are looked for in the file's `.text`, whose
    // offsets are the same RVAs, and hooked in the running code, on top of that patch.
    let pristine = patched_image.and_then(|image| match version::file_text(image, &exe) {
        Ok(t) => {
            log.log("functions are located in the exe file's .text; hooks go on the running code");
            Some(t)
        }
        Err(e) => {
            log.log(&format!(
                "cannot read .text of {}: {e}; locating in the patched memory, functions another                  DLL changed will not be found",
                exe.display()
            ));
            None
        }
    });
    locate_structural(log, &v, pristine.as_deref());
    let text = pristine.as_deref().unwrap_or(text);
    log.log(&format!("using signature table {key}"));
    let mut missed = 0;
    for (name, r) in signatures::resolve_all(sigs, text, v.text_rva) {
        // Hooked from `DllMain` already: its first bytes are the hook's jump now, so a rescan
        // cannot match; `report_full_ready` checks it instead.
        #[cfg(target_arch = "x86_64")]
        if (name == crate::found::CLIENT_STATE && crate::hooks::client_state::installed())
            || (name == crate::found::GATEWAY_SEND_TEXT && crate::hooks::gateway_send_text::early())
            || (name == crate::found::RAIL_ITEMS_CLONE && crate::hooks::lists::early_rail())
            || (name == crate::found::DM_LIST_IDS && crate::hooks::lists::early_dm())
        {
            log.log(&format!(
                "signature {name}: hooked before the client started"
            ));
            continue;
        }
        match r {
            Ok(rva) => log.log(&format!("signature {name}: rva {rva:#x}")),
            Err(e) => {
                missed += 1;
                log.log(&format!("signature {name}: {e}; its feature stays off"));
            }
        }
    }
    let kind = version::ClientKind::of(&exe.to_string_lossy(), v.file_version.as_deref());
    let mut menu = false;
    let mut patched = false;
    #[cfg(target_arch = "x86_64")]
    report_full_ready(log, sigs);
    #[cfg(target_arch = "x86_64")]
    report_send_text(log, sigs);
    if kind == version::ClientKind::Phoenix {
        let found = report_network_plan(log, sigs, text, &v, image_len());
        match launched
            .as_ref()
            .filter(|l| l.mode == crate::choice::Mode::InProcess)
        {
            Some(l) => start_in_process(l, found, &v.text_hash),
            // The proxy keeps the wire; the loader still learns from the dispatches (2.4.28).
            None if crate::hooks::skip::skipped("observer") => {
                log.log("gateway observer: off (skipped)")
            }
            None => install_gateway_observer(log, &found),
        }
        use crate::hooks::skip::skipped;
        let patches = !skipped("patches");
        menu = !skipped("context_menu") && install_context_menus(log, sigs, text, &v);
        if patches {
            patched = install_behaviour_patches(log, sigs, text, &v);
            patched |= install_no_unblock_to_jump(log, sigs, text, &v);
            patched |= install_show_all_message_buttons(log, sigs, text, &v);
            patched |= install_edit_last_patch(log, sigs, text, &v);
            patched |= install_emoji_command_patch(log, sigs, text, &v);
            patched |= install_list_order(log, sigs, text, &v);
            patched |= install_volume_booster(log, sigs, text, &v);
            patched |= install_avatar_zoom(log, sigs, text, &v);
            patched |= install_picture_hook(log, sigs, text, &v);
            patched |= install_attachment_size(log, sigs, text, &v);
        }
        patched |= install_view_wraps(log, sigs, text, &v);
        if patches {
            patched |= install_settings_page(log, sigs, text, &v);
            patched |= install_theme(log);
            patched |= install_tweaks(log);
            patched |= install_no_accidental_calls(log);
            patched |= install_collapse_channels(log);
            patched |= install_sound_volume(log);
            patched |= install_gif_paste(log);
            patched |= install_font_changer(log);
            patched |= install_frame_scripts(log);
            patched |= install_no_mosaic(log);
        }
    } else {
        log.log("Electron client: the in-process network hooks do not apply");
    }
    if menu || patched {
        return Some(Report {
            version: v,
            detect_ms,
            ui: true,
            reason: None,
        });
    }
    let reason = if missed > 0 {
        format!("{missed} signature(s) did not match")
    } else {
        "signatures resolved, no UI hook installed".to_string()
    };
    off(v, &reason)
}

/// `[phoenix] full_ready` for the early `client_state` hook, read first thing (the hook may run
/// about 0.35 s after start). A missing or unreadable config leaves the default, on.
#[cfg(target_arch = "x86_64")]
fn configure_full_ready(log: &Logger) {
    use phoecord_transport::config::{Config, Paths};
    let paths = Paths::resolve();
    if !paths.config.is_file() {
        return;
    }
    match Config::load(&paths.config) {
        Ok(cfg) => crate::hooks::client_state::configure(cfg.phoenix.full_ready),
        Err(e) => log.log(&format!(
            "full_ready: {} not readable ({e:#}); on by default",
            paths.config.display()
        )),
    }
}

/// `[phoenix] access_gate` for the early `access_gate` hook (task 2.4.26), read first thing. A
/// missing or unreadable config leaves the default, on. The hook installs (or not) from
/// `DllMain` regardless of this setting; this only flips whether an installed hook answers
/// "no gate" or passes through (`hooks::access_gate`'s module doc).
#[cfg(target_arch = "x86_64")]
fn configure_access_gate(log: &Logger) {
    use phoecord_transport::config::{Config, Paths};
    let paths = Paths::resolve();
    if !paths.config.is_file() {
        return;
    }
    match Config::load(&paths.config) {
        Ok(cfg) => crate::hooks::access_gate::configure(cfg.phoenix.access_gate),
        Err(e) => log.log(&format!(
            "access_gate: {} not readable ({e:#}); on by default",
            paths.config.display()
        )),
    }
}

/// Phoenix's own restart (Ctrl+R) through `phoecord launch` (`hooks::restart`), so the new process
/// gets the loader again. Only in a client a `phoecord launch` started and said where it is.
#[cfg(target_arch = "x86_64")]
fn configure_restart(log: &Logger) {
    let Some(launcher) = std::env::var_os(crate::choice::ENV_LAUNCHER)
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_file())
    else {
        return log.log("restart: off (not started by phoecord launch)");
    };
    let proxy =
        crate::choice::Launched::from_env().is_some_and(|l| l.mode == crate::choice::Mode::Proxy);
    let installed = match crate::hook::global().lock() {
        Ok(mut set) => crate::hooks::restart::prepare(
            &mut set,
            launcher.clone(),
            proxy,
            crate::log::default_log_path(),
        )
        .and_then(|()| set.install_all().map_err(|e| e.to_string())),
        Err(_) => Err("hook set poisoned".into()),
    };
    match installed {
        Ok(()) => log.log(&format!(
            "restart: Phoenix's own restart goes through {}",
            launcher.display()
        )),
        Err(e) => log.log(&format!("restart: off ({e})")),
    }
}

/// Pins made from the running Phoenix window start through `phoecord launch` (`taskbar`, #416).
/// Only in a client a `phoecord launch` started and said where it is.
#[cfg(target_arch = "x86_64")]
fn configure_taskbar(log: &Logger) {
    let Some(launcher) = std::env::var_os(crate::choice::ENV_LAUNCHER)
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_file())
    else {
        return log.log("taskbar: off (not started by phoecord launch)");
    };
    // The window may not exist yet: the thread waits for it and logs the result itself.
    crate::taskbar::start(launcher);
}

/// oneko's cat (P.79): its own window over the client, when `[plugins.oneko]` is on at start.
#[cfg(target_arch = "x86_64")]
fn start_oneko(log: &Logger) {
    use phoecord_transport::config::{Config, Paths};
    let on = Config::load(&Paths::resolve().config)
        .map(|c| c.is_enabled(crate::oneko_window::ID))
        .unwrap_or(false);
    if on {
        // The thread fetches the sprite sheet, waits for the window and logs the result itself.
        crate::oneko_window::start();
    } else {
        log.log("oneko: off");
    }
}

/// Logs what the early `access_gate` hook (2.4.26) did. Unlike `report_full_ready`, there is no
/// hashed-table re-check afterwards: the hook's search is live (no `signatures/*.toml` entry to
/// compare against), so `early_install`'s own result, logged here, is the whole story.
#[cfg(target_arch = "x86_64")]
fn report_access_gate(log: &Logger) {
    let Some(status) = crate::hooks::access_gate::status() else {
        return;
    };
    log.log(&format!("access_gate: {status}"));
}

/// How long the worker waits to report the first emptied `IDENTIFY`.
#[cfg(target_arch = "x86_64")]
const FULL_READY_WAIT: Duration = Duration::from_secs(30);

/// Logs what the early `client_state` hook did and checks it against the hashed build's table.
#[cfg(target_arch = "x86_64")]
fn report_full_ready(log: &Logger, sigs: &[signatures::Signature]) {
    use crate::hooks::client_state as cs;
    let Some(status) = cs::status() else { return };
    log.log(&format!("full_ready: {status}"));
    match cs::confirm(sigs, structural()) {
        // `IDENTIFY` may still be ahead (the client connects the gateway after its first REST
        // calls): wait for it on a thread of our own, never the client's.
        Ok(_) => {
            std::thread::spawn(|| {
                let log = Logger::from_env();
                let started = Instant::now();
                while started.elapsed() < FULL_READY_WAIT {
                    let (n, len) = cs::emptied();
                    if n > 0 {
                        return log.log(&format!(
                            "full_ready: IDENTIFY's client_state sent its {len} guild versions as {{}}"
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                log.log(&format!(
                    "full_ready: no IDENTIFY emptied in {} s (full_ready off, or no guild versions)",
                    FULL_READY_WAIT.as_secs()
                ));
            });
        }
        Err(e) if e == "not installed" => {}
        Err(e) => log.log(&format!("full_ready: {e}")),
    }
}

/// Logs what the early `send_text` hook (2.2.4) did and checks it against the hashed build's table.
#[cfg(target_arch = "x86_64")]
fn report_send_text(log: &Logger, sigs: &[signatures::Signature]) {
    use crate::hooks::gateway_send_text as text;
    let Some(status) = text::status() else { return };
    log.log(&format!("gateway send: {status}"));
    if text::early()
        && let Err(e) = text::confirm(sigs, structural())
    {
        log.log(&format!("gateway send: {e}"));
    }
}

/// MessageLogger's patch of the message menu (2.4.11): a message it keeps after its deletion
/// shows no actions that would fail on it. On with `[plugins.message_logger] enabled = true`;
/// `push_rva` is the menu's append helper, whose cleanup leads to the record's drop glue.
#[cfg(target_arch = "x86_64")]
fn hide_deleted_actions(
    log: &Logger,
    scan: &crate::hooks::found::Scan<'_>,
    push_rva: u32,
    base: usize,
) -> Option<crate::hooks::context_menu::HideDeleted> {
    use phoecord_transport::config::{Config, Paths};
    let id = "message_logger";
    let paths = Paths::resolve();
    if !paths.config.is_file() || !Config::load(&paths.config).is_ok_and(|c| c.is_enabled(id)) {
        return None;
    }
    match scan.menu_item_drop(push_rva) {
        Ok(f) => Some(crate::hooks::context_menu::HideDeleted {
            drop: base + f.rva as usize,
            deleted: crate::hooks::deleted_messages::deleted,
        }),
        Err(e) => {
            log.log(&format!(
                "{id}: a deleted message's menu keeps its actions ({e})"
            ));
            None
        }
    }
}

/// The context menu hooks (2.3.5, 2.3.11): plugin entries in Phoenix's own menus. Its entries and
/// clicks go to the engine of an in-process launch, or to the proxy over the loader IPC. Returns
/// whether it is on.
fn install_context_menus(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        use crate::hooks::context_menu::{self, IdSource, MenuSink, MenuTarget};
        use crate::ui::context_menu as layout;
        use phoecord_core::MenuKind;
        // Without the entry record's layout (a build whose message menu inlines its push, 2.0.101441)
        // only the server menu can be on: its records and their pass are its own.
        let menus = layout::for_build(v.file_version.as_deref());
        if menus.is_none() {
            log.log(&format!(
                "context menu: no menu layout for build {}; the message, user and channel menus are off",
                v.file_version.as_deref().unwrap_or("unknown")
            ));
        }
        let scan = crate::hooks::found::Scan {
            sigs,
            text,
            text_rva: v.text_rva,
            image_len: image_len(),
            structural: structural(),
            build: v.file_version.as_deref().unwrap_or(""),
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let mut targets = Vec::new();
        let mut server_size = None;
        match menus.map(|_| scan.message_menu()) {
            None => {}
            Some(Ok(f)) => targets.push(MenuTarget {
                kind: MenuKind::Message,
                push: base + f.rva as usize,
                after_anchor: f
                    .target
                    .after_anchor_rva
                    .map_or(0, |rva| base + rva as usize),
                anchor_id: Some(crate::ui::context_menu::MESSAGE_ANCHOR_ID),
                ids: IdSource::BuildCall(base + f.target.build_call_rva as usize),
                hide: hide_deleted_actions(log, &scan, f.rva, base),
            }),
            Some(Err(e)) => log.log(&format!("context menu: message menu off ({e})")),
        }
        let found = |name: &str| {
            structural().and_then(|s| s.rva(name)).map(|r| {
                r.and_then(|rva| {
                    (rva < scan.image_len)
                        .then_some(base + rva as usize)
                        .ok_or_else(|| format!("{rva:#x} is outside the image"))
                })
            })
        };
        for (kind, at) in [
            (MenuKind::User, menus.and_then(|m| m.user)),
            (MenuKind::Channel, menus.map(|m| m.channel)),
            (MenuKind::Server, menus.map(|m| m.server)),
        ] {
            if menus.is_none() && kind != MenuKind::Server {
                continue;
            }
            // The user menu's ids come from its builder's arguments wherever the structural
            // locator finds the builder (both builds), else from a native entry's closure.
            let ids = match (kind, at) {
                (MenuKind::User, closure) => match scan.user_menu_builder() {
                    Ok(rva) => IdSource::BuilderArgs(base + rva as usize),
                    Err(e) => match closure {
                        Some(c) => IdSource::Closure(c),
                        None => {
                            log.log(&format!("context menu: user menu off ({e})"));
                            continue;
                        }
                    },
                },
                // Discord 2.0.x's server menu: entries without a handler of their own, clicks
                // through the menu's id dispatcher (`phoecord-sigs` finds it only there), shown in
                // one PhoeCord submenu filled by the menu's submenu builder (2.4.33).
                (MenuKind::Server, closure) => {
                    match (found("server_menu_dispatch"), found("server_menu_submenu")) {
                        (Some(Ok(entry)), Some(Ok(submenu))) => IdSource::Dispatcher {
                            entry,
                            submenu,
                            records: None,
                        },
                        (Some(Ok(_)), miss) => {
                            let why = match miss {
                                Some(Err(e)) => e,
                                _ => "not located".to_owned(),
                            };
                            log.log(&format!(
                                "context menu: server menu off (no submenu builder: {why})"
                            ));
                            continue;
                        }
                        _ => match closure {
                            Some(c) => IdSource::Closure(c),
                            None => continue,
                        },
                    }
                }
                (_, Some(c)) => IdSource::Closure(c),
                (_, None) => continue,
            };
            let anchor_id = match ids {
                IdSource::Dispatcher { .. } => Some(layout::SERVER_ANCHOR_ID),
                _ => None,
            };
            match scan.context_menu(kind) {
                Ok(f) => targets.push(MenuTarget {
                    kind,
                    push: base + f.rva as usize,
                    after_anchor: base + f.target.after_anchor_rva as usize,
                    anchor_id,
                    ids,
                    hide: None,
                }),
                // The 2.0.x server menu with no push helper (2.0.101441 inlines `Vec::push`): its
                // PhoeCord record goes into its finished records, through the client's allocator.
                Err(e) => match (ids, server_records(&scan, &found)) {
                    (IdSource::Dispatcher { entry, submenu, .. }, Ok(records)) => {
                        log.log(&format!(
                            "context menu: server menu without a push helper ({e}); its PhoeCord record goes into its {:#x}-byte records",
                            records.size
                        ));
                        server_size = Some(records.size);
                        targets.push(MenuTarget {
                            kind,
                            push: 0,
                            after_anchor: 0,
                            anchor_id,
                            ids: IdSource::Dispatcher {
                                entry,
                                submenu,
                                records: Some(records),
                            },
                            hide: None,
                        });
                    }
                    (IdSource::Dispatcher { .. }, Err(why)) => {
                        log.log(&format!("context menu: server menu off ({e}; and {why})"))
                    }
                    _ => log.log(&format!("context menu: {} menu off ({e})", kind.name())),
                },
            }
        }
        let Some(item_size) = menus.map(|m| m.item_size).or(server_size) else {
            return false;
        };
        if targets.is_empty() {
            return false;
        }
        let names: Vec<&str> = targets.iter().map(|t| t.kind.name()).collect();
        let names = names.join(", ");
        let sink: std::sync::Arc<dyn MenuSink> = match crate::start::running() {
            Some(t) => {
                crate::shell::register_outside();
                std::sync::Arc::new(InProcessMenu(t))
            }
            None => match pipe::current_pipe_name() {
                Ok(name) => std::sync::Arc::new(IpcMenu(name)),
                Err(e) => {
                    log.log(&format!("context menu: off (cannot name the pipe: {e})"));
                    return false;
                }
            },
        };
        let hook_log: crate::hooks::guard::LogFn =
            std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
        // Each entry's own icon (issue #497), where this build's records were decoded with the
        // size the hook uses.
        let icons = structural()
            .map(|s| &s.targets.layouts)
            .filter(|l| l.menu_item_size.as_ref().ok() == Some(&item_size))
            .map(|l| l.menu_icon.clone());
        let icons = match icons {
            Some(Ok(icon)) => {
                log.log(&format!(
                    "context menu: entry icons on ({} client icons)",
                    icon.names.len()
                ));
                Some(context_menu::MenuIcons {
                    field: icon.field,
                    none: icon.none,
                    id: Box::new(move |name| icon.id(name)),
                })
            }
            Some(Err(e)) => {
                log.log(&format!(
                    "context menu: entry icons off, PhoeCord's entries keep the copied entry's ({e})"
                ));
                None
            }
            None => None,
        };
        let installed = match crate::hook::global().lock() {
            // SAFETY: every target is the unique match of its locator inside this image.
            Ok(mut set) => unsafe {
                context_menu::prepare(&mut set, targets, item_size, icons, sink, hook_log)
            }
            .and_then(|()| set.install_all()),
            Err(_) => {
                log.log("context menu: off (hook set poisoned)");
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!(
                    "context menu: hooked ({names}); plugin entries show there"
                ));
                true
            }
            Err(e) => {
                log.log(&format!("context menu: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (sigs, text, v);
        log.log("context menu: not on this architecture");
        false
    }
}

/// The 2.0.x server menu's record-to-item pass and the client's allocator, for a build whose server
/// builder has no push helper (`hooks::context_menu::Records`); `found` reads a structural name
/// as an absolute address.
#[cfg(target_arch = "x86_64")]
fn server_records(
    scan: &crate::hooks::found::Scan<'_>,
    found: &dyn Fn(&str) -> Option<Result<usize, String>>,
) -> Result<crate::hooks::context_menu::Records, String> {
    use crate::hooks::context_menu::{Records, record_pass_size};
    // SAFETY: a null module name returns the host exe's base, mapped for the life of the process.
    let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
    let entry = match found("server_menu_records") {
        Some(Ok(entry)) => entry,
        Some(Err(e)) => return Err(format!("no record pass: {e}")),
        None => return Err("no record pass: not located".into()),
    };
    let size = record_pass_size(&crate::hooks::detour::ProcessMemory, entry)
        .ok_or("the record pass multiplies by no record size")?;
    if crate::ui::context_menu::RecordShape::server(size).is_none() {
        return Err(format!(
            "its records are {size:#x} bytes, a size no build was read with"
        ));
    }
    let allocator = scan.allocator().map_err(|e| format!("no allocator: {e}"))?;
    Ok(Records {
        entry,
        size,
        alloc: base + allocator.rva as usize,
        dealloc: base + allocator.target.dealloc_rva as usize,
    })
}

/// Builds whose remaining struct layouts the hooks were written against. 0.1.0.2498 moved the
/// menu record, the switch row, the sidebar context, the settings page byte and the `+:emoji:`
/// future; those are adapted per build (`ui::context_menu::for_build`, `switch::layout_for_build`,
/// `settings_sidebar::captures_for_build`, `settings_page::page_byte_for_build`, the emoji twin).
const ADAPTED_LAYOUTS: &[&str] = &["0.1.0.2208"];

/// The gate of the hooks whose functions read other moved fields (`phoecord-recon/tools/dispdiff.py`
/// compares the displacement operands of the two builds, here with `jmp` thunks followed to the
/// function). Of the element builders the settings surfaces use, none moved on 2498: `div`, `push_child`,
/// `into_any_element`, `text`, the style and group functions, the style layout, the click listener
/// list (`+0x2e8`, group `+0x3d0`) and the element id (`+0x390`) read the same displacements on
/// both builds. What moved is the text field (`element_input_new` `+0x5d8` to `+0x5e8`,
/// `_value` `+0x78` to `+0x98`, `_bar` several), so the settings page's text fields are on only
/// where this gate holds, as is the avatar (its size byte moved and was not read live). The
/// view wraps that read a view's struct have their own per-build layouts
/// ([`crate::hooks::view_layout`], read live on both builds).
/// The attachment size, the volume booster, the show-all-buttons patch and CallTimer read no
/// view's struct: they have their own, per-build checks ([`build_checked`],
/// `behaviour::shift_offset_for_build`, `VolumeSite::offset`) and are on for 0.1.0.2498.
/// `Err(why)` when `v`'s struct layouts are not the ones the hooks read.
fn layouts_adapted(v: &version::ClientVersion) -> Result<(), String> {
    match v.file_version.as_deref() {
        Some(f) if ADAPTED_LAYOUTS.contains(&f) => Ok(()),
        other => Err(format!(
            "layouts of build {} not adapted yet (2.5.1)",
            other.unwrap_or("unknown")
        )),
    }
}

/// Builds whose functions the patches that read no view's struct (the attachment size's
/// arguments, the volume ceiling's instructions) were checked on: both read as the same code
/// (`phoecord-recon/tools/dispdiff.py`, 2.4.21) and the volume patch also checks each
/// instruction and the `200.0` it loads before it writes anything.
const CHECKED_BUILDS: &[&str] = &["0.1.0.2208", "0.1.0.2498"];

/// [`build_checked`] for a build with a signature table (`sigs` not empty). A build without one
/// (2.0.x) passes when the structural locators ran and found every one of `names`: the hooks this
/// gates find their places by code shape (`phoecord_sigs::table`) and check each instruction and
/// the constant it loads before they write anything, so they need no list of checked builds.
fn checked_or_structural(
    v: &version::ClientVersion,
    sigs: &[signatures::Signature],
    names: &[&str],
) -> Result<(), String> {
    if !sigs.is_empty() || build_checked(v).is_ok() {
        return build_checked(v);
    }
    let found = structural().ok_or("no signature table and no structural result for this build")?;
    for name in names {
        match found.rva(name) {
            Some(Ok(_)) => {}
            Some(Err(why)) => return Err(format!("{name}: {why}")),
            None => return Err(format!("{name}: no structural locator")),
        }
    }
    Ok(())
}

/// `Err(why)` when `v`'s build is not one of [`CHECKED_BUILDS`].
fn build_checked(v: &version::ClientVersion) -> Result<(), String> {
    match v.file_version.as_deref() {
        Some(f) if CHECKED_BUILDS.contains(&f) => Ok(()),
        other => Err(format!(
            "build {} not checked yet (2.5.1)",
            other.unwrap_or("unknown")
        )),
    }
}

/// The settings surface (page, sidebar, title, switch rows, account and toolbox entries): it
/// reads three layouts, each known per build.
/// `Err(why)` when `v`'s build lacks one of them.
fn settings_adapted(v: &version::ClientVersion) -> Result<(), String> {
    let build = v.file_version.as_deref();
    if crate::hooks::switch::layout_for_build(build).is_some()
        && crate::hooks::settings_page::page_byte_for_build(build).is_some()
        && crate::hooks::settings_sidebar::captures_for_build(build).is_some()
    {
        Ok(())
    } else {
        Err(format!(
            "settings layouts of build {} not known (2.5.1)",
            build.unwrap_or("unknown")
        ))
    }
}

/// The settings render and the switch row functions (2.3.3).
#[cfg(target_arch = "x86_64")]
fn find_settings_page(
    text: &[u8],
    v: &version::ClientVersion,
) -> Result<crate::locators::settings_page::SettingsPage, String> {
    settings_adapted(v)?;
    use crate::locators::{Image, Region};
    let image = Image {
        text: Region {
            rva: v.text_rva,
            bytes: text,
        },
        rdata: Region { rva: 0, bytes: &[] },
        functions: Vec::new(),
        image_base: 0,
    };
    crate::locators::settings_page::find(&image)
        .map(|f| f.value)
        .or_else(|aob| {
            // Discord 2.0.x: the masked AOBs miss; the structural locator finds the same functions
            // (equal to them on 0.1.0.2498).
            let fns = structural()
                .ok_or_else(|| aob.to_string())?
                .targets
                .settings_page
                .clone()
                .map_err(|why| format!("{aob}; structurally: {why}"))?;
            crate::locators::settings_page::SettingsPage::from_rvas(fns)
                .ok_or_else(|| format!("{aob}; structurally: an rva does not fit"))
        })
}

/// What stands behind PhoeCord's switches: one for the process, shared by the settings page and
/// the account panel, because there is one click handler. The first call sets it.
#[cfg(target_arch = "x86_64")]
fn settings_host_of_process() -> Result<std::sync::Arc<crate::hooks::settings_host::Host>, String> {
    use crate::hooks::settings_host::{Host, Plugins};
    use phoecord_transport::config::Paths;
    static HOST: std::sync::OnceLock<std::sync::Arc<Host>> = std::sync::OnceLock::new();
    if let Some(host) = HOST.get() {
        return Ok(host.clone());
    }
    let plugins = match crate::start::running() {
        Some(t) => Plugins::Engine(t.engine().clone()),
        None => Plugins::Proxy(
            pipe::current_pipe_name().map_err(|e| format!("cannot name the pipe: {e}"))?,
        ),
    };
    let log: crate::hooks::guard::LogFn = std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
    let host = HOST.get_or_init(|| Host::new(plugins, Paths::resolve(), log));
    let clicks = host.clone();
    crate::hooks::switch::set_handler(move |key, on, app| {
        clicks.click(key, on);
        // The title bar and the account panel are not drawn again by themselves: the toolbox
        // (2.3.23) and the quick toggles (2.3.17) show a flip, made there or anywhere else, only
        // once asked. Nothing happens for a surface that is not drawn.
        crate::hooks::toolbox::redraw(app);
        crate::hooks::account::redraw(app);
        crate::hooks::settings_page::redraw(app);
        // "Manage plugin UI elements" is a window of switch rows, and the composer is kept as
        // drawn until something in it changes.
        // SAFETY: a switch's click runs on the UI thread with the client's own app, outside a
        // draw.
        unsafe { crate::hooks::chat_bar::redraw(app) };
    });
    // The buttons of PhoeCord's pages (2.3.24): a click on a block says only its key. The
    // settings view is not rendered again by itself (0.9.3, the every-other-click report): the
    // click marks it dirty.
    let buttons = host.clone();
    crate::hooks::click::set_handler(move |key| {
        // Which click arrived, for the live checks (names of buttons and plugins, no values).
        if let Some(press) = buttons.presses().get(key) {
            Logger::from_env().log(&format!("settings page: click {press:?}"));
        }
        buttons.section_press(key, true);
        if let Some((_, app)) = crate::hooks::click::last_context() {
            crate::hooks::settings_page::redraw(app);
        }
    });
    Ok(host.clone())
}

/// Whether the function at `address` (`rva` in the image) can be hooked: its entry in the running
/// process is what `text` has there, or a plain jump another DLL put there
/// ([`crate::hooks::patched_entry`]).
#[cfg(target_arch = "x86_64")]
fn check_entry(
    text: &[u8],
    text_rva: u32,
    address: usize,
    rva: u32,
    what: &str,
) -> Result<(), String> {
    use crate::hooks::abi::Memory;
    use crate::hooks::patched_entry::{ENTRY_LEN, Entry, classify, hex};
    let at = (rva - text_rva) as usize;
    let file = text
        .get(at..)
        .map_or(&[][..], |t| &t[..t.len().min(ENTRY_LEN)]);
    let mut memory = [0u8; ENTRY_LEN];
    if !crate::hooks::detour::ProcessMemory.read(address, &mut memory) {
        return Err(format!("{what}: its entry is not readable"));
    }
    match classify(&memory, file) {
        Entry::Intact => Ok(()),
        Entry::Jump => {
            Logger::from_env().log(&format!(
                "{what}: another DLL jumps out of its entry ({}); hooked on top of it",
                hex(&memory)
            ));
            Ok(())
        }
        Entry::Unknown => Err(format!(
            "{what}: its entry was changed by another DLL ({}, the file has {})",
            hex(&memory),
            hex(file)
        )),
    }
}

/// PhoeCord's section in the native settings (2.3.3, 2.3.24): the entries in the sidebar
/// (`crate::hooks::settings_sidebar`) and the pages they open (`crate::hooks::settings_page`),
/// both or neither. Not yet run on Phoenix (2.5.1).
fn install_settings_page(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        use crate::hooks::{element, settings_page, settings_sidebar, settings_title, switch};
        let found = match find_settings_page(text, v) {
            Ok(f) => f,
            Err(e) => {
                log.log(&format!("settings page: off ({e})"));
                return false;
            }
        };
        let scan = crate::hooks::found::Scan {
            sigs,
            text,
            text_rva: v.text_rva,
            image_len: image_len(),
            structural: structural(),
            build: v.file_version.as_deref().unwrap_or(""),
        };
        // The page is text and switches: without the text element there is nothing to draw.
        // Without the sidebar's functions no page of PhoeCord's can be opened, and without the
        // click its buttons would do nothing: any of them missing turns the section off.
        let (builders, string, sidebar, clicks) = match scan.element_builders().and_then(|b| {
            Ok((
                b,
                scan.element_text()?,
                scan.settings_sidebar()?,
                scan.element_clicks()?,
            ))
        }) {
            Ok(all) => all,
            Err(e) => {
                log.log(&format!("settings page: off ({e})"));
                return false;
            }
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let abs = |rva: u32| base + rva as usize;
        // Both hooks go on the running code; another DLL's patch at their entry is chained onto
        // when it is a plain jump, and anything else leaves the section off.
        // A list call (2.0.x) is checked as a `call [rip + slot]` by the scan and redirected,
        // not hooked at an entry.
        let list_call = sidebar.target.list == crate::hooks::found::SidebarList::Call;
        let entries = [
            Some(("user settings section render", found.render_rva)),
            (!list_call).then_some(("settings sidebar list", sidebar.rva)),
        ];
        for (what, rva) in entries.into_iter().flatten() {
            if let Err(e) = check_entry(text, v.text_rva, abs(rva), rva, what) {
                log.log(&format!("settings page: off ({e})"));
                return false;
            }
        }
        let build = v.file_version.as_deref();
        let (Some(switch_layout), Some(page_byte), Some(captures)) = (
            switch::layout_for_build(build),
            settings_page::page_byte_for_build(build),
            settings_sidebar::captures_for_build(build),
        ) else {
            log.log("settings page: off (no layouts for this build)");
            return false;
        };
        // SAFETY: each address is the unique match of that function's locator in this image.
        let (builders, switches) = unsafe {
            (
                element::Builders::at(
                    abs(builders.rva),
                    abs(builders.target.push_child_rva),
                    abs(builders.target.into_any_rva),
                )
                .with_text(abs(string.rva))
                .with_clicks(crate::hooks::click::Clicks::at(
                    abs(clicks.target.interactivity_rva),
                    abs(clicks.target.alloc_rva),
                )),
                switch::Switches::at(
                    abs(found.switch_row_rva),
                    abs(found.switch_label_rva),
                    abs(found.switch_into_any_rva),
                    switch_layout,
                ),
            )
        };
        // Layout and colours, apart: without them the page is a plain column that still works.
        let builders = match scan
            .element_styling()
            .and_then(|styling| Ok((styling, scan.element_layout()?)))
        {
            Ok((styling, _)) => {
                // SAFETY: each address is the unique match of that function's locator in this
                // image, and the style's layout was located in it.
                unsafe {
                    builders
                        .with_styling(element::Styling::at(
                            abs(styling.rva),
                            abs(styling.target.interactivity_rva),
                            abs(styling.target.default_style_rva),
                            abs(styling.target.alloc_rva),
                        ))
                        .with_layout()
                }
            }
            Err(e) => {
                log.log(&format!("settings page: unstyled ({e})"));
                builders
            }
        };
        let hook_log: crate::hooks::guard::LogFn =
            std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
        let host = match settings_host_of_process() {
            Ok(host) => host,
            Err(e) => {
                log.log(&format!("settings page: off ({e})"));
                return false;
            }
        };
        // The client's text field, for the search and the text settings; without it they are
        // shown as text and the pages say they are read-only.
        // The text field's functions are the same on both checked builds apart from the size of the
        // search bar they build (`input::bar_len_for_build`); any other build stays read-only.
        let inputs = crate::hooks::input::bar_len_for_build(v.file_version.as_deref())
            .ok_or_else(|| "the search bar's size is not known on this build".to_owned())
            .and_then(|len| {
                scan.element_input()
                    .map(|input| (input, len))
                    .map_err(|e| e.to_string())
            });
        let builders = match inputs {
            // SAFETY: each address is the unique match of that function's locator in this image.
            Ok((input, bar_len)) => builders.with_inputs(unsafe {
                crate::hooks::input::Inputs::at(
                    abs(input.rva),
                    abs(input.target.bar_rva),
                    abs(input.target.into_any_rva),
                    abs(input.target.read_rva),
                    abs(input.target.value_rva),
                    abs(input.target.dealloc_rva),
                    bar_len,
                )
            }),
            Err(e) => {
                log.log(&format!("settings page: no text fields ({e})"));
                builders
            }
        };
        // Asking for frames lets a page's modal see Escape and notice the settings closed; the
        // notify function it sets up redraws the page after a click (0.9.3).
        let frames = match scan.frame_requests() {
            // SAFETY: each address is the unique match of that function's locator in this image.
            Ok(found) => Some(unsafe {
                crate::hooks::frames::Frames::at(
                    abs(found.rva),
                    abs(found.target.notify_rva),
                    found.target.callbacks,
                )
            }),
            Err(e) => {
                log.log(&format!(
                    "settings page: no frame requests ({e}): a click redraws only through the client"
                ));
                None
            }
        };
        let transitions =
            std::sync::Mutex::new(crate::ui::transitions::Transitions::new(frames.is_some()));
        // The modal joins the client's dismiss stack, so Escape closes it alone.
        let dismiss = match scan.dismiss_stack() {
            // SAFETY: each address is the unique match of its signature in this image.
            Ok((build, register)) => unsafe {
                crate::hooks::dismiss::Dismiss::at(
                    &crate::hooks::detour::ProcessMemory,
                    abs(build),
                    abs(register),
                    settings_page::on_dismiss,
                )
            },
            Err(e) => {
                log.log(&format!("settings page: no dismiss stack ({e})"));
                None
            }
        };
        log.log(&format!(
            "settings page: dismiss stack {}",
            if dismiss.is_some() { "on" } else { "off" }
        ));
        let page = settings_page::Page {
            fields: std::sync::Mutex::default(),
            builders,
            switches,
            host: host.clone(),
            frames,
            escape: crate::hooks::modal::escape_down,
            dismiss,
            viewport: crate::hooks::modal::client_height,
            transitions,
        };
        // SAFETY: each address is the unique match of its signature in this image, and the
        // vtable is the one the row builder loads.
        let rows = unsafe {
            let function = |rva: u32| std::mem::transmute::<usize, element::Two>(abs(rva));
            settings_sidebar::Sidebar::new(
                &crate::hooks::detour::ProcessMemory,
                settings_sidebar::Functions {
                    row: std::mem::transmute::<usize, settings_sidebar::RowFn>(abs(sidebar
                        .target
                        .row_rva)),
                    push: function(sidebar.target.push_rva),
                    clone_context: function(sidebar.target.clone_context_rva),
                    clone_weak: function(sidebar.target.clone_weak_rva),
                },
                abs(sidebar.target.row_vtable_rva),
                captures,
            )
        };
        let rows = match rows {
            Ok(rows) => rows,
            Err(e) => {
                log.log(&format!("settings page: off (sidebar: {e:?})"));
                return false;
            }
        };
        // The pane's title is a nicety: without it the header says "Developer" and the section
        // still works, so a miss logs its own line and nothing else.
        let title = scan.settings_title();
        let installed = match crate::hook::global().lock() {
            // SAFETY: the render, the list's function and every other function are unique matches
            // of their locators in this image. The render goes into the set first: left there by
            // a failure of the second, it does nothing, as nothing can select a page.
            Ok(mut set) => unsafe {
                use crate::hooks::diag::{self, Mode};
                for (name, mode) in [("sidebar", diag::sidebar()), ("render", diag::render())] {
                    if mode != Mode::On {
                        log.log(&format!("settings page: diagnostic, {name} hook {mode:?}"));
                    }
                }
                let render = if diag::render() == Mode::Off {
                    Ok(())
                } else {
                    settings_page::prepare(
                        &mut set,
                        abs(found.render_rva),
                        page_byte,
                        page,
                        hook_log.clone(),
                    )
                };
                let titled = match title {
                    Ok(t)
                        if check_entry(text, v.text_rva, abs(t.rva), t.rva, "settings header")
                            .and(check_entry(
                                text,
                                v.text_rva,
                                abs(t.target.title_rva),
                                t.target.title_rva,
                                "page title",
                            ))
                            .map_err(|e| log.log(&format!("settings title: off ({e})")))
                            .is_ok() =>
                    {
                        settings_title::prepare(
                            &mut set,
                            abs(t.rva),
                            abs(t.target.title_rva),
                            host.clone(),
                            hook_log.clone(),
                        )
                    }
                    Ok(_) => Ok(()),
                    Err(e) => {
                        log.log(&format!("settings title: off ({e})"));
                        Ok(())
                    }
                };
                render
                    .and(titled)
                    .and_then(|()| {
                        if diag::sidebar() == Mode::Off {
                            return Ok(());
                        }
                        if list_call {
                            settings_sidebar::prepare_list_call(rows, host, hook_log)
                        } else {
                            settings_sidebar::prepare(
                                &mut set,
                                abs(sidebar.rva),
                                rows,
                                host,
                                hook_log,
                            )
                        }
                    })
                    .and_then(|()| set.install_all())
                    // The list call is patched last, once the page it opens is hooked.
                    .and_then(|()| {
                        if list_call && diag::sidebar() != Mode::Off {
                            log.log(&format!(
                                "settings sidebar: list caught at the render's call (rva {:#x}), \
                                 the build inlines the list's function",
                                sidebar.rva
                            ));
                            settings_sidebar::redirect_list_call(abs(sidebar.rva))
                        } else {
                            Ok(())
                        }
                    })
            },
            Err(_) => {
                log.log("settings page: off (hook set poisoned)");
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log("settings page: hooked (sidebar section, not yet live-tested)");
                true
            }
            Err(e) => {
                log.log(&format!("settings page: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (log, sigs, text, v);
        false
    }
}

/// The client behaviour patches the user switched on (2.3.20, AlwaysTrust). Each is located and
/// hooked on its own. Returns whether at least one is on.
fn install_behaviour_patches(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        use crate::hooks::behaviour;
        use phoecord_transport::config::{Config, Paths};
        let paths = Paths::resolve();
        if !paths.config.is_file() {
            return false;
        }
        let wanted = match Config::load(&paths.config) {
            Ok(cfg) => behaviour::wanted(&cfg),
            Err(e) => {
                log.log(&format!(
                    "{}: off ({} not readable: {e:#})",
                    behaviour::ID,
                    paths.config.display()
                ));
                return false;
            }
        };
        if wanted.is_empty() {
            return false;
        }
        let scan = crate::hooks::found::Scan {
            sigs,
            text,
            text_rva: v.text_rva,
            image_len: image_len(),
            structural: structural(),
            build: v.file_version.as_deref().unwrap_or(""),
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let Ok(mut set) = crate::hook::global().lock() else {
            log.log(&format!("{}: off (hook set poisoned)", behaviour::ID));
            return false;
        };
        let mut on = Vec::new();
        for patch in wanted {
            let name = patch.setting();
            let prepared = match patch.locate(&scan) {
                // SAFETY: the target is the unique match of this patch's locator in this image.
                Ok(rva) => unsafe { behaviour::prepare(&mut set, patch, base + rva as usize) }
                    .map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            };
            match prepared {
                Ok(()) => on.push(name),
                Err(e) => log.log(&format!("{}: {name} off ({e})", behaviour::ID)),
            }
        }
        if on.is_empty() {
            return false;
        }
        match set.install_all() {
            Ok(()) => {
                log.log(&format!("{}: patched ({})", behaviour::ID, on.join(", ")));
                true
            }
            Err(e) => {
                log.log(&format!("{}: not installed ({e})", behaviour::ID));
                false
            }
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (log, sigs, text, v);
        false
    }
}

/// The 2.4.23 plugins' client patches ([`crate::hooks::tweaks`]) the user switched on, each from
/// the structural locators and each on its own. Returns whether at least one is in place.
fn install_tweaks(log: &Logger) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        use crate::hooks::tweaks;
        use phoecord_transport::config::{Config, Paths};
        let paths = Paths::resolve();
        if !paths.config.is_file() {
            return false;
        }
        let wanted = match Config::load(&paths.config) {
            Ok(cfg) => tweaks::wanted(&cfg),
            Err(e) => {
                log.log(&format!(
                    "tweaks: off ({} not readable: {e:#})",
                    paths.config.display()
                ));
                return false;
            }
        };
        if wanted.is_empty() {
            return false;
        }
        let Some(found) = structural().map(|s| &s.targets.tweaks) else {
            for s in wanted {
                log.log(&format!(
                    "{}: {} off (no structural locators on this build)",
                    s.plugin(),
                    s.setting()
                ));
            }
            return false;
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let image = base..base + image_len() as usize;
        let mut on = false;
        for s in wanted {
            let applied = s.patches(found).and_then(|patches| {
                // SAFETY: as below, `patches` are what the locators found on this build.
                if unsafe { tweaks::trace(s, image.clone(), base, &patches) } {
                    return Ok(patches);
                }
                // SAFETY: as below; nothing is written, only read.
                unsafe { tweaks::verify(image.clone(), base, &patches) }
                    .map_err(|e| e.to_string())?;
                for patch in &patches {
                    // SAFETY: `image` is the host exe's mapped range from `base`, and `patch` is
                    // what the structural locators found on this build; `apply` checks the
                    // bytes first.
                    unsafe { tweaks::apply(image.clone(), base, patch) }
                        .map_err(|e| e.to_string())?;
                }
                Ok(patches)
            });
            match applied {
                Ok(patches) => {
                    on = true;
                    if s == tweaks::Switch::ComposerGift {
                        crate::hooks::chat_bar::GIFT_HIDDEN
                            .store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                    let sites: Vec<String> =
                        patches.iter().map(|p| format!("{:#x}", p.site)).collect();
                    log.log(&format!(
                        "{}: {} on (rva {})",
                        s.plugin(),
                        s.setting(),
                        sites.join(", ")
                    ));
                }
                Err(e) => log.log(&format!("{}: {} off ({e})", s.plugin(), s.setting())),
            }
        }
        on
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = log;
        false
    }
}

/// NoAccidentalCalls (2.4.23), if the user switched it on, from the structural `call_buttons`
/// target. Returns whether it is in place.
fn install_no_accidental_calls(log: &Logger) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        use crate::hooks::calls;
        use phoecord_transport::config::{Config, Paths};
        let id = calls::ID;
        let paths = Paths::resolve();
        if !paths.config.is_file() {
            return false;
        }
        if !Config::load(&paths.config).is_ok_and(|cfg| calls::wanted(&cfg)) {
            return false;
        }
        let Some(found) = structural().map(|s| &s.targets.calls) else {
            log.log(&format!("{id}: off (no structural locators on this build)"));
            return false;
        };
        let target = match found {
            Ok(c) => c,
            Err(e) => {
                log.log(&format!("{id}: off ({e})"));
                return false;
            }
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let installed = match crate::hook::global().lock() {
            // SAFETY: the target is the unique match of its locator in this image.
            Ok(mut set) => unsafe { calls::prepare(&mut set, base + target.func, target.video) }
                .and_then(|()| set.install_all()),
            Err(_) => {
                log.log(&format!("{id}: off (hook set poisoned)"));
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!("{id}: patched"));
                true
            }
            Err(e) => {
                log.log(&format!("{id}: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = log;
        false
    }
}

/// FontChanger (2.4.27), if the user switched it on, from the structural `resolve_font` target.
/// Returns whether it is in place.
fn install_font_changer(log: &Logger) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::font;
        use phoecord_transport::config::{Config, Paths};
        let id = font::ID;
        let paths = Paths::resolve();
        let Ok(cfg) = Config::load(&paths.config) else {
            return false;
        };
        if !font::wanted(&cfg) {
            return false;
        }
        let (main, mono) = font::families(&cfg);
        if main.is_empty() && mono.is_empty() {
            return false;
        }
        let Some(found) = structural().map(|s| &s.targets.resolve_font) else {
            log.log(&format!("{id}: off (no structural locators on this build)"));
            return false;
        };
        let &resolve = match found {
            Ok(v) => v,
            Err(e) => {
                log.log(&format!("{id}: off ({e})"));
                return false;
            }
        };
        font::set(&main, &mono);
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let installed = match crate::hook::global().lock() {
            // SAFETY: the target is the unique match of its locator in this image.
            Ok(mut set) => {
                unsafe { font::prepare(&mut set, base + resolve) }.and_then(|()| set.install_all())
            }
            Err(_) => {
                log.log(&format!("{id}: off (hook set poisoned)"));
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!("{id}: main {main:?}, code {mono:?}"));
                true
            }
            Err(e) => {
                log.log(&format!("{id}: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        false
    }
}

/// The frame scripts of the built-in plugins that are on: added to every web view the client
/// creates. Returns whether the hook is in place or waits for the WebView2 runtime to load.
fn install_frame_scripts(log: &Logger) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::frame_scripts;
        use phoecord_transport::config::{Config, Paths};
        let paths = Paths::resolve();
        let Ok(cfg) = Config::load(&paths.config) else {
            return false;
        };
        let manifests: Vec<phoecord_core::Manifest> = phoecord_plugins::builtin()
            .iter()
            .filter(|p| !p.manifest().frames.is_empty())
            .map(|p| p.manifest().clone())
            .collect();
        let (ready, refused) = frame_scripts::wanted(&cfg, &manifests);
        for why in refused {
            log.log(&format!("frame_scripts: refused ({why})"));
        }
        frame_scripts::install(&ready, &|line| log.log(line))
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        false
    }
}

/// GifPaste, if the user switched it on, from the structural `gif_send` target. Returns whether it
/// is in place.
fn install_gif_paste(log: &Logger) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::gif_paste;
        use phoecord_transport::config::{Config, Paths};
        let id = gif_paste::ID;
        let Ok(cfg) = Config::load(&Paths::resolve().config) else {
            return false;
        };
        if !cfg.is_enabled(id) {
            return false;
        }
        let send = match structural().map(|s| &s.targets.gif_send) {
            Some(Ok(v)) => *v,
            Some(Err(e)) => {
                log.log(&format!("{id}: off ({e})"));
                return false;
            }
            None => {
                log.log(&format!("{id}: off (no structural locators on this build)"));
                return false;
            }
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let installed = match crate::hook::global().lock() {
            // SAFETY: the target is the unique match of its locator in this image.
            Ok(mut set) => unsafe { gif_paste::prepare(&mut set, base + send) }
                .and_then(|()| set.install_all()),
            Err(_) => {
                log.log(&format!("{id}: off (hook set poisoned)"));
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!("{id}: the picker's GIFs go to the message box"));
                true
            }
            Err(e) => {
                log.log(&format!("{id}: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        false
    }
}

/// NotificationVolume (2.4.27), if the user switched it on, from the structural `sounds::play`
/// target. Returns whether it is in place.
fn install_sound_volume(log: &Logger) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::sound_volume;
        use phoecord_transport::config::{Config, Paths};
        let id = sound_volume::ID;
        let paths = Paths::resolve();
        let Ok(cfg) = Config::load(&paths.config) else {
            return false;
        };
        if !sound_volume::wanted(&cfg) {
            return false;
        }
        let Some(found) = structural().map(|s| &s.targets.sound_play) else {
            log.log(&format!("{id}: off (no structural locators on this build)"));
            return false;
        };
        let &play = match found {
            Ok(v) => v,
            Err(e) => {
                log.log(&format!("{id}: off ({e})"));
                return false;
            }
        };
        let percent = sound_volume::percent(&cfg);
        sound_volume::set(percent);
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let installed = match crate::hook::global().lock() {
            // SAFETY: the target is the unique match of its locator in this image.
            Ok(mut set) => unsafe { sound_volume::prepare(&mut set, base + play) }
                .and_then(|()| set.install_all()),
            Err(_) => {
                log.log(&format!("{id}: off (hook set poisoned)"));
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!("{id}: sounds at {percent}%"));
                true
            }
            Err(e) => {
                log.log(&format!("{id}: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        false
    }
}

/// CollapseChannels (2.4.23), if the user switched it on, from the structural
/// `channel_sidebar`'s column target. Returns whether it is in place.
fn install_collapse_channels(log: &Logger) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        use crate::hooks::collapse_channels;
        use phoecord_transport::config::{Config, Paths};
        let id = collapse_channels::ID;
        let paths = Paths::resolve();
        if !paths.config.is_file() {
            return false;
        }
        if !Config::load(&paths.config).is_ok_and(|cfg| collapse_channels::wanted(&cfg)) {
            return false;
        }
        let Some(found) = structural().map(|s| &s.targets.collapse_channels) else {
            log.log(&format!("{id}: off (no structural locators on this build)"));
            return false;
        };
        let &column = match found {
            Ok(v) => v,
            Err(e) => {
                log.log(&format!("{id}: off ({e})"));
                return false;
            }
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let installed = match crate::hook::global().lock() {
            // SAFETY: the target is the unique match of its locator in this image.
            Ok(mut set) => unsafe { collapse_channels::prepare(&mut set, base + column) }
                .and_then(|()| set.install_all()),
            Err(_) => {
                log.log(&format!("{id}: off (hook set poisoned)"));
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!("{id}: patched"));
                true
            }
            Err(e) => {
                log.log(&format!("{id}: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = log;
        false
    }
}

/// NoMosaic (2.4.15), if the user switched it on, from the structural `mosaic` target. Returns
/// whether it is in place.
fn install_no_mosaic(log: &Logger) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::no_mosaic;
        use phoecord_transport::config::{Config, Paths};
        let id = no_mosaic::ID;
        let paths = Paths::resolve();
        if !paths.config.is_file() {
            return false;
        }
        if !Config::load(&paths.config).is_ok_and(|cfg| no_mosaic::wanted(&cfg)) {
            return false;
        }
        let Some(found) = structural().map(|s| &s.targets.mosaic) else {
            log.log(&format!("{id}: off (no structural locators on this build)"));
            return false;
        };
        let m = match found {
            Ok(v) => *v,
            Err(e) => {
                log.log(&format!("{id}: off ({e})"));
                return false;
            }
        };
        let layout = no_mosaic::Layout {
            items_ptr: m.items_ptr,
            items_len: m.items_len,
            stride: m.stride,
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let installed = match crate::hook::global().lock() {
            // SAFETY: the mosaic function and its child function are the unique matches of the
            // structural locator in this image, and the layout is what it read for them.
            Ok(mut set) => {
                unsafe { no_mosaic::prepare(&mut set, base + m.func, base + m.child, layout) }
                    .and_then(|()| set.install_all())
            }
            Err(_) => {
                log.log(&format!("{id}: off (hook set poisoned)"));
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!(
                    "{id}: patched (items +{:#x}/+{:#x}, stride {:#x})",
                    m.items_ptr, m.items_len, m.stride
                ));
                true
            }
            Err(e) => {
                log.log(&format!("{id}: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        false
    }
}

/// NoUnblockToJump (2.3.20), if the user switched it on. Returns whether it is.
fn install_no_unblock_to_jump(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        use crate::hooks::behaviour;
        use phoecord_transport::config::{Config, Paths};
        let id = behaviour::NO_UNBLOCK_ID;
        let paths = Paths::resolve();
        if !paths.config.is_file() {
            return false;
        }
        // An unreadable config is already reported by the patches before this one.
        if !Config::load(&paths.config).is_ok_and(|cfg| behaviour::jump_wanted(&cfg)) {
            return false;
        }
        let scan = crate::hooks::found::Scan {
            sigs,
            text,
            text_rva: v.text_rva,
            image_len: image_len(),
            structural: structural(),
            build: v.file_version.as_deref().unwrap_or(""),
        };
        let rva = match scan.jump_rejection() {
            Ok(found) => found.rva,
            Err(e) => {
                log.log(&format!("{id}: off ({e})"));
                return false;
            }
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let installed = match crate::hook::global().lock() {
            // SAFETY: the target is the unique match of its locator in this image.
            Ok(mut set) => unsafe { behaviour::prepare_jump(&mut set, base + rva as usize) }
                .and_then(|()| set.install_all()),
            Err(_) => {
                log.log(&format!("{id}: off (hook set poisoned)"));
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!("{id}: patched"));
                true
            }
            Err(e) => {
                log.log(&format!("{id}: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (log, sigs, text, v);
        false
    }
}

/// MessageLogger's edit-last patch (2.4.11), if MessageLogger is on: the Up arrow skips the
/// messages it keeps after their deletion. Returns whether it is installed.
fn install_edit_last_patch(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        use crate::hooks::deleted_messages;
        use phoecord_transport::config::{Config, Paths};
        let id = "message_logger";
        let paths = Paths::resolve();
        if !paths.config.is_file() {
            return false;
        }
        // An unreadable config is already reported by the patches before this one.
        if !Config::load(&paths.config).is_ok_and(|cfg| cfg.is_enabled(id)) {
            return false;
        }
        let scan = crate::hooks::found::Scan {
            sigs,
            text,
            text_rva: v.text_rva,
            image_len: image_len(),
            structural: structural(),
            build: v.file_version.as_deref().unwrap_or(""),
        };
        let rva = match scan.last_editable_pick() {
            Ok(found) => found.rva,
            Err(e) => {
                log.log(&format!("{id}: edit-last patch off ({e})"));
                return false;
            }
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let installed = match crate::hook::global().lock() {
            // SAFETY: the target is the unique match of its locator in this image.
            Ok(mut set) => {
                unsafe { deleted_messages::prepare_edit_last(&mut set, base + rva as usize) }
                    .and_then(|()| set.install_all())
            }
            Err(_) => {
                log.log(&format!("{id}: edit-last patch off (hook set poisoned)"));
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!("{id}: edit-last patched"));
                true
            }
            Err(e) => {
                log.log(&format!("{id}: edit-last patch not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (log, sigs, text, v);
        false
    }
}

/// MessageLogger's `+:emoji:` patch (2.4.11), if MessageLogger is on: the command reacts to the
/// newest live message instead of one kept after its deletion. Returns whether it is installed.
fn install_emoji_command_patch(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        use crate::hooks::deleted_messages;
        use phoecord_transport::config::{Config, Paths};
        let id = "message_logger";
        let paths = Paths::resolve();
        if !paths.config.is_file() {
            return false;
        }
        if !Config::load(&paths.config).is_ok_and(|cfg| cfg.is_enabled(id)) {
            return false;
        }
        let scan = crate::hooks::found::Scan {
            sigs,
            text,
            text_rva: v.text_rva,
            image_len: image_len(),
            structural: structural(),
            build: v.file_version.as_deref().unwrap_or(""),
        };
        let found = match scan.emoji_command() {
            Ok(found) => found,
            Err(e) => {
                log.log(&format!("{id}: +:emoji: patch off ({e})"));
                return false;
            }
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let installed = match crate::hook::global().lock() {
            // SAFETY: both targets are the unique matches of their locators in this image.
            Ok(mut set) => unsafe {
                deleted_messages::prepare_emoji_command(
                    &mut set,
                    base + found.target.command_step_rva as usize,
                    found.target.twin_step_rva.map(|rva| base + rva as usize),
                    base + found.rva as usize,
                )
            }
            .and_then(|()| set.install_all()),
            Err(_) => {
                log.log(&format!("{id}: +:emoji: patch off (hook set poisoned)"));
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!("{id}: +:emoji: patched"));
                true
            }
            Err(e) => {
                log.log(&format!("{id}: +:emoji: patch not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (log, sigs, text, v);
        false
    }
}

/// ShowAllMessageButtons (2.3.20), if the user switched it on. Returns whether it is.
fn install_show_all_message_buttons(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        use crate::hooks::behaviour;
        let Some(shift_at) = behaviour::shift_offset_for_build(v.file_version.as_deref()) else {
            log.log(&format!(
                "show all message buttons: off (the Shift byte of build {} is not known, 2.5.1)",
                v.file_version.as_deref().unwrap_or("unknown")
            ));
            return false;
        };
        use phoecord_transport::config::{Config, Paths};
        let id = behaviour::SHOW_BUTTONS_ID;
        let paths = Paths::resolve();
        if !paths.config.is_file() {
            return false;
        }
        // An unreadable config is already reported by the patches before this one.
        if !Config::load(&paths.config).is_ok_and(|cfg| behaviour::show_buttons_wanted(&cfg)) {
            return false;
        }
        let scan = crate::hooks::found::Scan {
            sigs,
            text,
            text_rva: v.text_rva,
            image_len: image_len(),
            structural: structural(),
            build: v.file_version.as_deref().unwrap_or(""),
        };
        let rva = match scan.modifier_update() {
            Ok(found) => found.rva,
            Err(e) => {
                log.log(&format!("{id}: off ({e})"));
                return false;
            }
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let installed = match crate::hook::global().lock() {
            // SAFETY: the target is the unique match of its locator in this image.
            Ok(mut set) => {
                unsafe { behaviour::prepare_show_buttons(&mut set, base + rva as usize, shift_at) }
                    .and_then(|()| set.install_all())
            }
            Err(_) => {
                log.log(&format!("{id}: off (hook set poisoned)"));
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!("{id}: patched"));
                true
            }
            Err(e) => {
                log.log(&format!("{id}: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (log, sigs, text, v);
        false
    }
}

/// The picture URL hook (2.3.8), if `config.toml` switches it on and names pictures, or switches
/// on USRBG or Decor (3.2.7), which fill it later. Each
/// builder is located and hooked on its own. Returns whether at least one is on.
fn install_picture_hook(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        use crate::hooks::cdn;
        use phoecord_plugins::picture_overrides::shared_pictures;
        use phoecord_transport::config::{Config, Paths};
        let paths = Paths::resolve();
        if !paths.config.is_file() {
            return false;
        }
        // An unreadable config is already reported by the patches before this one.
        let Ok(cfg) = Config::load(&paths.config) else {
            return false;
        };
        if !cdn::wanted(&cfg) {
            return false;
        }
        let model = shared_pictures();
        // A switched-off `[plugins.picture_hook]` keeps its pictures out even when USRBG or
        // Decor installs the hook (`fill` checks it too).
        let filled = if cfg.is_enabled(cdn::ID) {
            cdn::fill(&cfg, &model)
        } else {
            cdn::Filled::default()
        };
        if filled.refused > 0 {
            log.log(&format!(
                "{}: {} entries refused (a banner needs a user id, every picture an https URL)",
                cdn::ID,
                filled.refused
            ));
        }
        // USRBG and Decor fill the model later, from their databases. AlwaysAnimate (P.46)
        // needs the hook without any picture to swap.
        let animate = cfg.is_enabled(cdn::ANIMATE_PLUGIN);
        let swap = !model.is_empty() || cdn::plugins_on(&cfg);
        if !swap && !animate {
            log.log(&format!("{}: off (no pictures to show)", cdn::ID));
            return false;
        }
        let scan = crate::hooks::found::Scan {
            sigs,
            text,
            text_rva: v.text_rva,
            image_len: image_len(),
            structural: structural(),
            build: v.file_version.as_deref().unwrap_or(""),
        };
        let allocator = match scan.allocator() {
            Ok(found) => found,
            Err(e) => {
                log.log(&format!("{}: off ({e})", cdn::ID));
                return false;
            }
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let shims = (
            base + allocator.rva as usize,
            base + allocator.target.dealloc_rva as usize,
        );
        let hook_log: crate::hooks::guard::LogFn =
            std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
        if !cdn::attach(shims, model.clone(), hook_log) {
            return false;
        }
        cdn::set_modes(animate, swap);
        let Ok(mut set) = crate::hook::global().lock() else {
            log.log(&format!("{}: off (hook set poisoned)", cdn::ID));
            return false;
        };
        let mut on = Vec::new();
        for builder in cdn::builders(swap, animate) {
            let name = builder.name();
            let prepared = match builder.locate(&scan) {
                // SAFETY: `attach` has the client's allocator; the target is the unique match
                // of this builder's locator in this image.
                Ok(rva) => unsafe { cdn::prepare(&mut set, builder, base + rva as usize) }
                    .map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            };
            match prepared {
                Ok(()) => on.push(builder),
                Err(e) => log.log(&format!("{}: {name} off ({e})", cdn::ID)),
            }
        }
        if on.is_empty() {
            return false;
        }
        match set.install_all() {
            Ok(()) => {
                let names: Vec<&str> = on.iter().map(|b| b.name()).collect();
                log.log(&format!("{}: hooked ({})", cdn::ID, names.join(", ")));
                // Each kind on its own: a plugin whose builder missed must not edit the client's
                // data for a picture nobody swaps.
                if swap {
                    cdn::mark_hooked(&model, &on);
                }
                true
            }
            Err(e) => {
                log.log(&format!("{}: not installed ({e})", cdn::ID));
                false
            }
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (log, sigs, text, v);
        false
    }
}

/// FixImagesQuality's default mode (2.3.9), if the plugin is on: the formatter of attachment
/// URLs is hooked. Returns whether it is.
fn install_attachment_size(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        // On 2.0.x the formatter is the one function loading its `width=`/`&height=` template,
        // and takes its arguments as on 0.1.0.2498 (`out`, the URL, the original size in `r9`).
        if let Err(e) = checked_or_structural(
            v,
            sigs,
            &[crate::hooks::found::PictureUrl::AttachmentUrl.signature()],
        ) {
            log.log(&format!("attachment size: off ({e})"));
            return false;
        }
        use crate::hooks::attachment_size;
        use crate::hooks::found::PictureUrl;
        use phoecord_transport::config::{Config, Paths};
        let id = attachment_size::ID;
        let paths = Paths::resolve();
        if !paths.config.is_file() {
            return false;
        }
        // An unreadable config is already reported by the patches before this one.
        if !Config::load(&paths.config).is_ok_and(|cfg| attachment_size::wanted(&cfg)) {
            return false;
        }
        let scan = crate::hooks::found::Scan {
            sigs,
            text,
            text_rva: v.text_rva,
            image_len: image_len(),
            structural: structural(),
            build: v.file_version.as_deref().unwrap_or(""),
        };
        let located = scan.allocator().and_then(|allocator| {
            let formatter = scan.picture_url(PictureUrl::AttachmentUrl)?;
            Ok((allocator, formatter))
        });
        let (allocator, formatter) = match located {
            Ok(found) => found,
            Err(e) => {
                log.log(&format!("{id}: off ({e})"));
                return false;
            }
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let shims = (
            base + allocator.rva as usize,
            base + allocator.target.dealloc_rva as usize,
        );
        let hook_log: crate::hooks::guard::LogFn =
            std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
        let installed = match crate::hook::global().lock() {
            // SAFETY: the allocator shims and the target are the unique matches of their
            // locators in this image.
            Ok(mut set) => unsafe {
                attachment_size::prepare(&mut set, base + formatter.rva as usize, shims, hook_log)
            }
            .and_then(|()| set.install_all()),
            Err(_) => {
                log.log(&format!("{id}: off (hook set poisoned)"));
                return false;
            }
        };
        match installed {
            Ok(()) => {
                log.log(&format!("{id}: chat images hooked"));
                true
            }
            Err(e) => {
                log.log(&format!("{id}: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (log, sigs, text, v);
        false
    }
}

/// VolumeBooster (2.3.16), if the user switched it on: the clamps and sliders get the higher
/// ceiling, each group on its own. Returns whether at least one did.
fn install_volume_booster(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        // Each group below misses on its own; one structural site is enough to go on.
        let any_site = crate::found::VolumeSite::ALL.map(|site| site.signature());
        let gate = checked_or_structural(v, sigs, &[]).and_then(|()| match structural() {
            Some(found) if sigs.is_empty() => any_site
                .iter()
                .any(|name| matches!(found.rva(name), Some(Ok(_))))
                .then_some(())
                .ok_or_else(|| "no volume site found structurally".to_owned()),
            _ => Ok(()),
        });
        if let Err(e) = gate {
            log.log(&format!("volume booster: off ({e})"));
            return false;
        }
        use crate::hooks::volume;
        use crate::ui::voice;
        use phoecord_transport::config::{Config, Paths};
        let paths = Paths::resolve();
        if !paths.config.is_file() {
            return false;
        }
        let ceiling = match Config::load(&paths.config) {
            Ok(cfg) => voice::ceiling(&cfg),
            Err(e) => {
                log.log(&format!(
                    "{}: off ({} not readable: {e:#})",
                    voice::ID,
                    paths.config.display()
                ));
                return false;
            }
        };
        let Some(ceiling) = ceiling else {
            return false;
        };
        let image_len = image_len();
        let scan = crate::hooks::found::Scan {
            sigs,
            text,
            text_rva: v.text_rva,
            image_len,
            structural: structural(),
            build: v.file_version.as_deref().unwrap_or(""),
        };
        use crate::found::VolumeSite as Site;
        // The stream slider's three places only make sense together.
        let groups: [(&str, &[Site]); 5] = [
            ("user", &[Site::UserClamp]),
            ("stream", &[Site::StreamClamp]),
            ("engine", &[Site::EngineClamp]),
            ("menu slider", &[Site::MenuSliderMax]),
            (
                "stream slider",
                &[Site::StreamDrag, Site::StreamFill, Site::StreamKeys],
            ),
        ];
        // All are located before any is patched.
        let targets = groups.map(|(name, sites)| {
            let found = sites
                .iter()
                .map(|&s| scan.volume_load(s).map(|f| (f.rva, s.opcode())))
                .collect::<Result<Vec<_>, _>>();
            (name, found)
        });
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let slot = match volume::Slot::near(base, ceiling) {
            Ok(slot) => slot,
            Err(e) => {
                log.log(&format!("{}: off ({e})", voice::ID));
                return false;
            }
        };
        let mut on = Vec::new();
        for (name, target) in targets {
            let lifted = match target {
                Ok(places) => {
                    let places: Vec<_> = places
                        .into_iter()
                        .map(|(rva, opcode)| (base + rva as usize, opcode))
                        .collect();
                    // SAFETY: the host image is mapped for the life of the process; each address
                    // is the unique match of its locator, and the client has not run it yet.
                    unsafe { volume::lift_all(base..base + image_len as usize, &places, &slot) }
                        .map_err(|e| e.to_string())
                }
                Err(e) => Err(e.to_string()),
            };
            match lifted {
                // The patch stays for the life of the process.
                Ok(()) => on.push(name),
                Err(e) => log.log(&format!("{}: {name} unchanged ({e})", voice::ID)),
            }
        }
        if on.is_empty() {
            return false;
        }
        log.log(&format!(
            "{}: ceiling {ceiling} % ({})",
            voice::ID,
            on.join(", ")
        ));
        true
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (log, sigs, text, v);
        false
    }
}

/// UnlockedAvatarZoom (P.56), if the user switched it on: the avatar crop slider's maximum load
/// reads PhoeCord's own value. Returns whether it did.
fn install_avatar_zoom(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        use crate::hooks::volume;
        use crate::ui::avatar_zoom::{self as zoom, ID};
        use phoecord_transport::config::{Config, Paths};
        let paths = Paths::resolve();
        if !paths.config.is_file() {
            return false;
        }
        let max = match Config::load(&paths.config) {
            Ok(cfg) => zoom::max_zoom(&cfg),
            Err(e) => {
                log.log(&format!(
                    "{ID}: off ({} not readable: {e:#})",
                    paths.config.display()
                ));
                return false;
            }
        };
        let Some(max) = max else {
            return false;
        };
        if let Err(e) = checked_or_structural(v, sigs, &[crate::found::AVATAR_CROP_ZOOM]) {
            log.log(&format!("{ID}: off ({e})"));
            return false;
        }
        let image_len = image_len();
        let scan = crate::hooks::found::Scan {
            sigs,
            text,
            text_rva: v.text_rva,
            image_len,
            structural: structural(),
            build: v.file_version.as_deref().unwrap_or(""),
        };
        let rva = match scan.avatar_crop_zoom() {
            Ok(found) => found.rva,
            Err(e) => {
                log.log(&format!("{ID}: off ({e})"));
                return false;
            }
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let image = base..base + image_len as usize;
        let at = base + rva as usize;
        // The minimum's load, right before, must read the client's `1.0` too: two checked
        // values for a signature not yet run against the whole `.text`.
        let min_ok = at
            .checked_sub(crate::ui::voice::INSTRUCTION_LEN)
            .filter(|&m| m >= image.start)
            .and_then(|m| {
                // SAFETY: `m..m + 8` lies inside the mapped image (checked: `m` is in it and
                // `at`, eight bytes on, is a located instruction inside it).
                let code = unsafe { (m as *const [u8; 8]).read_unaligned() };
                crate::ui::voice::loaded_from(code, zoom::MIN_LOAD, m)
            })
            .filter(|&c| image.contains(&c) && c + size_of::<f32>() <= image.end)
            // SAFETY: the literal lies inside the mapped image (checked above).
            .is_some_and(|c| {
                unsafe { (c as *const f32).read_unaligned() }.to_bits()
                    == zoom::NATIVE_MIN.to_bits()
            });
        if !min_ok {
            log.log(&format!(
                "{ID}: off (the load before the maximum is not of the 1.0 minimum)"
            ));
            return false;
        }
        let slot = match volume::Slot::near(base, max) {
            Ok(slot) => slot,
            Err(e) => {
                log.log(&format!("{ID}: off ({e})"));
                return false;
            }
        };
        // SAFETY: the host image is mapped for the life of the process; `at` is the unique match
        // of its locator, and the client has not run it yet. The patch stays for the life of the
        // process.
        match unsafe { volume::lift_value(image, at, zoom::MAX_LOAD, zoom::NATIVE_MAX, &slot) } {
            Ok(_) => {
                log.log(&format!("{ID}: crop zoom up to {max}x"));
                true
            }
            Err(e) => {
                log.log(&format!("{ID}: off ({e})"));
                false
            }
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (log, sigs, text, v);
        false
    }
}

/// The callbacks of the UI surfaces around Phoenix's views (2.3.10). Each surface adds its own
/// here; a view nobody hooks is not touched.
#[cfg(target_arch = "x86_64")]
fn view_surfaces() -> crate::hooks::view_wrap::ViewHooks {
    crate::hooks::view_wrap::ViewHooks::new()
}

/// StreamerModeOnStream's switch (P.73): the client's own `set_streamer_mode`, called at the
/// next frame after a plugin asks (`hooks::streamer_mode`). Put in whether or not the plugin is
/// on at start (one atomic load per root render), so switching it on later needs no restart.
#[cfg(target_arch = "x86_64")]
fn streamer_mode_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    let setter = match scan.structural.map(|s| &s.targets.tweaks.streamer_mode) {
        Some(Ok(rva)) => *rva,
        Some(Err(e)) => return log.log(&format!("streamer mode: off ({e})")),
        None => return log.log("streamer mode: off (no structural locators on this build)"),
    };
    let requests = match scan.frame_requests() {
        Ok(found) => found,
        Err(e) => return log.log(&format!("streamer mode: off, no frames ({e})")),
    };
    // SAFETY: each address is the unique match of that function's locator in this image.
    unsafe {
        crate::hooks::frames::Frames::at(
            base + requests.rva as usize,
            base + requests.target.notify_rva as usize,
            requests.target.callbacks,
        );
        crate::hooks::streamer_mode::install(hooks, base + setter);
    }
    log.log("streamer mode: the client's switch is in");
}

/// The profile surface (2.3.14): registered only when one of its plugins is on at start and the
/// functions it builds with are found. Its switches and language are read once.
#[cfg(target_arch = "x86_64")]
fn profile_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::ui::profile;
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !profile::PLUGINS.iter().any(|id| config.is_enabled(id)) {
        return;
    }
    let found = match scan.element_builders() {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("profile surface: off ({e})"));
            return;
        }
    };
    // The profile's lines are text: without the text element there is nothing to draw.
    let text = match scan.element_text() {
        Ok(text) => text,
        Err(e) => {
            log.log(&format!("profile surface: off ({e})"));
            return;
        }
    };
    // SAFETY: each address is the unique match of that function's locator in this image.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
    };
    let lang = crate::ui::settings::language(&config);
    // On the proxy transport MutualGroupDMs' list is fetched in the proxy's process (P.2).
    if config.is_enabled(phoecord_plugins::mutual_group_dms::PLUGIN_ID)
        && crate::start::running().is_none()
    {
        watch_groups(log);
    }
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    // SAFETY: the builders are the client's own, and `register` puts the surface on
    // `ProfileView`'s render only.
    let client = unsafe {
        crate::hooks::profile::PhoenixProfile::new(
            crate::hooks::detour::ProcessMemory,
            builders,
            crate::hooks::profile::seen(),
            profile::Models::shared(),
            config,
            &lang,
            out,
        )
    };
    let client = match profile_kit(scan, base, log, builders) {
        Some(kit) => client.with_kit(kit),
        None => client,
    };
    // On the proxy transport the client's profile answers never pass through the loader.
    let client = match crate::start::running() {
        Some(_) => client,
        None => client.with_fetch(Box::new(fetch_profile)),
    };
    // Inside the profile's frames, so a popout holds the sections; else after the view.
    // SAFETY: `scan.text` is the image's code at its address, `into_any_rva` the client's
    // `into_any_element`, and `client` was made with the client's own functions.
    unsafe {
        crate::hooks::profile::install_card(
            hooks,
            scan.text,
            base + scan.text_rva as usize,
            base + found.target.into_any_rva as usize,
            client,
        );
    }
}

/// Asks the proxy for `user`'s profile answer and keeps it for the profile surface.
#[cfg(target_arch = "x86_64")]
fn fetch_profile(user: u64) {
    // A pipe request blocks: never on the UI thread.
    let spawned = std::thread::Builder::new()
        .name("phoecord-profile-get".into())
        .spawn(move || {
            let Ok(name) = pipe::current_pipe_name() else {
                return;
            };
            if let Ok(Msg::ProfileData {
                url: Some(url),
                body: Some(body),
                ..
            }) = pipe::request(&name, &Msg::ProfileGet { id: 1, user })
            {
                crate::hooks::profile::observe_response("GET", &url, 200, body.as_bytes());
                // Counts only: whose profile it is stays out of the log.
                let (accounts, badges) = serde_json::from_str(&body).map_or((0, 0), |v| {
                    let facts = crate::ui::profile::Facts::from_profile(&phoecord_core::Val::from_json(v));
                    (facts.connections.len(), facts.badges.len())
                });
                Logger::from_env().log(&format!(
                    "profile surface: an answer from the proxy ({accounts} linked accounts, {badges} badges)"
                ));
            }
        });
    if let Err(e) = spawned {
        Logger::from_env().log(&format!(
            "profile surface: no thread to ask the proxy ({e})"
        ));
    }
}

/// The profile's UI kit (2.4.9): with the style functions and their layout; buttons when the
/// click functions are found, motion when the frame functions are.
#[cfg(target_arch = "x86_64")]
fn profile_kit(
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
    builders: crate::hooks::element::Builders,
) -> Option<crate::hooks::profile::Kit> {
    let found = scan
        .element_styling()
        .and_then(|styling| Ok((styling, scan.element_layout()?)));
    let styling = match found {
        Ok((styling, _)) => styling,
        Err(e) => {
            log.log(&format!("profile surface: text only ({e})"));
            return None;
        }
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and
    // the style's layout was located in it.
    let mut builders = unsafe {
        builders
            .with_styling(crate::hooks::element::Styling::at(
                base + styling.rva as usize,
                base + styling.target.interactivity_rva as usize,
                base + styling.target.default_style_rva as usize,
                base + styling.target.alloc_rva as usize,
            ))
            .with_layout()
    };
    if let Ok(clicks) = scan.element_clicks() {
        // SAFETY: as above.
        builders = builders.with_clicks(unsafe {
            crate::hooks::click::Clicks::at(
                base + clicks.target.interactivity_rva as usize,
                base + clicks.target.alloc_rva as usize,
            )
        });
    }
    // SAFETY: as above.
    let frames = scan.frame_requests().ok().map(|found| unsafe {
        crate::hooks::frames::Frames::at(
            base + found.rva as usize,
            base + found.target.notify_rva as usize,
            found.target.callbacks,
        )
    });
    // ShowConnections' icons are the client's image element.
    match located_images(scan, base) {
        Ok(images) => builders = builders.with_images(images),
        Err(e) => log.log(&format!("profile surface: no pictures ({e})")),
    }
    let shared = crate::hooks::profile::KitShared::new(frames.is_some());
    if builders.clicks.is_some() && !shared.route() {
        log.log("profile surface: clicks not routed");
    }
    // 2.4.16: the roles button and the picture buttons run PermissionsViewer's and ViewIcons'
    // user menu entries: in process when this launch runs the plugins, else through the proxy,
    // whose windows come back through the modal relay (#508 on Stable 2.0.101321).
    if builders.clicks.is_some() {
        shared.set_menu(lazy_plugin_menu());
        log.log("profile surface: buttons run the plugins' menu entries");
    }
    Some(crate::hooks::profile::Kit {
        builders,
        frames,
        shared,
    })
}

/// What runs a plugin's menu entry for a click on PhoeCord's profile buttons, the avatars
/// (2.4.16) and the role pills button (P.1): picked on each click, in process when this launch
/// runs the plugins, else through the proxy's loader IPC, whose windows come back through
/// [`relay_windows`].
#[cfg(target_arch = "x86_64")]
fn lazy_plugin_menu() -> crate::hooks::profile::ProfileMenu {
    Box::new(|plugin, entry, click| {
        // The pipe may wait for the proxy, and the plugin may take its time: never on the UI
        // thread.
        let spawned = std::thread::Builder::new()
            .name("phoecord-profile-menu".into())
            .spawn(move || match LazyMenu::sink() {
                Some(sink) => sink.click(plugin, entry, click),
                None => Logger::from_env().log(&format!(
                    "profile surface: {plugin} {entry}: no plugins to run it"
                )),
            });
        if let Err(e) = spawned {
            Logger::from_env().log(&format!("profile surface: no menu thread ({e})"));
        }
    })
}

/// ViewIcons' click on a profile picture (2.4.16) and on a profile's banner (P.1): registered
/// only when `view_icons` is on at start and the element, style and click functions are found;
/// it hooks `Avatar`'s render closure (`avatar_render`) and the banner's (`banner_render*`).
#[cfg(target_arch = "x86_64")]
fn avatar_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::avatar;
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !config.is_enabled("view_icons") {
        return;
    }
    let found = (|| {
        let builders = scan.element_builders().map_err(|e| e.to_string())?;
        let styling = scan.element_styling().map_err(|e| e.to_string())?;
        scan.element_layout().map_err(|e| e.to_string())?;
        let clicks = scan.element_clicks().map_err(|e| e.to_string())?;
        Ok::<_, String>((builders, styling, clicks))
    })();
    let (found, styling, clicks) = match found {
        Ok(found) => found,
        Err(e) => return log.log(&format!("avatar clicks: off ({e})")),
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_styling(crate::hooks::element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
        .with_clicks(crate::hooks::click::Clicks::at(
            base + clicks.target.interactivity_rva as usize,
            base + clicks.target.alloc_rva as usize,
        ))
    };
    let shared = avatar::AvatarClicks::new();
    shared.set_menu(lazy_plugin_menu());
    if !shared.route() {
        return log.log("avatar clicks: off, clicks not routed");
    }
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    log.log("avatar clicks: on (profile-sized avatars)");
    // SAFETY: the builders are the client's own, and `add` puts the hook on `Avatar`'s render
    // closure only.
    unsafe {
        avatar::add(
            hooks,
            crate::hooks::detour::ProcessMemory,
            builders,
            shared.clone(),
            out.clone(),
        );
    }
    // P.1: the profile's banner takes the same click, through the same keys.
    log.log("banner clicks: on (profile and popout banners)");
    // SAFETY: as above; `add` puts the hook on the banner's render closures only.
    unsafe {
        crate::hooks::banner::add(
            hooks,
            crate::hooks::detour::ProcessMemory,
            builders,
            shared,
            out,
        );
    }
}

/// PermissionsViewer's button beside the client's own role pills (P.1): registered only when
/// `permissions_viewer` is on at start and the element, text, style and click functions are
/// found; it hooks the profile's roles section builder (`profile_roles_render`). Its click runs
/// "View Permissions" in process when this launch runs the plugins, else through the proxy
/// (#508 on builds without in-process, such as 0.1.0.2498).
#[cfg(target_arch = "x86_64")]
fn role_button_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::role_button;
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !config.is_enabled("permissions_viewer") {
        return;
    }
    let menu = lazy_plugin_menu();
    let found = (|| {
        let builders = scan.element_builders().map_err(|e| e.to_string())?;
        let text = scan.element_text().map_err(|e| e.to_string())?;
        let styling = scan.element_styling().map_err(|e| e.to_string())?;
        scan.element_layout().map_err(|e| e.to_string())?;
        let clicks = scan.element_clicks().map_err(|e| e.to_string())?;
        Ok::<_, String>((builders, text, styling, clicks))
    })();
    let (found, text, styling, clicks) = match found {
        Ok(found) => found,
        Err(e) => return log.log(&format!("role pills button: off ({e})")),
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
        .with_styling(crate::hooks::element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
        .with_clicks(crate::hooks::click::Clicks::at(
            base + clicks.target.interactivity_rva as usize,
            base + clicks.target.alloc_rva as usize,
        ))
    };
    let shared = role_button::RoleClicks::new();
    shared.set_menu(menu);
    if !shared.route() {
        return log.log("role pills button: off, clicks not routed");
    }
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    log.log("role pills button: on");
    // SAFETY: the builders are the client's own, and `add` puts the hook on the roles section's
    // builder only.
    unsafe {
        role_button::add(
            hooks,
            crate::hooks::detour::ProcessMemory,
            builders,
            shared,
            out,
        );
    }
}

/// MessageClickActions' click and Backspace on a message row (2.4.18): registered only when
/// `message_click_actions` is on at start and the element, style and click functions are found;
/// it hooks `RowView`'s render. A click that can do something goes to the plugin on a thread of
/// its own.
#[cfg(target_arch = "x86_64")]
fn message_click_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::message_click;
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !config.is_enabled("message_click_actions") {
        return;
    }
    let found = (|| {
        let builders = scan.element_builders().map_err(|e| e.to_string())?;
        let styling = scan.element_styling().map_err(|e| e.to_string())?;
        scan.element_layout().map_err(|e| e.to_string())?;
        let clicks = scan.element_clicks().map_err(|e| e.to_string())?;
        Ok::<_, String>((builders, styling, clicks))
    })();
    let (found, styling, clicks) = match found {
        Ok(found) => found,
        Err(e) => return log.log(&format!("message row clicks: off ({e})")),
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_styling(crate::hooks::element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
        .with_clicks(crate::hooks::click::Clicks::at(
            base + clicks.target.interactivity_rva as usize,
            base + clicks.target.alloc_rva as usize,
        ))
    };
    // The client's own reply and edit commands, for the double click; without them the plugin
    // still deletes, and `Host::message_command` says why it cannot reply or edit.
    match structural().map(|s| &s.targets.pane_commands) {
        Some(Ok(found)) => {
            crate::hooks::message_command::shared().configure(
                base + found.reply,
                base + found.edit,
                found.pane_type,
            );
            log.log("message row clicks: reply and edit commands found");
        }
        Some(Err(e)) => log.log(&format!("message row clicks: no reply or edit ({e})")),
        None => log.log("message row clicks: no reply or edit (no structural locators)"),
    }
    let shared = message_click::RowClicks::new(|press| {
        // A double click without Backspace can only reply or edit (no REST): decided and carried
        // out here, in the click's listener, which has the window and app the client's own
        // commands need. Anything else may call REST: never on the UI thread.
        if !press.backspace
            && let Some((window, app)) = crate::hooks::click::last_context()
            && crate::hooks::message_command::shared().is_configured()
        {
            let Some(transport) = crate::start::running() else {
                return;
            };
            if let Err(e) = transport.message_click(&press) {
                Logger::from_env().log(&format!("message row clicks: {e}"));
            }
            // SAFETY: inside a click listener the client called, on its UI thread, with this
            // window and app; the commands' addresses are the structural locator's.
            unsafe { crate::hooks::message_command::shared().run_pending(window, app) };
            return;
        }
        let spawned = std::thread::Builder::new()
            .name("phoecord-row-click".into())
            .spawn(move || {
                let Some(transport) = crate::start::running() else {
                    return;
                };
                if let Err(e) = transport.message_click(&press) {
                    Logger::from_env().log(&format!("message row clicks: {e}"));
                }
            });
        if let Err(e) = spawned {
            Logger::from_env().log(&format!("message row clicks: no thread ({e})"));
        }
    });
    if !shared.route() {
        return log.log("message row clicks: off, clicks not routed");
    }
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    log.log("message row clicks: on (double click, Backspace)");
    // SAFETY: the builders are the client's own, and `add` puts the hook on `RowView`'s render
    // only.
    unsafe {
        message_click::add(
            hooks,
            crate::hooks::detour::ProcessMemory,
            builders,
            shared,
            out,
        );
    }
}

/// Whether the background surface (3.1.4) is registered: the theme's `[background]` is then
/// served and drawn.
static BACKGROUND_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The theme's background picture (3.1.4): registered when the element, style and image builders
/// are all found. What it draws is set by [`apply_background`].
#[cfg(target_arch = "x86_64")]
fn background_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::{background, element};
    let abs = |rva: u32| base + rva as usize;
    let found = (|| {
        let builders = scan.element_builders().map_err(|e| e.to_string())?;
        let styling = scan.element_styling().map_err(|e| e.to_string())?;
        scan.element_layout().map_err(|e| e.to_string())?;
        let images = located_images(scan, base)?;
        Ok::<_, String>((builders, styling, images))
    })();
    let (found, styling, images) = match found {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("background: off ({e})"));
            return;
        }
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let builders = unsafe {
        element::Builders::at(
            abs(found.rva),
            abs(found.target.push_child_rva),
            abs(found.target.into_any_rva),
        )
        .with_styling(element::Styling::at(
            abs(styling.rva),
            abs(styling.target.interactivity_rva),
            abs(styling.target.default_style_rva),
            abs(styling.target.alloc_rva),
        ))
        .with_layout()
        .with_images(images)
    };
    let hook_log: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
    // SAFETY: the builders are the client's own, with styling, layout and images, and the client
    // is only given to the view-render wrap, on the root view's render.
    let client = unsafe {
        background::WrapClient::new(builders, crate::hooks::detour::ProcessMemory, hook_log)
    };
    background::add(hooks, client);
    BACKGROUND_ON.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Serves and draws `theme`'s `[background]` picture, or stops drawing one (3.1.4). Does nothing
/// while the background surface is not registered. The loopback server starts on the first
/// picture.
#[cfg(all(windows, target_arch = "x86_64"))]
fn apply_background(theme: &crate::theme::Theme, log: &Logger) {
    use crate::theme::serve::PictureServer;
    static SERVER: std::sync::OnceLock<Option<PictureServer>> = std::sync::OnceLock::new();
    if !BACKGROUND_ON.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let Some(background) = &theme.background else {
        if let Some(Some(server)) = SERVER.get() {
            let _ = server.set(None);
        }
        crate::hooks::background::set_url(None);
        return;
    };
    let server = SERVER.get_or_init(|| match PictureServer::start() {
        Ok(server) => Some(server),
        Err(e) => {
            log.log(&format!("background: off (no loopback server: {e})"));
            None
        }
    });
    let Some(server) = server else {
        return;
    };
    match server.set(Some(&background.image)) {
        Ok(url) => {
            crate::hooks::background::set_url(url.as_deref());
            log.log(&format!("background: {}", background.image.display()));
        }
        Err(e) => {
            crate::hooks::background::set_url(None);
            log.log(&format!("background: not drawn ({e})"));
        }
    }
}

/// The overlay (2.3.21): registered when the functions it wraps with are found. Its language is
/// read once; a missing or unreadable config leaves the system's, else English.
#[cfg(target_arch = "x86_64")]
fn overlay_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::overlay;
    use phoecord_transport::config::{Config, Paths};
    let found = match scan.element_builders() {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("overlay: off ({e})"));
            return;
        }
    };
    // Styled cards need the style functions and their layout; without them the cards are lines.
    let styling = scan
        .element_styling()
        .ok()
        .filter(|_| scan.element_layout().is_ok());
    // The cards are text: without the text element there is nothing to draw.
    let text = match scan.element_text() {
        Ok(text) => text,
        Err(e) => {
            log.log(&format!("overlay: off ({e})"));
            return;
        }
    };
    // SAFETY: each address is the unique match of that function's locator in this image.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
    };
    let builders = match styling {
        // SAFETY: as above, and the style's layout was located in this image.
        Some(styling) => unsafe {
            builders
                .with_styling(crate::hooks::element::Styling::at(
                    base + styling.rva as usize,
                    base + styling.target.interactivity_rva as usize,
                    base + styling.target.default_style_rva as usize,
                    base + styling.target.alloc_rva as usize,
                ))
                .with_layout()
        },
        None => builders,
    };
    let paths = Paths::resolve();
    let config = Config::load(&paths.config).unwrap_or_default();
    let lang = crate::ui::settings::language(&config);
    // PhoeCord's own updates, told as toasts (2.4.5, 2026-12-11).
    crate::ui::update_notice::watch(
        paths.data,
        paths.config,
        overlay::shared(),
        phoecord_i18n::Localizer::new(&lang),
        |line: &str| Logger::from_env().log(line),
    );
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    // SAFETY: the builders are the client's own, and the client is only given to the
    // view-render wrap, on the root view's render.
    let mut client =
        unsafe { overlay::WrapClient::new(builders, crate::hooks::detour::ProcessMemory, out) };
    if let Ok(found) = scan.frame_requests() {
        // SAFETY: each address is the unique match of that function's locator in this image.
        client = unsafe {
            client.with_frames(crate::hooks::frames::Frames::at(
                base + found.rva as usize,
                base + found.target.notify_rva as usize,
                found.target.callbacks,
            ))
        };
    }
    overlay::add(
        hooks,
        overlay::shared(),
        phoecord_i18n::Localizer::new(&lang),
        client,
    );
}

/// The modals plugins open (2.3.12): registered in an in-process launch, when the style and click
/// functions it draws with are found (the text field and the frame functions are optional: without
/// them a field is only a label, and Escape is seen at the next render of the root view).
#[cfg(target_arch = "x86_64")]
fn modal_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::{click, element, frames, modal};
    let abs = |rva: u32| base + rva as usize;
    let found = (|| {
        let builders = scan.element_builders().map_err(|e| e.to_string())?;
        let text = scan.element_text().map_err(|e| e.to_string())?;
        let styling = scan.element_styling().map_err(|e| e.to_string())?;
        scan.element_layout().map_err(|e| e.to_string())?;
        let clicks = scan.element_clicks().map_err(|e| e.to_string())?;
        Ok::<_, String>((builders, text, styling, clicks))
    })();
    let (found, text, styling, clicks) = match found {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("modal: off ({e})"));
            return;
        }
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let mut builders = unsafe {
        element::Builders::at(
            abs(found.rva),
            abs(found.target.push_child_rva),
            abs(found.target.into_any_rva),
        )
        .with_text(abs(text.rva))
        .with_styling(element::Styling::at(
            abs(styling.rva),
            abs(styling.target.interactivity_rva),
            abs(styling.target.default_style_rva),
            abs(styling.target.alloc_rva),
        ))
        .with_layout()
        .with_clicks(click::Clicks::at(
            abs(clicks.target.interactivity_rva),
            abs(clicks.target.alloc_rva),
        ))
    };
    let inputs = crate::hooks::input::bar_len_for_build(Some(scan.build))
        .ok_or_else(|| "the search bar's size is not known on this build".to_owned())
        .and_then(|len| {
            scan.element_input()
                .map(|input| (input, len))
                .map_err(|e| e.to_string())
        });
    match inputs {
        // SAFETY: as above.
        Ok((input, bar_len)) => {
            builders = builders.with_inputs(unsafe {
                crate::hooks::input::Inputs::at(
                    abs(input.rva),
                    abs(input.target.bar_rva),
                    abs(input.target.into_any_rva),
                    abs(input.target.read_rva),
                    abs(input.target.value_rva),
                    abs(input.target.dealloc_rva),
                    bar_len,
                )
            })
        }
        Err(e) => log.log(&format!("modal: no text fields ({e})")),
    }
    match located_images(scan, base) {
        Ok(images) => builders = builders.with_images(images),
        Err(e) => log.log(&format!("modal: pictures as links ({e})")),
    }
    let hook_log: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
    // On the proxy transport the plugins run in the proxy: what the user does with their
    // windows goes back over the pipe, and their windows come in over it.
    let deliver: modal::Deliver = std::sync::Arc::new(|said| match crate::start::running() {
        Some(transport) => transport.modal_said(said),
        None => relay_said(said),
    });
    // The Sessions, Experiments and Implicit Friends settings pages open their plugin's window and answer it.
    crate::ui::plugin_pages::connect(
        std::sync::Arc::new(|plugin, entry| {
            use crate::hooks::context_menu::MenuSink as _;
            let click = phoecord_transport::menu::MenuClick::SettingsPage;
            // The plugin may take its time (a request to Discord, IPC): never on the UI thread.
            let _ = std::thread::Builder::new()
                .name("phoecord-settings-page".into())
                .spawn(move || LazyMenu.click(plugin, entry, click));
        }),
        deliver.clone(),
    );
    relay_windows();
    crate::hooks::menu_gate::start();
    let memory = || crate::hooks::detour::ProcessMemory;
    let modals = crate::ui::modal::shared();
    // SAFETY: the builders are the client's own, and the client is only given to the view-render
    // wrap, on the root view's render.
    let routed = match scan.frame_requests() {
        Ok(found) => {
            // SAFETY: as above.
            let frames = unsafe {
                frames::Frames::at(
                    abs(found.rva),
                    abs(found.target.notify_rva),
                    found.target.callbacks,
                )
            };
            // A plugin opens its modal on its own thread: a click watches the next frames for
            // it (2.4.10).
            frames::set_poller(frames, modal::redraw_if_wanted);
            let redraw = modal::FrameRedraw::new(frames, memory());
            let client =
                unsafe { modal::WrapClient::new(builders, memory(), redraw, modal::escape_down) };
            register_modals(
                hooks,
                modals,
                std::sync::Arc::new(client),
                deliver,
                hook_log,
            )
        }
        Err(e) => {
            log.log(&format!(
                "modal: no frame requests ({e}): Escape waits for a render"
            ));
            let client = unsafe {
                modal::WrapClient::new(builders, memory(), modal::NoFrames, modal::escape_down)
            };
            register_modals(
                hooks,
                modals,
                std::sync::Arc::new(client),
                deliver,
                hook_log,
            )
        }
    };
    if !routed {
        log.log("modal: clicks not routed");
    }
    log.log("modal: the root view is hooked for plugin modals, once the detour is in");
}

/// Puts the modal hook on the root view and routes its clicks; whether the route took.
#[cfg(target_arch = "x86_64")]
fn register_modals<C: crate::hooks::modal::ModalClient>(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    modals: std::sync::Arc<std::sync::Mutex<crate::ui::modal::Modals>>,
    client: std::sync::Arc<C>,
    deliver: crate::hooks::modal::Deliver,
    log: crate::hooks::guard::LogFn,
) -> bool {
    let surface = crate::hooks::modal::Surface::new(modals, client, deliver);
    crate::hooks::modal::add(hooks, surface.clone(), log);
    crate::hooks::modal::route(surface)
}

/// Plugin quick toggles on the account panel (2.3.17): registered only when
/// `[plugins.quick_toggles]` names a plugin at start and the functions they are built with are
/// found.
#[cfg(target_arch = "x86_64")]
fn account_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    switch_rows: Result<crate::locators::settings_page::SettingsPage, String>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::{account, element, switch};
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    let ids = crate::ui::account::wanted(&config);
    if ids.is_empty() {
        return;
    }
    // The switches are a card pinned over the panel's root: styled, laid out (2.3.17, run on
    // 0.1.0.2208).
    let found = scan
        .element_builders()
        .and_then(|b| Ok((b, scan.element_styling()?)))
        .and_then(|both| {
            scan.element_layout()?;
            Ok(both)
        })
        .map_err(|e| e.to_string())
        .and_then(|both| Ok((both, switch_rows?, settings_host_of_process()?)));
    let ((builders, styling), rows, host) = match found {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("account panel surface: off ({e})"));
            return;
        }
    };
    let Some(switch_layout) = switch::layout_for_build(Some(scan.build)) else {
        log.log("account panel surface: off (no switch row layout for this build)");
        return;
    };
    let abs = |rva: u32| base + rva as usize;
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let (builders, switches) = unsafe {
        (
            element::Builders::at(
                abs(builders.rva),
                abs(builders.target.push_child_rva),
                abs(builders.target.into_any_rva),
            )
            .with_styling(element::Styling::at(
                abs(styling.rva),
                abs(styling.target.interactivity_rva),
                abs(styling.target.default_style_rva),
                abs(styling.target.alloc_rva),
            ))
            .with_layout(),
            switch::Switches::at(
                abs(rows.switch_row_rva),
                abs(rows.switch_label_rva),
                abs(rows.switch_into_any_rva),
                switch_layout,
            ),
        )
    };
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    // SAFETY: the functions are the client's own, and the surface goes on `PanelView`'s render
    // only.
    let surface = unsafe {
        account::QuickToggles::new(
            crate::hooks::detour::ProcessMemory,
            builders,
            switches,
            host,
            ids,
            out,
        )
    };
    hooks.add(crate::found::View::AccountPanel, surface);
}

/// CharacterCounter on the composer (P.29): registered only when `[plugins.character_counter]`
/// is enabled at start and the functions it draws and reads with are found. The frame functions
/// are optional: without them the count moves only when the composer is drawn anyway.
#[cfg(target_arch = "x86_64")]
fn character_counter_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::{character_counter, element, frames::Frames, input::Inputs};
    use phoecord_transport::config::{Config, Paths};
    const ID: &str = phoecord_plugins::character_counter::PLUGIN_ID;
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !config.is_enabled(ID) {
        log.log("character counter: not registered (the plugin is off in the config at start)");
        return;
    }
    let effects = plugin_flag(&config, ID, "colorEffects", true);
    let found = scan
        .element_builders()
        .and_then(|b| Ok((b, scan.element_text()?, scan.element_styling()?)))
        .and_then(|all| {
            scan.element_layout()?;
            Ok(all)
        });
    let (builders, text, styling) = match found {
        Ok(found) => found,
        Err(e) => return log.log(&format!("character counter: off ({e})")),
    };
    let input = match scan.element_input() {
        Ok(input) => input,
        Err(e) => return log.log(&format!("character counter: off, no text field ({e})")),
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and
    // the style's layout was located in it.
    let (builders, inputs) = unsafe {
        (
            element::Builders::at(
                base + builders.rva as usize,
                base + builders.target.push_child_rva as usize,
                base + builders.target.into_any_rva as usize,
            )
            .with_text(base + text.rva as usize)
            .with_styling(element::Styling::at(
                base + styling.rva as usize,
                base + styling.target.interactivity_rva as usize,
                base + styling.target.default_style_rva as usize,
                base + styling.target.alloc_rva as usize,
            ))
            .with_layout(),
            Inputs::at(
                base + input.rva as usize,
                base + input.target.bar_rva as usize,
                base + input.target.into_any_rva as usize,
                base + input.target.read_rva as usize,
                base + input.target.value_rva as usize,
                base + input.target.dealloc_rva as usize,
                // Only the bar's size, which reading a field does not use.
                0,
            ),
        )
    };
    let frames = match scan.frame_requests() {
        // SAFETY: each address is the unique match of that function's locator in this image.
        Ok(found) => Some(unsafe {
            Frames::at(
                base + found.rva as usize,
                base + found.target.notify_rva as usize,
                found.target.callbacks,
            )
        }),
        Err(e) => {
            log.log(&format!("character counter: no motion ({e})"));
            None
        }
    };
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    let own = phoecord_plugins::character_counter::shared_tier();
    let settings = character_counter::Settings {
        effects,
        tier: Box::new(move || phoecord_plugins::character_counter::real_tier(&own)),
        enabled: Box::new(|| {
            crate::start::engine()
                .map(|e| e.cfg().is_enabled(ID))
                .unwrap_or(true)
        }),
    };
    // SAFETY: the functions are the client's own, and the hook goes on `ComposerView`'s render
    // only.
    let hook = unsafe {
        character_counter::CharacterCounterHook::new(
            crate::hooks::detour::ProcessMemory,
            builders,
            frames,
            inputs,
            settings,
            out.clone(),
        )
    };
    // The draft is fetched between frames, never in the render.
    // SAFETY: `inputs` are the client's own.
    unsafe {
        character_counter::spawn_fetch(
            hook.fetcher(),
            inputs,
            crate::hooks::detour::ProcessMemory,
            out,
        )
    };
    hooks.add(crate::found::View::Composer, hook);
}

/// The call timer on the account panel (2.3.16): registered only when `[plugins.call_timer]` is
/// enabled at start and the functions it draws with are found. The frame functions are optional:
/// without them the time moves only when the panel is drawn anyway.
#[cfg(target_arch = "x86_64")]
fn call_timer_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::{call_timer, element, frames::Frames};
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    let Some(format) = crate::ui::call_timer::wanted(&config) else {
        return;
    };
    let found = scan
        .element_builders()
        .and_then(|b| Ok((b, scan.element_text()?, scan.element_styling()?)))
        .and_then(|all| {
            scan.element_layout()?;
            Ok(all)
        });
    let (builders, text, styling) = match found {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("call timer: off ({e})"));
            return;
        }
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and
    // the style's layout was located in it.
    let builders = unsafe {
        element::Builders::at(
            base + builders.rva as usize,
            base + builders.target.push_child_rva as usize,
            base + builders.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
        .with_styling(element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
    };
    let frames = match scan.frame_requests() {
        // SAFETY: each address is the unique match of that function's locator in this image.
        Ok(found) => Some(unsafe {
            Frames::at(
                base + found.rva as usize,
                base + found.target.notify_rva as usize,
                found.target.callbacks,
            )
        }),
        Err(e) => {
            log.log(&format!("call timer: no motion ({e})"));
            None
        }
    };
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    let call = phoecord_plugins::call_timer::shared_call();
    // Switched off mid-call (the settings page, `/phoecord`): the plugin no longer hears the call
    // end, so the note is cleared here and the row goes with it.
    let enabled = || {
        crate::start::engine()
            .map(|e| e.cfg().is_enabled(crate::ui::call_timer::ID))
            .unwrap_or(true)
    };
    // SAFETY: the functions are the client's own, and the hook goes on `PanelView`'s render only.
    let hook = unsafe {
        call_timer::CallTimerHook::new(
            crate::hooks::detour::ProcessMemory,
            builders,
            frames,
            move || {
                if enabled() {
                    call.elapsed()
                } else {
                    call.leave();
                    None
                }
            },
            format,
            out,
        )
    };
    hooks.add(crate::found::View::AccountPanel, hook);
}

/// ShowTimeoutDuration on the proxy transport: the observer sees no REST responses, so the
/// authors of the history's messages are known to the proxy's plugin only.
#[cfg(target_arch = "x86_64")]
fn ask_proxy_for_timeouts() {
    use crate::hooks::{ask, row_ui};
    let fetch = |message| {
        let name = pipe::current_pipe_name().ok()?;
        match pipe::request(&name, &Msg::TimeoutGet { id: 1, message }).ok()? {
            Msg::TimeoutValue {
                until_ms,
                hover_only,
                ..
            } => Some(until_ms.map(|until_ms| row_ui::Timeout {
                until_ms,
                hover_only,
            })),
            _ => None,
        }
    };
    let (stale, retry) = (Duration::from_secs(30), Duration::from_secs(5));
    match ask::spawn("phoecord-timeout-ask", stale, retry, fetch) {
        Ok(asked) => row_ui::set_remote_timeouts(Box::new(move |message| {
            let on = crate::start::observer()
                .is_some_and(|e| e.cfg().is_enabled("show_timeout_duration"));
            let limit = Duration::from_millis(20);
            on.then(|| asked.get_waiting(message, Instant::now(), limit))?
        })),
        Err(e) => Logger::from_env().log(&format!("message rows: no timeout thread ({e})")),
    }
}

/// ForceOwnerCrown on the client's own crown: sets the "is owner" flag of the owner's member row
/// before the row is built ([`crate::hooks::owner_crown`]). Whether the hook is in.
#[cfg(target_arch = "x86_64")]
fn owner_crown_hook(scan: &crate::hooks::found::Scan<'_>, base: usize, log: &Logger) -> bool {
    use crate::hooks::owner_crown;
    if crate::hooks::skip::skipped("owner_crown") {
        return false;
    }
    let row = match scan.member_row_build() {
        Ok(row) => row,
        Err(e) => {
            log.log(&format!("owner crown: no native crown ({e})"));
            return false;
        }
    };
    // Filled by this process's plugins: the observer's behind a proxy (task 2.4.28).
    let owner = |guild| phoecord_plugins::names::shared_names().owner(guild);
    let Ok(mut set) = crate::hook::global().lock() else {
        log.log("owner crown: no native crown (hook set poisoned)");
        return false;
    };
    // SAFETY: the target is the unique match of its locator in this image.
    let placed =
        unsafe { owner_crown::prepare(&mut set, base + row.rva as usize, Box::new(owner)) }
            .and_then(|()| set.install_all());
    match placed {
        Ok(()) => {
            log.log("owner crown: on the client's own crown");
            true
        }
        Err(e) => {
            log.log(&format!("owner crown: no native crown ({e})"));
            false
        }
    }
}

/// CallTimer's hover card on a voice user's row (P.25): placed only when `[plugins.call_timer]`
/// is enabled at start and the row builder and the functions the card is drawn with are found.
#[cfg(target_arch = "x86_64")]
fn voice_user_card_surface(scan: &crate::hooks::found::Scan<'_>, base: usize, log: &Logger) {
    use crate::hooks::{element, voice_user_card};
    use phoecord_transport::config::{Config, Paths};
    if crate::hooks::skip::skipped("voice_card") {
        return;
    }
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    let Some(format) = crate::ui::call_timer::wanted(&config) else {
        return;
    };
    let found = scan.voice_user_row().and_then(|row| {
        scan.element_layout()?;
        Ok((
            row,
            scan.element_builders()?,
            scan.element_text()?,
            scan.element_styling()?,
        ))
    });
    let (row, builders, text, styling) = match found {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("call timer: no hover card ({e})"));
            return;
        }
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and
    // the style's layout was located in it.
    let builders = unsafe {
        element::Builders::at(
            base + builders.rva as usize,
            base + builders.target.push_child_rva as usize,
            base + builders.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
        .with_styling(element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
    };
    let probe = std::env::var_os(voice_user_card::PROBE_VAR).is_some_and(|v| v == "1");
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    let Ok(mut set) = crate::hook::global().lock() else {
        log.log("call timer: no hover card (hook set poisoned)");
        return;
    };
    // SAFETY: the target is the unique match of its locator in this image, the builders are
    // the client's own.
    let placed = unsafe {
        voice_user_card::prepare(
            &mut set,
            base + row.rva as usize,
            builders,
            format,
            probe,
            out,
        )
    }
    .and_then(|()| set.install_all());
    match placed {
        Ok(()) if probe => log.log("call timer: hover card on, argument log on"),
        Ok(()) => log.log("call timer: hover card on"),
        Err(e) => log.log(&format!("call timer: no hover card ({e})")),
    }
}

/// The Spotify player's card on the account panel (2.3.17): registered only when
/// `[plugins.spotify_controls]` is enabled at start and the functions it draws with are found.
/// The cover and the frame functions are optional: without them the card has no picture and the
/// bar moves only when the panel is drawn anyway.
#[cfg(target_arch = "x86_64")]
fn spotify_player_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::{element, frames::Frames, spotify_player};
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !crate::ui::spotify_player::wanted(&config) {
        return;
    }
    // The quick toggles' card leaves room for the player, whether or not it can be drawn.
    crate::hooks::account::reserve_for_player();
    let found = scan
        .element_builders()
        .and_then(|b| Ok((b, scan.element_text()?, scan.element_styling()?)))
        .and_then(|all| {
            scan.element_layout()?;
            Ok(all)
        });
    let (builders, text, styling) = match found {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("spotify player: off ({e})"));
            return;
        }
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and
    // the style's layout was located in it.
    let mut builders = unsafe {
        element::Builders::at(
            base + builders.rva as usize,
            base + builders.target.push_child_rva as usize,
            base + builders.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
        .with_styling(element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
    };
    match located_images(scan, base) {
        Ok(images) => builders = builders.with_images(images),
        Err(e) => log.log(&format!("spotify player: no cover ({e})")),
    }
    match scan.element_clicks() {
        Ok(clicks) => {
            // SAFETY: each address is the unique match of that function's locator in this image.
            builders = builders.with_clicks(unsafe {
                crate::hooks::click::Clicks::at(
                    base + clicks.target.interactivity_rva as usize,
                    base + clicks.target.alloc_rva as usize,
                )
            });
            let routed = crate::hooks::click::route(spotify_player::SPOTIFY_KEYS, |key, _app| {
                let Some((action, _, _)) = spotify_player::BUTTONS.get(key) else {
                    return;
                };
                // Spotify's API is called from the plugin: never on the UI thread. In-process the
                // plugin runs here; through the proxy (#544) it runs there and is told by pipe.
                std::thread::spawn(move || {
                    let sent = match crate::start::running() {
                        Some(transport) => transport.player_action(action),
                        None => player_action_to_proxy(action),
                    };
                    if let Err(e) = sent {
                        Logger::from_env().log(&format!("spotify player: {action}: {e}"));
                    }
                });
            });
            if !routed {
                log.log("spotify player: no buttons, clicks not routed");
            }
        }
        Err(e) => log.log(&format!("spotify player: no buttons ({e})")),
    }
    let frames = match scan.frame_requests() {
        // SAFETY: each address is the unique match of that function's locator in this image.
        Ok(found) => Some(unsafe {
            Frames::at(
                base + found.rva as usize,
                base + found.target.notify_rva as usize,
                found.target.callbacks,
            )
        }),
        Err(e) => {
            log.log(&format!("spotify player: no motion ({e})"));
            None
        }
    };
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    let player = phoecord_plugins::spotify_controls::shared_player();
    // Switched off mid-track (the settings page, `/phoecord`): the plugin hears nothing more, so
    // the note is cleared here and the card goes with it.
    let enabled = || {
        crate::start::engine()
            .map(|e| e.cfg().is_enabled(crate::ui::spotify_player::ID))
            .unwrap_or(true)
    };
    // SAFETY: the functions are the client's own, and the hook goes on `PanelView`'s render only.
    let hook = unsafe {
        spotify_player::SpotifyPlayerHook::new(
            crate::hooks::detour::ProcessMemory,
            builders,
            frames,
            move || {
                if !enabled() {
                    player.stop();
                    return None;
                }
                let now = phoecord_plugins::spotify_controls::unix_ms();
                let track = player.now_playing(now)?;
                Some(spotify_player::Playing {
                    position: track.position_secs(now),
                    length: track.length_secs(),
                    subsec_ms: (now.saturating_sub(track.start_ms) % 1000) as u32,
                    title: track.title,
                    artists: track.artists,
                    cover: track.cover,
                })
            },
            out,
        )
    };
    hooks.add(crate::found::View::AccountPanel, hook);
}

/// A click on the Spotify player card's buttons on a proxy launch: the proxy's SpotifyControls
/// calls Spotify (#544).
#[cfg(target_arch = "x86_64")]
fn player_action_to_proxy(action: &str) -> Result<(), String> {
    let msg = ipc::modal_event(
        crate::ui::spotify_player::ID,
        &phoecord_core::UiEvent::PlayerAction { action },
    )
    .ok_or("no message for the click")?;
    pipe::current_pipe_name()
        .and_then(|name| pipe::send_all(&name, &[msg]))
        .map_err(|e| format!("the proxy was not told ({e})"))
}

/// The toolbox over the title bar (2.3.23): registered only when `[plugins.toolbox]` names a
/// plugin at start and every function it is built and pinned with is found.
#[cfg(target_arch = "x86_64")]
fn toolbox_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    switch_rows: Result<crate::locators::settings_page::SettingsPage, String>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::{element, switch, toolbox};
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    let Some(wanted) = crate::ui::toolbox::wanted(&config) else {
        return;
    };
    let found = scan
        .element_builders()
        .and_then(|b| Ok((b, scan.element_styling()?)))
        .map_err(|e| e.to_string())
        .and_then(|both| Ok((both, switch_rows?, settings_host_of_process()?)));
    let ((builders, styling), rows, host) = match found {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("toolbox surface: off ({e})"));
            return;
        }
    };
    // The row of switches is laid out when the style's layout is found; else one under the
    // other (the title bar cuts off all but the first).
    let laid_out = scan.element_layout().is_ok();
    let Some(switch_layout) = switch::layout_for_build(Some(scan.build)) else {
        log.log("toolbox surface: off (no switch row layout for this build)");
        return;
    };
    let abs = |rva: u32| base + rva as usize;
    // SAFETY: each address is the unique match of that function's locator in this image.
    let (builders, switches) = unsafe {
        (
            element::Builders::at(
                abs(builders.rva),
                abs(builders.target.push_child_rva),
                abs(builders.target.into_any_rva),
            )
            .with_styling(element::Styling::at(
                abs(styling.rva),
                abs(styling.target.interactivity_rva),
                abs(styling.target.default_style_rva),
                abs(styling.target.alloc_rva),
            )),
            switch::Switches::at(
                abs(rows.switch_row_rva),
                abs(rows.switch_label_rva),
                abs(rows.switch_into_any_rva),
                switch_layout,
            ),
        )
    };
    let builders = if laid_out {
        // SAFETY: the style's layout was located in this image.
        unsafe { builders.with_layout() }
    } else {
        builders
    };
    // The button with a menu (2.3.23) needs the text element, the click functions and a route for
    // the click; without any of them the first switch stays.
    let builders = match (laid_out, scan.element_text(), scan.element_clicks()) {
        (true, Ok(text), Ok(clicks)) => {
            // SAFETY: each address is the unique match of that function's locator in this image.
            let with_button = unsafe {
                builders
                    .with_text(abs(text.rva))
                    .with_clicks(crate::hooks::click::Clicks::at(
                        abs(clicks.target.interactivity_rva),
                        abs(clicks.target.alloc_rva),
                    ))
            };
            if toolbox::route(host.clone()) {
                with_button
            } else {
                log.log("toolbox surface: no button, the click is not routed");
                builders
            }
        }
        _ => builders,
    };
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    // SAFETY: the functions are the client's own, and the surface goes on `ChromeView`'s render
    // only.
    let surface = unsafe {
        toolbox::ToolboxHook::new(
            crate::hooks::detour::ProcessMemory,
            builders,
            switches,
            host,
            wanted,
            out,
        )
    };
    hooks.add(crate::found::View::WindowChrome, surface);
}

/// The built-in plugins that put a button in the title bar (`MenuKind::TitleBar`, #541): the
/// surface is registered only while one is on at start.
#[cfg(target_arch = "x86_64")]
const TITLE_BAR_PLUGINS: &[&str] = &["rmcord"];

/// Plugin buttons in the title bar (#541), on `ChromeView`'s render beside the toolbox:
/// registered when a plugin of [`TITLE_BAR_PLUGINS`] is on at start and the element, text, style
/// (with its layout) and click functions are found. Says in the log why it stays off.
#[cfg(target_arch = "x86_64")]
fn title_bar_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::title_bar;
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    let wanted: Vec<&str> = TITLE_BAR_PLUGINS
        .iter()
        .copied()
        .filter(|id| config.is_enabled(id))
        .collect();
    if wanted.is_empty() {
        return;
    }
    let found = scan
        .element_builders()
        .and_then(|b| Ok((b, scan.element_text()?)))
        .and_then(|(b, t)| Ok((b, t, scan.element_styling()?)))
        .and_then(|(b, t, s)| {
            scan.element_layout()?;
            Ok((b, t, s, scan.element_clicks()?))
        });
    let (found, text, styling, clicks) = match found {
        Ok(found) => found,
        Err(e) => return log.log(&format!("title bar buttons: off ({e})")),
    };
    let abs = |rva: u32| base + rva as usize;
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            abs(found.rva),
            abs(found.target.push_child_rva),
            abs(found.target.into_any_rva),
        )
        .with_text(abs(text.rva))
        .with_styling(crate::hooks::element::Styling::at(
            abs(styling.rva),
            abs(styling.target.interactivity_rva),
            abs(styling.target.default_style_rva),
            abs(styling.target.alloc_rva),
        ))
        .with_layout()
        .with_clicks(crate::hooks::click::Clicks::at(
            abs(clicks.target.interactivity_rva),
            abs(clicks.target.alloc_rva),
        ))
    };
    // Without them the title bar shows the buttons only when the client draws it again by itself.
    let frames = match scan.frame_requests() {
        // SAFETY: each address is the unique match of that function's locator in this image.
        Ok(found) => Some(unsafe {
            crate::hooks::frames::Frames::at(
                abs(found.rva),
                abs(found.target.notify_rva),
                found.target.callbacks,
            )
        }),
        Err(e) => {
            log.log(&format!("title bar buttons: no redraw ({e})"));
            None
        }
    };
    let buttons = title_bar::TitleButtons::new(
        Some(std::sync::Arc::new(LazyMenu)),
        crate::hooks::typing::shown_channel,
    );
    if !buttons.route() {
        return log.log("title bar buttons: off, clicks not routed");
    }
    if !buttons.start() {
        return log.log("title bar buttons: off, no thread for the buttons");
    }
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    // SAFETY: the functions are the client's own, and the surface goes on `ChromeView`'s render
    // only.
    let surface = unsafe {
        title_bar::TitleBarHook::new(
            crate::hooks::detour::ProcessMemory,
            builders,
            buttons,
            frames,
            out,
        )
    };
    hooks.add(crate::found::View::WindowChrome, surface);
    log.log(&format!(
        "title bar buttons: on the title bar ({})",
        wanted.join(", ")
    ));
}

/// MessageLogger's message rows (2.3.4) and Translate's accessory under them (2.4.9):
/// registered only when one of the two plugins is on at start and the functions they build with
/// are found.
#[cfg(target_arch = "x86_64")]
fn message_row_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::message_row;
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    let veil = config.is_enabled("blur_nsfw");
    let timeouts = config.is_enabled("show_timeout_duration");
    let marks = header_marks_on(&config);
    if !config.is_enabled("message_logger")
        && !config.is_enabled("translate")
        && !veil
        && !timeouts
        && !marks.0
        && !marks.1
    {
        return;
    }
    let found = match scan.element_builders() {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("message rows: off ({e})"));
            return;
        }
    };
    // The row's lines are text: without the text element there is nothing to draw.
    let text = match scan.element_text() {
        Ok(text) => text,
        Err(e) => {
            log.log(&format!("message rows: off ({e})"));
            return;
        }
    };
    // SAFETY: each address is the unique match of that function's locator in this image.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
    };
    // Strike-through and history on hover, apart: without them every line is shown unstyled.
    let builders = match scan.element_styling() {
        Ok(found) => {
            // SAFETY: each address is the unique match of that function's locator in this image.
            let styling = unsafe {
                crate::hooks::element::Styling::at(
                    base + found.rva as usize,
                    base + found.target.interactivity_rva as usize,
                    base + found.target.default_style_rva as usize,
                    base + found.target.alloc_rva as usize,
                )
            };
            builders.with_styling(styling)
        }
        Err(e) => {
            log.log(&format!("message rows: unstyled ({e})"));
            builders
        }
    };
    let lang = crate::ui::settings::language(&config);
    // The 2.4.9 row, drawn with the UI kit: it needs the style functions and their layout, else
    // the older marks and lines below are drawn.
    if builders.styling.is_some()
        && let Ok(_) = scan.element_layout()
    {
        row_ui_surface(hooks, scan, base, log, builders, &config, &lang, veil);
        return;
    }
    // SAFETY: the builders are the client's own, and `add` puts the hook on `RowView`'s render
    // only.
    unsafe {
        message_row::add(
            hooks,
            crate::hooks::detour::ProcessMemory,
            builders,
            phoecord_i18n::Localizer::new(&lang),
            message_row::logged,
        );
        // After the marks, so they stay inside the row the translation goes under.
        message_row::add_translations(
            hooks,
            crate::hooks::detour::ProcessMemory,
            builders,
            phoecord_i18n::Localizer::new(&lang),
            message_row::translated,
        );
        // Last, so the veil covers what the hooks above put into the row.
        if veil {
            message_row::add_veil(
                hooks,
                crate::hooks::detour::ProcessMemory,
                builders,
                message_row::blurred,
            );
        }
    }
}

/// PlatformIndicators on the member list (2.4.9): registered only when `platform_indicators` is
/// on at start and the element functions (with their layout, to pin and colour) are found.
#[cfg(target_arch = "x86_64")]
fn member_row_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::member_row;
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !config.is_enabled("platform_indicators") {
        return;
    }
    let found = match scan.element_builders() {
        Ok(found) => found,
        Err(e) => return log.log(&format!("member rows: off ({e})")),
    };
    let text = match scan.element_text() {
        Ok(text) => text,
        Err(e) => return log.log(&format!("member rows: off ({e})")),
    };
    // Pinned pills need the style functions and their layout; without them nothing is drawn.
    let styling = match scan
        .element_styling()
        .and_then(|styling| Ok((styling, scan.element_layout()?)))
    {
        Ok((styling, _)) => styling,
        Err(e) => return log.log(&format!("member rows: off, no style ({e})")),
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
        .with_styling(crate::hooks::element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
    };
    log.log("member rows: platform indicators on");
    // SAFETY: the builders are the client's own, and `add` puts the hook on `MemberRowView`'s
    // render only.
    unsafe {
        member_row::add(
            hooks,
            crate::hooks::detour::ProcessMemory,
            builders,
            member_row::presence,
        );
    }
}

/// The marks after a name in the member list (2.3.13): ForceOwnerCrown's crown and
/// ShowHiddenThings' timeout mark (P.3). Registered only when one of them is on at start (the
/// crown only where the client's own crown hook is not found) and the element functions (with
/// their layout, to pin) are found. After PlatformIndicators' pills, which it keeps clear of.
#[cfg(target_arch = "x86_64")]
fn member_nodes_surface(base: usize, log: &Logger) {
    use crate::hooks::member_nodes;
    use phoecord_transport::config::{Config, Paths};
    // Only where the member list's rows are UI nodes (Discord 2.0.x): 0.1.0.2498's rows are GPUI
    // views, drawn on by the member-row and name-icon surfaces.
    let Some(nodes) = crate::structural::layouts().and_then(|l| l.member_nodes.as_ref().ok())
    else {
        return;
    };
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    let on = crate::ui::name::On {
        show_me_your_name: false,
        force_owner_crown: config.is_enabled("force_owner_crown"),
        show_hidden_things: config.is_enabled("show_hidden_things"),
    };
    let platforms = config.is_enabled("platform_indicators");
    if !on.force_owner_crown && !on.show_hidden_things && !platforms {
        return;
    }
    let names = phoecord_plugins::names::shared_names();
    let hidden = phoecord_plugins::show_hidden_things::shared_hidden();
    let explain: member_nodes::Explain = {
        let (names, hidden) = (names.clone(), hidden.clone());
        Box::new(move |user| {
            let guild = crate::hooks::open_server::current();
            member_nodes::explain_row(
                user,
                member_nodes::RowFacts {
                    guild,
                    owner: guild.and_then(|g| names.owner(g)),
                    crown_on: on.force_owner_crown,
                    timeouts_on: on.show_hidden_things,
                    timed_out: guild.is_some_and(|g| hidden.timed_out(g, user)),
                    platforms_on: platforms,
                    platforms: if platforms {
                        crate::hooks::member_row::presence(user).len()
                    } else {
                        0
                    },
                },
            )
        })
    };
    let decorate: member_nodes::Decorate = Box::new(move |user| {
        let models = crate::ui::name::Models {
            names: &names,
            hidden: &hidden,
        };
        let guild = crate::hooks::open_server::current();
        let marks = crate::ui::name::style(
            models,
            on,
            phoecord_plugins::names::Place::MemberList,
            guild,
            user,
        )
        .icons;
        let indicators = if platforms {
            crate::hooks::member_row::presence(user)
        } else {
            Vec::new()
        };
        member_nodes::pieces(&marks, &indicators)
    });
    let at = |rva: usize| base + rva;
    let fns = member_nodes::NodeFns {
        child_node: at(nodes.child_node),
        node_new: at(nodes.node_new),
        text_color: at(nodes.text_color),
        push_text: at(nodes.push_text),
    };
    let sites: Vec<usize> = nodes.sites.iter().copied().map(at).collect();
    let adds: Vec<usize> = nodes.adds.iter().copied().map(at).collect();
    let hook_log: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
    // SAFETY: every address is from `phoecord-sigs`' member row and message header locators on
    // this image: the name builder and its `call rel32`s, the `call rel32`s adding its node, and
    // the client's node functions.
    let done = unsafe {
        member_nodes::prepare(
            at(nodes.builder),
            nodes.stack_args,
            &sites,
            &adds,
            fns,
            decorate,
            explain,
            hook_log,
        )
    };
    match done {
        Ok(n) => log.log(&format!(
            "member nodes: on ({n} calls; crown: {}, timeouts: {}, platforms: {platforms})",
            on.force_owner_crown, on.show_hidden_things
        )),
        Err(e) => log.log(&format!("member nodes: off ({e})")),
    }
}

#[cfg(target_arch = "x86_64")]
fn name_icons_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::name_icons;
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    // Where the row builder is found, the client draws its own crown and none is pinned.
    let crown = config.is_enabled("force_owner_crown") && !owner_crown_hook(scan, base, log);
    let on = crate::ui::name::On {
        show_me_your_name: config.is_enabled("show_me_your_name"),
        force_owner_crown: crown,
        // ShowHiddenThings' timeout mark (P.3).
        show_hidden_things: config.is_enabled("show_hidden_things"),
    };
    // BetterActivities' activity icons (P.70), with `memberList` on.
    let table = config.plugins.get("better_activities");
    let flag = |key: &str| {
        table
            .and_then(|t| t.get(key))
            .and_then(|v| v.as_bool())
            .unwrap_or(true)
    };
    let activities = (config.is_enabled("better_activities") && flag("memberList")).then(|| {
        let size = table
            .and_then(|t| t.get("iconSize"))
            .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|i| i as f64)));
        name_icons::ActivityRow {
            model: phoecord_plugins::better_activities::shared_activities(),
            options: phoecord_plugins::better_activities::IconOptions {
                special_first: flag("specialFirst"),
                render_gifs: flag("renderGifs"),
            },
            size: name_icons::icon_size(size),
        }
    });
    if !on.force_owner_crown && !on.show_hidden_things && activities.is_none() {
        return;
    }
    let found = match scan.element_builders() {
        Ok(found) => found,
        Err(e) => return log.log(&format!("names: member list off ({e})")),
    };
    let text = match scan.element_text() {
        Ok(text) => text,
        Err(e) => return log.log(&format!("names: member list off ({e})")),
    };
    let styling = match scan
        .element_styling()
        .and_then(|styling| Ok((styling, scan.element_layout()?)))
    {
        Ok((styling, _)) => styling,
        Err(e) => return log.log(&format!("names: member list off, no style ({e})")),
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let mut builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
        .with_styling(crate::hooks::element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
    };
    if activities.is_some() {
        // BetterActivities' pictures are the client's image element.
        match located_images(scan, base) {
            Ok(images) => builders = builders.with_images(images),
            Err(e) => log.log(&format!("names: activity pictures off, glyphs only ({e})")),
        }
    }
    log.log(&format!(
        "names: member list marks on (crown: {}, timeouts: {}, activities: {})",
        on.force_owner_crown,
        on.show_hidden_things,
        activities.is_some()
    ));
    // SAFETY: the builders are the client's own, and `add` puts the hook on `MemberRowView`'s
    // render only.
    unsafe {
        name_icons::add(
            hooks,
            crate::hooks::detour::ProcessMemory,
            builders,
            phoecord_plugins::names::shared_names(),
            phoecord_plugins::show_hidden_things::shared_hidden(),
            on,
            activities,
        );
    }
}

/// UserVoiceShow's speaker icon in the member list (2.4.27) and the DM list (P.82), registered when `user_voice_show` is on at start and the element functions (with their layout, to pin) are found.
#[cfg(target_arch = "x86_64")]
fn voice_row_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::voice_row;
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !config.is_enabled("user_voice_show")
        || !plugin_flag(&config, "user_voice_show", "showInMemberList", true)
    {
        return;
    }
    let found = match scan.element_builders() {
        Ok(found) => found,
        Err(e) => return log.log(&format!("voice icon: member list off ({e})")),
    };
    let text = match scan.element_text() {
        Ok(text) => text,
        Err(e) => return log.log(&format!("voice icon: member list off ({e})")),
    };
    let styling = match scan
        .element_styling()
        .and_then(|styling| Ok((styling, scan.element_layout()?)))
    {
        Ok((styling, _)) => styling,
        Err(e) => return log.log(&format!("voice icon: member list off, no style ({e})")),
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
        .with_styling(crate::hooks::element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
    };
    log.log("voice icon: speaker in the member list on");
    // SAFETY: the builders are the client's own, and `add` puts the hook on `MemberRowView`'s
    // render only.
    unsafe {
        voice_row::add(
            hooks,
            crate::hooks::detour::ProcessMemory,
            builders,
            Box::new({
                let voice = phoecord_plugins::user_voice_show::shared_voice();
                move |user| voice.icon_of(user)
            }),
        );
    }
    log.log("voice icon: speaker in the DM list on");
    // SAFETY: the builders are the client's own, and `add` puts the hook on `DmRowView`'s render
    // only.
    unsafe {
        crate::hooks::voice_dm::add(
            hooks,
            crate::hooks::detour::ProcessMemory,
            builders,
            Box::new({
                let voice = phoecord_plugins::user_voice_show::shared_voice();
                move |channel| voice.dm_icon(channel)
            }),
        );
    }
}

/// Which list plugins (2.3.19) are on at start.
#[cfg(target_arch = "x86_64")]
fn lists_on() -> crate::ui::lists::On {
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    crate::ui::lists::On {
        pin_dms: config.is_enabled("pin_dms"),
        better_folders: config.is_enabled("better_folders"),
    }
}

/// PinDMs' saved pins, read when the list hooks go in (2.4.25): in an in-process launch `READY`
/// goes past before the plugin sees any event, so without this the pinned DMs would move up only
/// after the first menu click. The plugin's own first read is then skipped.
#[cfg(target_arch = "x86_64")]
fn seed_pins(log: &Logger) {
    use phoecord_plugins::pin_dms::{
        KV_CATEGORIES, KV_PINNED, PLUGIN_ID, SETTING_PINNED, shared_pins,
    };
    use phoecord_transport::config::{Config, Paths};
    let paths = Paths::resolve();
    let mut store = phoecord_transport::host::KvStore::new(paths.data.join("plugins"));
    let categories = store.get(PLUGIN_ID, KV_CATEGORIES);
    let kv = store.get(PLUGIN_ID, KV_PINNED);
    let setting = Config::load(&paths.config).ok().and_then(|cfg| {
        let v = cfg.plugins.get(PLUGIN_ID)?.get(SETTING_PINNED)?;
        Some(phoecord_core::Val::from_json(serde_json::to_value(v).ok()?))
    });
    let pins = shared_pins();
    if pins.load_saved(categories, kv, setting) {
        log.log(&format!(
            "pin_dms: {} saved pin(s) read in {} categor(y/ies)",
            pins.pinned().len(),
            pins.categories().len()
        ));
    }
}

/// Re-reads PinDMs' categories every second (every 100 ms for a few seconds after a click on a
/// dialog or a header, [`crate::hooks::lists::expect_change`]): through the proxy the menu's clicks and the
/// category dialog are handled in the proxy's process, which writes the store this process's
/// list hooks read.
#[cfg(target_arch = "x86_64")]
fn watch_pins() {
    use phoecord_plugins::pin_dms::{KV_CATEGORIES, KV_PINNED, PLUGIN_ID, shared_pins};
    use phoecord_transport::config::Paths;
    let dir = Paths::resolve().data.join("plugins");
    let _ = std::thread::Builder::new()
        .name("phoecord-pins".into())
        .spawn(move || {
            loop {
                std::thread::sleep(crate::hooks::lists::read_every());
                let mut store = phoecord_transport::host::KvStore::new(dir.clone());
                shared_pins().refresh(
                    store.get(PLUGIN_ID, KV_CATEGORIES),
                    store.get(PLUGIN_ID, KV_PINNED),
                );
                shared_pins().refresh_dms(store.get(PLUGIN_ID, phoecord_plugins::pin_dms::KV_DMS));
            }
        });
}

/// How often MutualGroupDMs' list is read from the proxy's store.
#[cfg(target_arch = "x86_64")]
const GROUPS_EVERY: std::time::Duration = std::time::Duration::from_secs(2);

/// Re-reads MutualGroupDMs' group list (P.2): on the proxy transport the proxy's copy of the
/// plugin fetches it (`GET /users/@me/channels`, since Phoenix's `READY` names no DM) and writes
/// the store; this process's observer has no network, so the profile's model is filled from
/// there. Says once when the first list arrives (a count only).
#[cfg(target_arch = "x86_64")]
fn watch_groups(log: &Logger) {
    use phoecord_plugins::mutual_group_dms::{KV_GROUPS, PLUGIN_ID, shared_groups};
    use phoecord_transport::config::Paths;
    let dir = Paths::resolve().data.join("plugins");
    let spawned = std::thread::Builder::new()
        .name("phoecord-groups".into())
        .spawn(move || {
            let log = Logger::from_env();
            let mut said = false;
            loop {
                let mut store = phoecord_transport::host::KvStore::new(dir.clone());
                let saved = store.get(PLUGIN_ID, KV_GROUPS);
                let count = saved.as_ref().map(|v| v.as_list().len());
                if shared_groups().load_saved(saved) && !said {
                    said = true;
                    log.log(&format!(
                        "mutual_group_dms: {} group DM(s) read from the proxy's store",
                        count.unwrap_or(0)
                    ));
                }
                std::thread::sleep(GROUPS_EVERY);
            }
        });
    if let Err(e) = spawned {
        log.log(&format!(
            "mutual_group_dms: no thread to read the group list ({e})"
        ));
    }
}

/// Whether PinDMs draws its categories' headers in the DM list (its `categoryHeaders`, on unless
/// set off), read at start.
#[cfg(target_arch = "x86_64")]
fn pin_headers_on() -> bool {
    use phoecord_plugins::pin_dms::{PLUGIN_ID, SETTING_HEADERS};
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    config
        .plugins
        .get(PLUGIN_ID)
        .and_then(|t| t.get(SETTING_HEADERS))
        .and_then(|v| v.as_bool())
        .unwrap_or(true)
}

/// PinDMs' pin on a DM row (2.3.19), or its category sections: a header above each category's
/// first DM and the DMs of a collapsed one left out. Registered only when `pin_dms` is on at
/// start and the element functions (with their layout, to pin) are found; the headers' clicks
/// need the click functions, without which they are drawn without them.
#[cfg(target_arch = "x86_64")]
fn dm_pin_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    let on = lists_on();
    if !on.pin_dms {
        return;
    }
    let found = match scan.element_builders() {
        Ok(found) => found,
        Err(e) => return log.log(&format!("pin_dms: pin on DM rows off ({e})")),
    };
    let text = match scan.element_text() {
        Ok(text) => text,
        Err(e) => return log.log(&format!("pin_dms: pin on DM rows off ({e})")),
    };
    let styling = match scan
        .element_styling()
        .and_then(|styling| Ok((styling, scan.element_layout()?)))
    {
        Ok((styling, _)) => styling,
        Err(e) => return log.log(&format!("pin_dms: pin on DM rows off, no style ({e})")),
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
        .with_styling(crate::hooks::element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
    };
    let headers = pin_headers_on();
    let mut builders = builders;
    if headers {
        match scan.element_clicks() {
            Ok(clicks) => {
                // SAFETY: each address is the unique match of that function's locator in this
                // image.
                builders = builders.with_clicks(unsafe {
                    crate::hooks::click::Clicks::at(
                        base + clicks.target.interactivity_rva as usize,
                        base + clicks.target.alloc_rva as usize,
                    )
                });
                let routed = crate::hooks::lists::route_headers(
                    phoecord_plugins::pin_dms::shared_pins(),
                    |entry, channel| {
                        let click = phoecord_transport::menu::MenuClick::User {
                            user_id: 0,
                            guild_id: None,
                            channel_id: Some(channel),
                        };
                        let _ = std::thread::Builder::new()
                            .name("phoecord-pin-header".into())
                            .spawn(move || {
                                use crate::hooks::context_menu::MenuSink;
                                LazyMenu.click(phoecord_plugins::pin_dms::PLUGIN_ID, entry, click);
                            });
                    },
                );
                if !routed {
                    log.log("pin_dms: category headers without clicks (not routed)");
                }
            }
            Err(e) => log.log(&format!("pin_dms: category headers without clicks ({e})")),
        }
        log.log("pin_dms: category headers on DM rows on");
    } else {
        log.log("pin_dms: pin on DM rows on");
    }
    // SAFETY: the builders are the client's own, and `add` puts the hook on `DmRowView`'s render
    // only.
    unsafe {
        crate::hooks::lists::add(
            hooks,
            crate::hooks::detour::ProcessMemory,
            builders,
            phoecord_plugins::pin_dms::shared_pins(),
            on,
            headers,
        );
    }
}

/// The DM list's and the rail's order (2.3.19), for PinDMs and BetterFolders when on at start.
/// Each list is its own: a locator that misses turns off only that list. Returns whether one is
/// installed.
fn install_list_order(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        use crate::hooks::lists::{
            early_dm, early_rail, early_status, enable, prepare_dm_order, prepare_rail_order,
            same_as_placed,
        };
        use crate::ui::lists::On;
        if let Some(status) = early_status() {
            log.log(status);
        }
        let on = lists_on();
        if !on.pin_dms && !on.better_folders {
            return false;
        }
        if on.pin_dms {
            seed_pins(log);
        }
        let scan = crate::hooks::found::Scan {
            sigs,
            text,
            text_rva: v.text_rva,
            image_len: image_len(),
            structural: structural(),
            build: v.file_version.as_deref().unwrap_or(""),
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let Ok(mut set) = crate::hook::global().lock() else {
            log.log("lists: order off (hook set poisoned)");
            return false;
        };
        // Each list: its early detour when this build's table has the signature it was placed
        // by, else a detour placed now.
        let mut placed_now = false;
        let mut dm = false;
        if on.pin_dms {
            if early_dm() {
                dm = same_as_placed(sigs, structural(), crate::found::DM_LIST_IDS);
                if !dm {
                    log.log("pin_dms: DM order off (placed early by another build's signature)");
                }
            } else {
                match scan.dm_list_ids() {
                    // SAFETY: the target is the unique match of its locator in this image.
                    Ok(found) => {
                        match unsafe { prepare_dm_order(&mut set, base + found.rva as usize) } {
                            Ok(()) => (dm, placed_now) = (true, true),
                            Err(e) => log.log(&format!("pin_dms: DM order off ({e})")),
                        }
                    }
                    Err(e) => log.log(&format!("pin_dms: DM order off ({e})")),
                }
            }
        }
        let mut rail = false;
        if on.better_folders {
            if early_rail() {
                rail = same_as_placed(sigs, structural(), crate::found::RAIL_ITEMS_CLONE);
                if !rail {
                    log.log("better_folders: rail order off (placed early by another build's signature)");
                }
            } else {
                match scan.rail_items_clone() {
                    // SAFETY: the target is the unique match of its locator in this image.
                    Ok(found) => {
                        match unsafe { prepare_rail_order(&mut set, base + found.rva as usize) } {
                            Ok(()) => (rail, placed_now) = (true, true),
                            Err(e) => log.log(&format!("better_folders: rail order off ({e})")),
                        }
                    }
                    Err(e) => log.log(&format!("better_folders: rail order off ({e})")),
                }
            }
        }
        if placed_now && let Err(e) = set.install_all() {
            log.log(&format!("lists: order not installed ({e})"));
            return false;
        }
        // Exactly these: an early detour whose signature is not this build's is turned off.
        enable(On {
            pin_dms: dm,
            better_folders: rail,
        });
        if !dm && !rail {
            return false;
        }
        let mut names = Vec::new();
        if dm {
            names.push("DM list");
        }
        if rail {
            names.push(if early_rail() {
                "rail, from the first frame"
            } else {
                "rail, from its next change"
            });
        }
        if dm {
            watch_pins();
        }
        log.log(&format!("lists: order on ({})", names.join(", ")));
        true
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (log, sigs, text, v);
        false
    }
}

/// TypingTweaks' typing line (2.3.15): registered only when `typing_tweaks` is on at start and
/// the element functions (with their layout, to hide the client's line) and the text function are
/// found. The avatars need the image functions too.
#[cfg(target_arch = "x86_64")]
fn typing_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::typing;
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !config.is_enabled("typing_tweaks") {
        log.log(
            "typing line: off, TypingTweaks is not switched on in config.toml (Plugins page, then restart Discord)",
        );
        return;
    }
    let found = match scan.element_builders() {
        Ok(found) => found,
        Err(e) => return log.log(&format!("typing line: off ({e})")),
    };
    let text = match scan.element_text() {
        Ok(text) => text,
        Err(e) => return log.log(&format!("typing line: off ({e})")),
    };
    let styling = match scan
        .element_styling()
        .and_then(|styling| Ok((styling, scan.element_layout()?)))
    {
        Ok((styling, _)) => styling,
        Err(e) => return log.log(&format!("typing line: off, no style ({e})")),
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let mut builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
        .with_styling(crate::hooks::element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
    };
    let images = match located_images(scan, base) {
        Ok(images) => {
            builders = builders.with_images(images);
            true
        }
        Err(e) => {
            log.log(&format!("typing line: no avatars ({e})"));
            false
        }
    };
    log.log(&format!(
        "typing line: TypingTweaks on (typing view shift {:#x}, avatars {})",
        crate::hooks::view_layout::current().typing_shift,
        if images { "on" } else { "off" }
    ));
    // SAFETY: the builders are the client's own, and `add` puts the hook on `TypingIndicator`'s
    // render only.
    unsafe {
        typing::add(
            hooks,
            crate::hooks::detour::ProcessMemory,
            builders,
            images,
            typing::plugin_line,
        );
    }
}

/// TypingIndicator's dots and avatars on the channel rows (P.80): registered only when
/// `typing_indicator` is on at start and the element functions (with their layout, to pin) and
/// the frame functions (to redraw rows as typing starts and stops) are found. The avatars need
/// the image functions too. The open channel comes from `shortcut_surface`'s tracker.
#[cfg(target_arch = "x86_64")]
fn typing_row_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::{frames, typing, typing_row};
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !config.is_enabled("typing_indicator") {
        return;
    }
    let found = match scan.element_builders() {
        Ok(found) => found,
        Err(e) => return log.log(&format!("typing rows: off ({e})")),
    };
    let styling = match scan
        .element_styling()
        .and_then(|styling| Ok((styling, scan.element_layout()?)))
    {
        Ok((styling, _)) => styling,
        Err(e) => return log.log(&format!("typing rows: off, no style ({e})")),
    };
    let requests = match scan.frame_requests() {
        Ok(found) => found,
        Err(e) => return log.log(&format!("typing rows: off, no frames ({e})")),
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let mut builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_styling(crate::hooks::element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
    };
    let images = match located_images(scan, base) {
        Ok(images) => {
            builders = builders.with_images(images);
            true
        }
        Err(e) => {
            log.log(&format!("typing rows: no avatars ({e})"));
            false
        }
    };
    // SAFETY: each address is the unique match of that function's locator in this image.
    let frames = unsafe {
        frames::Frames::at(
            base + requests.rva as usize,
            base + requests.target.notify_rva as usize,
            requests.target.callbacks,
        )
    };
    frames::set_ticker(frames, typing_row::TICK, typing_row::tick);
    let rows = phoecord_plugins::typing_indicator::shared_rows();
    // Switched off mid-run: the plugin no longer hears messages, so nothing is shown.
    let enabled = || {
        crate::start::engine()
            .map(|e| e.cfg().is_enabled("typing_indicator"))
            .unwrap_or(true)
    };
    log.log("typing rows: TypingIndicator on");
    // SAFETY: the builders are the client's own, and `add` puts the hook on `ChannelRowView`'s
    // render only.
    unsafe {
        typing_row::add(
            hooks,
            crate::hooks::detour::ProcessMemory,
            builders,
            images,
            Box::new(move |channel| {
                if !enabled() {
                    return None;
                }
                rows.indicator(channel, typing::shown_channel())
            }),
        );
    }
}

/// Plugin keys in the chat (2.3.15): the channel tracker on the typing indicator and the key hook,
/// installed from the first draw of the chat input. Always registered: a key no running plugin
/// declares is never taken.
#[cfg(target_arch = "x86_64")]
fn shortcut_surface(hooks: &mut crate::hooks::view_wrap::ViewHooks, log: &Logger) {
    use crate::hooks::{shortcut, typing};
    {
        use phoecord_transport::config::{Config, Paths};
        let config = Config::load(&Paths::resolve().config).unwrap_or_default();
        if config.is_enabled("no_f1") {
            shortcut::take_f1(true);
            log.log("no_f1: F1 is taken once a channel was shown");
        }
    }
    typing::track(hooks, crate::hooks::detour::ProcessMemory);
    let keys = shortcut::Shortcuts::new(std::sync::Arc::new(LazyMenu), typing::shown_channel);
    if !keys.start() {
        return log.log("shortcuts: off, no thread for the keys");
    }
    restart_key(log);
    shortcut::add(hooks, keys, |line: &str| Logger::from_env().log(line));
}

/// Ctrl+R restarts Phoenix through PhoeCord, the way "Restart now" in PhoeCord's settings does:
/// Phoenix 2.0.101321's own Ctrl+R (`nav::Restart`) did nothing live. Only in a client a
/// `phoecord launch` started and said where it is, else the key stays the client's.
#[cfg(target_arch = "x86_64")]
fn restart_key(log: &Logger) {
    use crate::ui::system::{Desktop, RestartError, System};
    let launched = std::env::var_os(crate::choice::ENV_LAUNCHER)
        .map(std::path::PathBuf::from)
        .is_some_and(|p| p.is_file());
    if !launched {
        return log.log("shortcuts: Ctrl+R stays the client's (not started by phoecord launch)");
    }
    crate::hooks::shortcut::on_restart(|| {
        let log = Logger::from_env();
        log.log("shortcuts: Ctrl+R, restarting Phoenix through PhoeCord");
        match Desktop.restart_client() {
            Ok(()) => {}
            Err(RestartError::NoLauncher) => log.log("shortcuts: Ctrl+R: the launcher is gone"),
            Err(RestartError::Failed(e)) => {
                log.log(&format!(
                    "shortcuts: Ctrl+R: the launcher did not start: {e}"
                ));
            }
        }
    });
    log.log("shortcuts: Ctrl+R restarts Phoenix through PhoeCord");
}

/// ImageZoom on the client's media viewer (2.3.18): registered on `Viewer`'s render only when
/// `image_zoom` is on at start, the build is checked and its viewer layout has something the
/// callback may do (`hooks::image_zoom::wanted`: the zoom write, confirmed on 0.1.0.2498 by probe
/// v7). The message menu's zoom window stays the plugin's other way in, on every build.
#[cfg(target_arch = "x86_64")]
fn image_zoom_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    v: &version::ClientVersion,
    log: &Logger,
) {
    use crate::hooks::image_zoom;
    use crate::ui::image_zoom::Settings;
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    let Some(settings) = Settings::from_config(&config) else {
        return;
    };
    if let Err(e) = build_checked(v) {
        return log.log(&format!("image zoom: viewer off ({e})"));
    }
    let Some(layout) = image_zoom::for_build(v.file_version.as_deref()) else {
        return log.log("image zoom: viewer off (no viewer layout for this build, 2.5.1)");
    };
    if !image_zoom::wanted(&layout) {
        return log.log("image zoom: viewer off (the zoom write is not confirmed for this build)");
    }
    let out: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
    hooks.add(
        crate::found::View::MediaViewer,
        image_zoom::ViewerZoom::new(crate::hooks::detour::ProcessMemory, layout, settings, out),
    );
    log.log("image zoom: on the media viewer");
}

/// The built-in plugins whose member list marks need the server that is open.
#[cfg(target_arch = "x86_64")]
const OPEN_SERVER_PLUGINS: &[&str] = &["force_owner_crown", "show_hidden_things"];

/// Where the server list keeps the server that is open, when a plugin that marks the member list
/// is on at start and the structural locator found it; the reader is configured with it. `None`
/// (and the marks that need a server stay hidden) otherwise.
#[cfg(target_arch = "x86_64")]
fn open_server_target(log: &Logger) -> Option<phoecord_sigs::targets::OpenServer> {
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    if !OPEN_SERVER_PLUGINS.iter().any(|id| config.is_enabled(id)) {
        return None;
    }
    if crate::hooks::skip::skipped("open_server") {
        log.log("open server: off (skipped); the member list's crown and timeouts are hidden");
        return None;
    }
    match structural().map(|s| &s.targets.open_server) {
        Some(Ok(target)) => {
            let out: crate::hooks::guard::LogFn =
                std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
            crate::hooks::open_server::configure(target.field, out);
            Some(*target)
        }
        Some(Err(e)) => {
            log.log(&format!(
                "open server: off ({e}); the member list's crown and timeouts are hidden"
            ));
            None
        }
        None => {
            log.log(
                "open server: off (no structural locators); the member list's crown and timeouts \
                 are hidden",
            );
            None
        }
    }
}

/// The reader of the server that is open: the server list's own detour on its entry function
/// reads it when the buttons under Home wrap it (`rail_on`), else a detour of its own is prepared
/// in `set` on the same function.
#[cfg(target_arch = "x86_64")]
fn open_server_surface(
    set: &mut crate::hook::HookSet,
    base: usize,
    target: phoecord_sigs::targets::OpenServer,
    rail_on: bool,
    log: &Logger,
) {
    if rail_on {
        crate::hooks::open_server::watched();
        log.log(&format!(
            "open server: read by the server list's entries (Rail +{:#x})",
            target.field
        ));
        return;
    }
    // SAFETY: `target.item` is the structural locator's match for the server list's entry
    // function in this image, and the server list's own detours are not prepared (`rail_on`).
    match unsafe { crate::hooks::open_server::prepare(set, base + target.item) } {
        Ok(()) => log.log(&format!(
            "open server: on (the server list's entries, Rail +{:#x})",
            target.field
        )),
        Err(e) => log.log(&format!(
            "open server: off ({e}); the member list's crown and timeouts are hidden"
        )),
    }
}

/// The built-in plugins that put a button under Home in the server list (`MenuKind::ServerList`,
/// 2.4.24): the rail is wrapped only while one is on at start.
#[cfg(target_arch = "x86_64")]
const RAIL_PLUGINS: &[&str] = &[
    "custom_rpc",
    "read_all_notifications_button",
    "server_list_indicators",
];

/// Whether a plugin that wants buttons in the server list is on at start.
#[cfg(target_arch = "x86_64")]
fn rail_wanted() -> bool {
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    RAIL_PLUGINS.iter().any(|id| config.is_enabled(id))
}

/// The plugin buttons under Home in the server list (2.4.24): the two detours of
/// [`crate::hooks::server_list`], prepared in `set` (installed with the view wraps). Needs the
/// rail's functions, the element functions (with their layout, to style) and the click functions.
/// Returns whether it is prepared.
#[cfg(target_arch = "x86_64")]
fn rail_surface(
    set: &mut crate::hook::HookSet,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) -> bool {
    use crate::hooks::server_list;
    let rail = match structural().map(|s| &s.targets.rail) {
        Some(Ok(rail)) => *rail,
        Some(Err(e)) => {
            log.log(&format!("server list: off ({e})"));
            return false;
        }
        None => {
            log.log("server list: off (no structural locators)");
            return false;
        }
    };
    let found = match scan.element_builders() {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("server list: off ({e})"));
            return false;
        }
    };
    let (text, styling, clicks) = match (
        scan.element_text(),
        scan.element_styling()
            .and_then(|styling| Ok((styling, scan.element_layout()?))),
        scan.element_clicks(),
    ) {
        (Ok(text), Ok((styling, _)), Ok(clicks)) => (text, styling, clicks),
        (a, b, c) => {
            let why = a
                .err()
                .or(b.err())
                .or(c.err())
                .map_or_else(String::new, |e| e.to_string());
            log.log(&format!("server list: off ({why})"));
            return false;
        }
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
        .with_styling(crate::hooks::element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
        .with_clicks(crate::hooks::click::Clicks::at(
            base + clicks.target.interactivity_rva as usize,
            base + clicks.target.alloc_rva as usize,
        ))
    };
    // SAFETY: as above.
    let frames = scan.frame_requests().ok().map(|found| unsafe {
        crate::hooks::frames::Frames::at(
            base + found.rva as usize,
            base + found.target.notify_rva as usize,
            found.target.callbacks,
        )
    });
    // ServerListIndicators' button shows its counts instead of its label.
    let counts = phoecord_plugins::server_list_indicators::shared_text();
    let texts: server_list::Texts = Box::new(move |plugin, entry| {
        (plugin == "server_list_indicators"
            && entry == phoecord_plugins::server_list_indicators::BUTTON)
            .then(|| counts.lock().map(|t| t.clone()).unwrap_or_default())
    });
    let buttons = server_list::RailButtons::with_texts(Some(std::sync::Arc::new(LazyMenu)), texts);
    if !buttons.route() {
        log.log("server list: off, clicks not routed");
        return false;
    }
    if !buttons.start() {
        log.log("server list: no thread for the buttons");
        return false;
    }
    let state = server_list::ListState {
        field: rail.field,
        borrow: rail.borrow,
        remeasure: base + rail.remeasure,
    };
    // SAFETY: each address is the structural locator's match for that function in this image.
    let prepared = unsafe {
        server_list::prepare(
            set,
            base + rail.item,
            base + rail.render,
            crate::hooks::detour::ProcessMemory,
            builders,
            buttons,
            state,
            frames,
        )
    };
    match prepared {
        Ok(()) => true,
        Err(e) => {
            log.log(&format!("server list: off ({e})"));
            false
        }
    }
}

/// The chat bar (2.4.11, 2.3.15): Translate's button when `translate` is on at start, and the
/// buttons plugins declare in `MenuKind::ChatBar`; registered when the element functions (with
/// their layout, to pin and colour) and the click functions are found.
#[cfg(target_arch = "x86_64")]
fn chat_bar_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
) {
    use crate::hooks::chat_bar;
    use phoecord_transport::config::{Config, Paths};
    let config = Config::load(&Paths::resolve().config).unwrap_or_default();
    let found = match scan.element_builders() {
        Ok(found) => found,
        Err(e) => return log.log(&format!("chat bar: off ({e})")),
    };
    let text = match scan.element_text() {
        Ok(text) => text,
        Err(e) => return log.log(&format!("chat bar: off ({e})")),
    };
    let styling = match scan
        .element_styling()
        .and_then(|styling| Ok((styling, scan.element_layout()?)))
    {
        Ok((styling, _)) => styling,
        Err(e) => return log.log(&format!("chat bar: off, no style ({e})")),
    };
    let clicks = match scan.element_clicks() {
        Ok(clicks) => clicks,
        Err(e) => return log.log(&format!("chat bar: off, no clicks ({e})")),
    };
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // style's layout was located in it.
    let builders = unsafe {
        crate::hooks::element::Builders::at(
            base + found.rva as usize,
            base + found.target.push_child_rva as usize,
            base + found.target.into_any_rva as usize,
        )
        .with_text(base + text.rva as usize)
        .with_styling(crate::hooks::element::Styling::at(
            base + styling.rva as usize,
            base + styling.target.interactivity_rva as usize,
            base + styling.target.default_style_rva as usize,
            base + styling.target.alloc_rva as usize,
        ))
        .with_layout()
        .with_clicks(crate::hooks::click::Clicks::at(
            base + clicks.target.interactivity_rva as usize,
            base + clicks.target.alloc_rva as usize,
        ))
    };
    // The silent toggle's bell is the client's own icon; without it the button keeps its text.
    let builders = match located_icons(base) {
        Ok(icons) => builders.with_icons(icons),
        Err(e) => {
            log.log(&format!("chat bar: no icons ({e})"));
            builders
        }
    };
    let translations = phoecord_plugins::translate::shared_translations();
    let shown = translations.clone();
    let translate = config.is_enabled("translate").then(|| chat_bar::Translate {
        on: Box::new(move || translations.auto_translate()),
        flip: Box::new(move |on| {
            shown.expect_auto_translate(on);
            // The plugin keeps the switch in its kv store: never on the UI thread.
            std::thread::spawn(|| {
                if let Some(transport) = crate::start::running() {
                    let click = phoecord_transport::menu::MenuClick::Channel {
                        channel_id: 0,
                        guild_id: None,
                    };
                    if let Err(e) = transport.menu_action(
                        "translate",
                        phoecord_plugins::translate::MENU_AUTO_TRANSLATE,
                        click,
                    ) {
                        Logger::from_env().log(&format!("chat bar: auto-translate: {e}"));
                    }
                }
            });
        }),
    });
    let with_translate = translate.is_some();
    // The states the loader can read: the built-in plugins' own, in this process.
    let silent = phoecord_plugins::silent_message_toggle::shared_armed();
    let spoiler = phoecord_plugins::spoiler_mode::shared_armed();
    let deafen = phoecord_plugins::fake_deafen::shared_on();
    // `showButton = false` hides FakeDeafen's button, as in the userplugin.
    let deafen_hidden = config
        .plugins
        .get("fake_deafen")
        .and_then(|t| t.get("showButton"))
        .and_then(toml::Value::as_bool)
        == Some(false);
    let states: chat_bar::States = Box::new(move |plugin, entry| {
        let on =
            |flag: &std::sync::atomic::AtomicBool| flag.load(std::sync::atomic::Ordering::Relaxed);
        match (plugin, entry) {
            ("silent_message_toggle", phoecord_plugins::silent_message_toggle::BUTTON) => {
                Some(on(&silent))
            }
            ("spoiler_mode", phoecord_plugins::spoiler_mode::BUTTON) => Some(on(&spoiler)),
            ("fake_deafen", phoecord_plugins::fake_deafen::BUTTON) => Some(on(&deafen)),
            _ => None,
        }
    });
    // QuickReply's button shows the message picked ("↩ name") and is hidden while none is.
    let reply = phoecord_plugins::quick_reply::shared_reply();
    let texts: chat_bar::Texts = Box::new(move |plugin, entry| {
        if deafen_hidden && plugin == "fake_deafen" {
            return Some(None);
        }
        (plugin == "quick_reply" && entry == phoecord_plugins::quick_reply::CANCEL)
            .then(|| reply.label())
    });
    let bar = chat_bar::ChatBar::with_texts(
        translate,
        Some(std::sync::Arc::new(LazyMenu)),
        states,
        texts,
    );
    // What "Manage plugin UI elements" switched off.
    let marks = crate::ui::plugin_marks::Marks::load(&crate::ui::plugin_marks::path(
        &Paths::resolve().data,
    ));
    crate::ui::chat_buttons::hide(marks.hidden_buttons);
    if !bar.route() {
        return log.log("chat bar: off, clicks not routed");
    }
    if !bar.start() {
        log.log("chat bar: no thread for the plugin buttons; Translate's button only");
    }
    let lang = crate::ui::settings::language(&config);
    let strings = phoecord_i18n::Localizer::new(&lang);
    let label = strings.t("phoenix-translate-button");
    let tips = [
        strings.t("phoenix-chatbar-silent-enable"),
        strings.t("phoenix-chatbar-silent-disable"),
    ];
    log.log(if with_translate {
        "chat bar: on (translate button, plugin buttons)"
    } else {
        "chat bar: on (plugin buttons)"
    });
    // SAFETY: the builders are the client's own, and `add` puts the hook on `ComposerView`'s
    // render only.
    unsafe {
        chat_bar::add(
            hooks,
            crate::hooks::detour::ProcessMemory,
            builders,
            bar,
            label,
            tips,
        );
    }
}

/// The settings of the 2.4.9 row: `[plugins.message_logger]`'s `deleteStyle`, `inlineEdits` and
/// `collapseDeleted` (Vencord's names and defaults), and the "Translate" button while Translate
/// is on.
#[cfg(target_arch = "x86_64")]
fn row_settings(config: &phoecord_transport::config::Config) -> crate::ui::row_ui::RowSettings {
    use crate::ui::row_ui::{DeleteStyle, RowSettings};
    let logger = config.plugins.get("message_logger");
    let flag = |key: &str, default: bool| {
        logger
            .and_then(|t| t.get(key))
            .and_then(|v| v.as_bool())
            .unwrap_or(default)
    };
    RowSettings {
        delete_style: logger
            .and_then(|t| t.get("deleteStyle"))
            .and_then(|v| v.as_str())
            .map_or(DeleteStyle::Text, DeleteStyle::parse),
        inline_edits: flag("inlineEdits", true),
        collapse_deleted: flag("collapseDeleted", false),
        translate_button: config.is_enabled("translate"),
    }
}

/// Whether the header marks are on at start: (UserVoiceShow's speaker, MessageLatency's clock).
#[cfg(target_arch = "x86_64")]
fn header_marks_on(config: &phoecord_transport::config::Config) -> (bool, bool) {
    (
        config.is_enabled("user_voice_show")
            && plugin_flag(config, "user_voice_show", "showInMessages", true),
        config.is_enabled("message_latency"),
    )
}

#[cfg(target_arch = "x86_64")]
fn plugin_flag(
    config: &phoecord_transport::config::Config,
    plugin: &str,
    key: &str,
    default: bool,
) -> bool {
    config
        .plugins
        .get(plugin)
        .and_then(|t| t.get(key))
        .and_then(|v| v.as_bool())
        .unwrap_or(default)
}

/// The 2.4.9 message row ([`crate::hooks::row_ui`]): the UI kit's accessories, its clicks when
/// the click functions are found, and motion when the frame functions are.
#[cfg(target_arch = "x86_64")]
#[allow(clippy::too_many_arguments)]
fn row_ui_surface(
    hooks: &mut crate::hooks::view_wrap::ViewHooks,
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
    log: &Logger,
    builders: crate::hooks::element::Builders,
    config: &phoecord_transport::config::Config,
    lang: &str,
    veil: bool,
) {
    use crate::hooks::{frames::Frames, message_row, row_ui};
    // SAFETY: the style's layout was located in this image.
    let mut builders = unsafe { builders.with_layout() };
    // FakeNitro's emoji and stickers (2.4.10); once the rows are on, the plugin hides the embeds
    // they would show twice.
    match located_images(scan, base) {
        Ok(images) => {
            builders = builders.with_images(images);
            ROW_IMAGES.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        Err(e) => log.log(&format!("message rows: no pictures ({e})")),
    }
    let builders = match scan.element_clicks() {
        // SAFETY: each address is the unique match of that function's locator in this image.
        Ok(clicks) => builders.with_clicks(unsafe {
            crate::hooks::click::Clicks::at(
                base + clicks.target.interactivity_rva as usize,
                base + clicks.target.alloc_rva as usize,
            )
        }),
        Err(e) => {
            log.log(&format!("message rows: no buttons ({e})"));
            builders
        }
    };
    let frames = match scan.frame_requests() {
        // SAFETY: each address is the unique match of that function's locator in this image.
        Ok(found) => Some(unsafe {
            Frames::at(
                base + found.rva as usize,
                base + found.target.notify_rva as usize,
                found.target.callbacks,
            )
        }),
        Err(e) => {
            log.log(&format!("message rows: no motion ({e})"));
            None
        }
    };
    let shared = row_ui::Shared::new(frames.is_some());
    if builders.clicks.is_some() {
        let clicks = row_ui::RowClicks::new(
            shared.clone(),
            |channel, message| {
                // The plugin fetches the message and the translation: never on the UI thread.
                std::thread::spawn(move || {
                    if let Some(transport) = crate::start::running() {
                        let click = phoecord_transport::menu::MenuClick::Message {
                            channel_id: channel,
                            message_id: message,
                        };
                        if let Err(e) = transport.menu_action("translate", "translate", click) {
                            Logger::from_env().log(&format!("message rows: translate: {e}"));
                        }
                    }
                });
            },
            |message| phoecord_plugins::translate::shared_translations().dismiss(message),
        )
        .with_rickroll(|channel, message| {
            // The plugin opens its window: never on the UI thread (P.8).
            std::thread::spawn(move || {
                if let Some(transport) = crate::start::running() {
                    let click = phoecord_transport::menu::MenuClick::Message {
                        channel_id: channel,
                        message_id: message,
                    };
                    let (plugin, entry) = (
                        phoecord_plugins::anti_rickroll::PLUGIN_ID,
                        phoecord_plugins::anti_rickroll::MENU_CHECK,
                    );
                    if let Err(e) = transport.menu_action(plugin, entry, click) {
                        Logger::from_env().log(&format!("message rows: rickroll: {e}"));
                    }
                }
            });
        });
        if !clicks.route() {
            log.log("message rows: clicks not routed");
        }
    }
    log.log(&format!(
        "message rows: UI kit (buttons {}, motion {})",
        if builders.clicks.is_some() {
            "on"
        } else {
            "off"
        },
        if frames.is_some() { "on" } else { "off" },
    ));
    // UserMessagesPronouns' pronouns after the name in the header (P.10) tell the header's
    // elements by their vtables, which are in the image.
    row_ui::set_image(base, image_len() as usize);
    ask_proxy_for_timeouts();
    // SAFETY: the builders and frames are the client's own, and `add` puts the hook on
    // `RowView`'s render only.
    unsafe {
        row_ui::add(
            hooks,
            crate::hooks::detour::ProcessMemory,
            builders,
            frames,
            phoecord_i18n::Localizer::new(lang),
            row_settings(config),
            row_ui::Plugins {
                voice: header_marks_on(config).0,
                latency: header_marks_on(config).1,
            },
            shared,
        );
        // Last, so the veil covers what the row put into it.
        if veil {
            message_row::add_veil(
                hooks,
                crate::hooks::detour::ProcessMemory,
                builders,
                message_row::blurred,
            );
        }
    }
}

/// The theme hook (2.3.1, from the client's start since 2.4.20): [`install_palette`] themes the
/// client with `theme.toml` next to `config.toml` (the file the themes picker writes, 2.3.22),
/// and a thread that reads the file again every `theme::POLL_INTERVAL`, so an edit or a
/// pick applies without a restart (an emptied or removed file gives the client its own colours
/// back). The detour goes on even when there is no `theme.toml` at start
/// ([`crate::theme::Theme::at_start`]): with nothing to paint a call costs one lock and one
/// check, and the very first pick then applies live too. A locator miss or a refused target
/// turns off only this hook. Not run on Phoenix yet (2.5.1); its first call logs the live tag and the first default
/// colours.
fn install_theme(log: &Logger) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use crate::hooks::theme::ID;
        use phoecord_transport::config::Paths;
        let paths = Paths::resolve();
        // The release has no `themes/` folder: the loader writes its own copies on a first run
        // (ruling, 2026-12-01).
        if let Err(e) = crate::ui::themes::seed(&paths.data.join("themes")) {
            log.log(&format!("{ID}: shipped themes not written ({e})"));
        }
        let path = crate::theme::user_theme_path(&paths.config);
        let mut theme = match crate::theme::Theme::at_start(&path) {
            Ok((theme, problems)) => {
                for p in problems {
                    log.log(&format!(
                        "{ID}: {}: {}: {}",
                        path.display(),
                        p.key,
                        p.reason
                    ));
                }
                theme
            }
            Err(e) => {
                log.log(&format!("{ID}: off ({}: {e})", path.display()));
                return false;
            }
        };
        theme.tint = client_tint(&paths.config, log);
        if !path.is_file() {
            log.log(&format!(
                "{ID}: no {} yet; the client keeps its own colours until a theme is picked",
                path.display()
            ));
        } else if theme.colors.is_empty() {
            log.log(&format!(
                "{ID}: {} sets no palette token yet; the client keeps its own colours",
                path.display()
            ));
        }
        // SAFETY: a null module name returns the host exe's base, mapped for `image_len()` bytes
        // for the life of the process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let len = image_len() as usize;
        if base == 0 || len == 0 {
            log.log(&format!("{ID}: off (cannot read the client image)"));
            return false;
        }
        // SAFETY: as above; the image is only read.
        let bytes = unsafe { std::slice::from_raw_parts(base as *const u8, len) };
        let image = match crate::pe::Pe::parse_mapped(bytes)
            .map_err(|e| e.to_string())
            .and_then(|pe| {
                crate::locators::Image::from_pe(&pe).ok_or_else(|| "no .text section".to_string())
            }) {
            Ok(image) => image,
            Err(e) => {
                log.log(&format!("{ID}: off ({e})"));
                return false;
            }
        };
        let palette = install_palette(log, &image, base, &theme);
        let remap = install_colour_remap(log, &image, base, &theme);
        apply_background(&theme, log);
        let background = BACKGROUND_ON.load(std::sync::atomic::Ordering::Relaxed);
        if palette || remap || background {
            watch_theme(path, paths.config.clone(), theme);
        }
        palette || remap
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = log;
        false
    }
}

/// The palette hook of [`install_theme`]: the theme from the client's start (2.4.20), a detour on
/// `App::set_global::<ManaTheme>` and a flush in the overlay render, found by the structural
/// locators; when they miss or their targets refuse, the palette accessor's detour of 2.3.1,
/// found by its AOB (0.1.0.2208 only).
#[cfg(all(windows, target_arch = "x86_64"))]
fn install_palette(
    log: &Logger,
    image: &crate::locators::Image<'_>,
    base: usize,
    theme: &crate::theme::Theme,
) -> bool {
    use crate::hooks::theme::ID;
    match structural().map(|s| &s.targets) {
        Some(t) => match &t.mana_theme {
            Ok(found) => {
                if install_mana_theme(log, base, found, &t.overlay_render, theme) {
                    return true;
                }
            }
            Err(e) => log.log(&format!("{ID}: structural locator missed ({e})")),
        },
        None => log.log(&format!("{ID}: no structural locators on this build")),
    }
    log.log(&format!("{ID}: falling back to the palette accessor"));
    if theme.tint.is_some() {
        log.log(&format!(
            "{}: off (the palette accessor does not recolour the client's own colours; the \
             structural theme hook does)",
            phoecord_plugins::client_theme::PLUGIN_ID
        ));
    }
    install_palette_accessor(log, image, base, theme)
}

/// The structural theme hook (2.4.20): see [`crate::hooks::mana_theme`].
#[cfg(all(windows, target_arch = "x86_64"))]
fn install_mana_theme(
    log: &Logger,
    base: usize,
    found: &phoecord_sigs::locate::mana_theme::ManaTheme,
    overlay: &phoecord_sigs::Found<phoecord_sigs::targets::OverlayRender>,
    theme: &crate::theme::Theme,
) -> bool {
    use crate::hooks::mana_theme::{ID, Shape, Targets, prepare};
    let abs = |rva: usize| base + rva;
    let overlay = match overlay {
        Ok(o) => Some((abs(o.render), o.args)),
        Err(e) => {
            log.log(&format!(
                "{ID}: no overlay render ({e}); a theme shows only once the client installs its \
                 own (a theme switch), and the live reload waits for one"
            ));
            None
        }
    };
    let targets = Targets {
        set_global: abs(found.set_global),
        global: abs(found.global),
        sync_theme: abs(found.sync_theme),
        sync_pool: abs(found.sync_pool),
        drop_in_place: abs(found.drop_in_place),
        get_mut: abs(found.get_mut),
        overlay,
    };
    let hook_log: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
    let installed = match crate::hook::global().lock() {
        // SAFETY: every address is what the structural locators found in this image, the shape
        // read from the same build; `prepare` checks the shape and tests `get_mut` first.
        Ok(mut set) => unsafe { prepare(&mut set, targets, Shape::of(found), theme, hook_log) }
            .and_then(|unknown| set.install_all().map(|()| unknown)),
        Err(_) => {
            log.log(&format!("{ID}: off (hook set poisoned)"));
            return false;
        }
    };
    match installed {
        Ok(unknown) => {
            log.log(&format!(
                "{ID}: \"{}\" on set_global {:#x} (size {:#x}, colours {:#x}), applied {}",
                theme.name,
                found.set_global,
                found.size,
                found.colors_size,
                if overlay.is_some() {
                    "at the next overlay render"
                } else {
                    "when the client installs its theme"
                }
            ));
            log_unknown_tokens(log, &unknown);
            true
        }
        Err(e) => {
            log.log(&format!("{ID}: structural hook not installed ({e})"));
            false
        }
    }
}

/// One line naming the theme's colours this build has no slot for (skipped, never guessed).
#[cfg(all(windows, target_arch = "x86_64"))]
fn log_unknown_tokens(log: &Logger, unknown: &[String]) {
    if !unknown.is_empty() {
        log.log(&format!(
            "{}: {} colour(s) this build has no token for, skipped: {}",
            crate::hooks::mana_theme::ID,
            unknown.len(),
            unknown.join(", ")
        ));
    }
}

/// The palette accessor's detour (2.3.1), the fallback of [`install_palette`].
#[cfg(all(windows, target_arch = "x86_64"))]
fn install_palette_accessor(
    log: &Logger,
    image: &crate::locators::Image<'_>,
    base: usize,
    theme: &crate::theme::Theme,
) -> bool {
    use crate::hooks::theme::{ID, prepare};
    let rva = match crate::locators::theme::find(image) {
        Ok(f) => f.value.accessor_rva,
        Err(e) => {
            log.log(&format!("{ID}: off ({e})"));
            return false;
        }
    };
    let hook_log: crate::hooks::guard::LogFn =
        std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
    let installed = match crate::hook::global().lock() {
        // SAFETY: the target is the unique match of the accessor's locator in this image.
        Ok(mut set) => unsafe { prepare(&mut set, base + rva as usize, theme, hook_log) }
            .and_then(|()| set.install_all()),
        Err(_) => {
            log.log(&format!("{ID}: off (hook set poisoned)"));
            return false;
        }
    };
    match installed {
        Ok(()) => {
            log.log(&format!("{ID}: \"{}\" on the palette accessor", theme.name));
            true
        }
        Err(e) => {
            log.log(&format!("{ID}: not installed ({e})"));
            false
        }
    }
}

/// The `[remap]` hook of [`install_theme`] (3.1.4): a detour on every copy of the client's colour
/// builder. Goes on with an empty table too (one atomic load per colour), so a `[remap]` added
/// later applies live. A locator miss or a refused target turns off only this hook.
#[cfg(all(windows, target_arch = "x86_64"))]
fn install_colour_remap(
    log: &Logger,
    image: &crate::locators::Image<'_>,
    base: usize,
    theme: &crate::theme::Theme,
) -> bool {
    use crate::hooks::colour_remap::{ID, prepare, set_remap};
    let found = match crate::locators::colour::find(image) {
        Ok(f) => f.value,
        Err(e) => {
            log.log(&format!("{ID}: off ({e})"));
            return false;
        }
    };
    set_remap(&theme.remap);
    for (rva, layout) in found.rvas.iter().zip(&found.layouts) {
        if layout.is_none() {
            log.log(&format!(
                "{ID}: copy at {rva:#x} left alone (its colour layout is not known)"
            ));
        }
    }
    let targets: Vec<(usize, crate::locators::colour::Layout)> = found
        .rvas
        .iter()
        .zip(&found.layouts)
        .filter_map(|(&rva, layout)| Some((base + rva as usize, (*layout)?)))
        .collect();
    let installed = match crate::hook::global().lock() {
        // SAFETY: every target is a match of the builder's locator in this image (each starts a
        // function and calls a helper in .text), with the layout told from that helper.
        Ok(mut set) => unsafe { prepare(&mut set, &targets) }.and_then(|()| set.install_all()),
        Err(_) => {
            log.log(&format!("{ID}: off (hook set poisoned)"));
            return false;
        }
    };
    match installed {
        Ok(()) => {
            log.log(&format!(
                "{ID}: on {} cop{} of the colour builder, {} entr{}",
                targets.len(),
                if targets.len() == 1 { "y" } else { "ies" },
                theme.remap.len(),
                if theme.remap.len() == 1 { "y" } else { "ies" }
            ));
            true
        }
        Err(e) => {
            log.log(&format!("{ID}: not installed ({e})"));
            false
        }
    }
}

/// The live reload of `theme.toml` (2.3.1): a thread of our own polls the file and hands every
/// change to the theme hook, which applies it at the next overlay render (the structural hook,
/// 2.4.20) or the accessor's next call (its fallback). It also watches `config.toml` for
/// ClientTheme's switch and colour (2.4.15), which go with the file's theme. The themes picker
/// polls the same state right after it writes the file ([`crate::theme::RELOAD`]), so the theme
/// just picked is the one its click's frame draws, not the one picked before it.
#[cfg(all(windows, target_arch = "x86_64"))]
fn watch_theme(path: std::path::PathBuf, config: std::path::PathBuf, theme: crate::theme::Theme) {
    use crate::hooks::theme::ID;
    use crate::theme::{POLL_INTERVAL, ThemeWatcher};
    use std::sync::{Arc, Mutex, PoisonError};
    let mut watcher = ThemeWatcher::new(&path);
    // The file as `install_theme` just loaded it: only later changes count.
    let _ = watcher.poll();
    let config_seen = file_stamp(&config);
    let state = Arc::new(Mutex::new(ThemeState {
        watcher,
        theme,
        config,
        config_seen,
    }));
    let picker = state.clone();
    crate::theme::RELOAD.set(Box::new(move || {
        let mut state = picker.lock().unwrap_or_else(PoisonError::into_inner);
        poll_theme(&mut state, &Logger::from_env());
    }));
    let spawned = std::thread::Builder::new()
        .name("phoecord-theme".into())
        .spawn(move || {
            let log = Logger::from_env();
            loop {
                std::thread::sleep(POLL_INTERVAL);
                let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
                poll_theme(&mut state, &log);
            }
        });
    if let Err(e) = spawned {
        Logger::from_env().log(&format!("{ID}: no live reload ({e})"));
    }
}

/// When a file last changed; `None` when it cannot be read.
#[cfg(all(windows, target_arch = "x86_64"))]
fn file_stamp(path: &std::path::Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// What the live reload keeps between polls: the theme file's watcher, the theme in force
/// (with ClientTheme's tint) and when `config.toml` last changed.
#[cfg(all(windows, target_arch = "x86_64"))]
struct ThemeState {
    watcher: crate::theme::ThemeWatcher,
    theme: crate::theme::Theme,
    config: std::path::PathBuf,
    config_seen: Option<std::time::SystemTime>,
}

/// Looks at the theme file and `config.toml` once and applies what changed: by the live
/// reload's thread, and by the themes picker on the client's UI thread.
#[cfg(all(windows, target_arch = "x86_64"))]
fn poll_theme(state: &mut ThemeState, log: &Logger) {
    use crate::hooks::colour_remap::set_remap;
    use crate::hooks::theme::{ID, set_theme};
    use crate::theme::{Change, Theme};
    let path = state.watcher.path().to_path_buf();
    let mut changed = false;
    match state.watcher.poll() {
        None => {}
        Some(Change::Loaded(Ok((loaded, problems)))) => {
            for p in problems {
                log.log(&format!(
                    "{ID}: {}: {}: {}",
                    path.display(),
                    p.key,
                    p.reason
                ));
            }
            state.theme = Theme {
                tint: state.theme.tint,
                ..loaded
            };
            changed = true;
            log.log(&format!(
                "{ID}: \"{}\" loaded ({} palette colours, {} [remap] entries)",
                state.theme.name,
                state.theme.colors.len(),
                state.theme.remap.len()
            ));
        }
        Some(Change::Loaded(Err(e))) => {
            log.log(&format!(
                "{ID}: {}: {e} (the current theme stays)",
                path.display()
            ));
        }
        Some(Change::Removed) => {
            state.theme = Theme {
                tint: state.theme.tint,
                ..Theme::default()
            };
            changed = true;
            log.log(&format!(
                "{ID}: {} removed: the client's own colours",
                path.display()
            ));
        }
    }
    // ClientTheme's switch and colour live in `config.toml` (2.4.15).
    let seen = file_stamp(&state.config);
    if seen != state.config_seen {
        state.config_seen = seen;
        let tint = client_tint(&state.config, log);
        if tint != state.theme.tint {
            state.theme.tint = tint;
            changed = true;
        }
    }
    if changed {
        match crate::hooks::mana_theme::set_theme(&state.theme) {
            Some(unknown) => log_unknown_tokens(log, &unknown),
            None => {
                set_theme(&state.theme);
            }
        }
        set_remap(&state.theme.remap);
        apply_background(&state.theme, log);
    }
}

/// ClientTheme's colour (2.4.15) when the plugin is on: its `color` setting, or Vencord's default
/// when that is not six hex digits (logged).
fn client_tint(config: &std::path::Path, log: &Logger) -> Option<crate::theme::tint::Tint> {
    use crate::theme::tint::{DEFAULT_COLOR, Tint};
    use phoecord_plugins::client_theme::PLUGIN_ID;
    use phoecord_transport::config::Config;
    let cfg = Config::load(config).ok()?;
    if !cfg.is_enabled(PLUGIN_ID) {
        return None;
    }
    let text = cfg
        .plugins
        .get(PLUGIN_ID)
        .and_then(|t| t.get("color"))
        .and_then(|v| v.as_str())
        .unwrap_or(DEFAULT_COLOR);
    let tint = Tint::parse(text);
    match tint {
        Some(_) => log.log(&format!("{PLUGIN_ID}: colour {text}")),
        None => log.log(&format!(
            "{PLUGIN_ID}: colour {text:?} is not six hex digits; {DEFAULT_COLOR} instead"
        )),
    }
    tint.or_else(|| Tint::parse(DEFAULT_COLOR))
}

/// The view-render wrap: one detour for each view a surface hooks, each located on its own.
/// Returns whether at least one is on.
fn install_view_wraps(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        // The account panel and the window chrome carry the settings entries, whose layouts are
        // known per build; the profile, member and message-row wraps read fields of the views,
        // known per build too (`view_layout`, read live on both); the avatar's size byte is
        // 0.1.0.2208's or decoded from the build's code.
        let all = layouts_adapted(v);
        let settings = settings_adapted(v);
        let views = crate::hooks::view_layout::for_build(v.file_version.as_deref());
        if let (Err(e), Err(_), None) = (&all, &settings, &views) {
            log.log(&format!("view wrap: off ({e})"));
            return false;
        }
        // The avatar reads its size byte: 0.1.0.2208's is read, any other build's is decoded from
        // its code (`hooks::avatar::decoded`). The text fields have their own layouts
        // (`hooks::input`).
        let avatar_known = all.is_ok() || crate::hooks::avatar::decoded().is_some();
        if let (Err(e), false) = (&all, avatar_known) {
            log.log(&format!(
                "view wrap: without the avatar ({e}; its size byte was not decoded on this build)"
            ));
        }
        if let Some(layout) = views {
            crate::hooks::view_layout::set_current(layout);
        }
        use crate::found::View;
        use crate::hooks::view_wrap;
        let scan = crate::hooks::found::Scan {
            sigs,
            text,
            text_rva: v.text_rva,
            image_len: image_len(),
            structural: structural(),
            build: v.file_version.as_deref().unwrap_or(""),
        };
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let mut hooks = view_surfaces();
        if let Some(layout) = views {
            // A field a build does not have decoded (2.0.x: the profile's user id, the gone member
            // row view) leaves only the wraps that read it out.
            if layout.profile_known() {
                profile_surface(&mut hooks, &scan, base, log);
            } else {
                log.log(
                    "view wrap: profile off (the viewed user's offset is not known on this build); \
                     probing its state instead (`profile probe` lines)",
                );
                let out: crate::hooks::guard::LogFn =
                    std::sync::Arc::new(|line: &str| Logger::from_env().log(line));
                hooks.add(
                    crate::found::View::Profile,
                    crate::hooks::profile_probe::ProfileProbe::new(
                        crate::hooks::detour::ProcessMemory,
                        out,
                    ),
                );
            }
            // Before the overlay and the modals: the picture is the innermost layer.
            background_surface(&mut hooks, &scan, base, log);
            overlay_surface(&mut hooks, &scan, base, log);
            modal_surface(&mut hooks, &scan, base, log);
            message_row_surface(&mut hooks, &scan, base, log);
            message_click_surface(&mut hooks, &scan, base, log);
            if layout.member_known() {
                member_row_surface(&mut hooks, &scan, base, log);
                name_icons_surface(&mut hooks, &scan, base, log);
            } else {
                log.log("view wrap: member rows off (no member row view on this build)");
            }
            voice_row_surface(&mut hooks, &scan, base, log);
            dm_pin_surface(&mut hooks, &scan, base, log);
            chat_bar_surface(&mut hooks, &scan, base, log);
            character_counter_surface(&mut hooks, &scan, base, log);
            typing_surface(&mut hooks, &scan, base, log);
            typing_row_surface(&mut hooks, &scan, base, log);
            streamer_mode_surface(&mut hooks, &scan, base, log);
        }
        member_nodes_surface(base, log);
        image_zoom_surface(&mut hooks, v, log);
        shortcut_surface(&mut hooks, log);
        if avatar_known {
            avatar_surface(&mut hooks, &scan, base, log);
        }
        role_button_surface(&mut hooks, &scan, base, log);
        title_bar_surface(&mut hooks, &scan, base, log);
        if settings.is_ok() {
            account_surface(&mut hooks, &scan, find_settings_page(text, v), base, log);
            toolbox_surface(&mut hooks, &scan, find_settings_page(text, v), base, log);
            // On `PanelView`'s render with the account entries' own builders: it reads none of
            // the panel's fields, only what the render leaves in `out`.
            call_timer_surface(&mut hooks, &scan, base, log);
            spotify_player_surface(&mut hooks, &scan, base, log);
        }
        // Not a view: its own inline hook.
        voice_user_card_surface(&scan, base, log);
        let rail_wanted = rail_wanted();
        let open_server = open_server_target(log);
        if hooks.is_empty() && !rail_wanted && open_server.is_none() {
            return false;
        }
        let Ok(mut set) = crate::hook::global().lock() else {
            log.log("view wrap: off (hook set poisoned)");
            return false;
        };
        let locate = |view| {
            scan.view_render(view)
                .map(|found| base + found.rva as usize)
                .map_err(|e| e.to_string())
        };
        let hook_log: crate::hooks::guard::LogFn =
            std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
        let skip = std::env::var(crate::hooks::skip::VAR).unwrap_or_default();
        if !skip.is_empty() {
            log.log(&format!("{}: leaving out {skip}", crate::hooks::skip::VAR));
        }
        hooks.skip(|view| crate::hooks::skip::names(&skip, view.signature()));
        // SAFETY: each address is the unique match of that view's render locator in this image.
        let results = unsafe { view_wrap::prepare(&mut set, hooks, locate, &hook_log) };
        let mut on = Vec::new();
        for (view, result) in results {
            match result {
                Ok(()) => on.push(view.signature()),
                Err(e) => log.log(&format!("view wrap: {} off ({e})", view.signature())),
            }
        }
        // Before the detours go live: the chat bar is drawn beside the client's button row from
        // the first frame, and over the composer only on a build where that row is not hooked.
        if on.contains(&View::ComposerButtons.signature()) {
            crate::hooks::chat_bar::ROW_WRAPPED.store(true, std::sync::atomic::Ordering::Release);
        }
        let rail_on = rail_wanted
            && !crate::hooks::skip::skipped("server_list")
            && rail_surface(&mut set, &scan, base, log);
        if rail_on {
            on.push("server_list");
        }
        if let Some(target) = open_server {
            open_server_surface(&mut set, base, target, rail_on, log);
            if !rail_on && crate::hooks::open_server::reading() {
                on.push("open_server");
            }
        }
        if on.is_empty() {
            return false;
        }
        match set.install_all() {
            Ok(()) => {
                log.log(&format!("view wrap: on ({})", on.join(", ")));
                // The rows now say what was deleted or edited, so the plugin running in this
                // process stops writing it into the messages' text; and they show
                // translations, so Translate stops answering its menu entry in the chat.
                // A plugin may open a modal only once the root view's render is wrapped.
                if on.contains(&View::App.signature()) {
                    crate::ui::modal::set_available(true);
                }
                if on.contains(&View::MessageRow.signature()) {
                    phoecord_plugins::message_logger::shared_marks().show_in_rows();
                    phoecord_plugins::translate::shared_translations().show_in_rows();
                    phoecord_plugins::message_link_embeds::shared_previews().show_in_rows();
                    if ROW_IMAGES.load(std::sync::atomic::Ordering::Relaxed) {
                        phoecord_plugins::fake_nitro_view::shared_view().show_images();
                    }
                }
                true
            }
            Err(e) => {
                log.log(&format!("view wrap: not installed ({e})"));
                false
            }
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (log, sigs, text, v);
        false
    }
}

/// Sends the proxy what the user did with its plugins' windows, off the UI thread.
#[cfg(target_arch = "x86_64")]
fn relay_said(said: Vec<crate::ui::modal::Outgoing>) {
    let spawned = std::thread::Builder::new()
        .name("phoecord-modal-relay".into())
        .spawn(move || {
            let msgs: Vec<Msg> = said
                .iter()
                .filter_map(|one| ipc::modal_event(one.plugin(), &one.event()))
                .collect();
            let sent = pipe::current_pipe_name().and_then(|name| pipe::send_all(&name, &msgs));
            if let Err(e) = sent {
                Logger::from_env().log(&format!("modal: the proxy was not told ({e})"));
            }
        });
    if let Err(e) = spawned {
        Logger::from_env().log(&format!("modal: no thread to tell the proxy ({e})"));
    }
}

/// Takes the windows the proxy's plugins open and close (`modal.poll`) and gives them to the
/// modal surface. Ends when this process turns out to run the plugins itself.
#[cfg(target_arch = "x86_64")]
fn relay_windows() {
    use phoecord_transport::modal::ModalSink;
    let Ok(name) = pipe::current_pipe_name() else {
        return;
    };
    let spawned = std::thread::Builder::new()
        .name("phoecord-modal-poll".into())
        .spawn(move || {
            let sink = crate::ui::modal::SharedSink;
            let mut id = 0;
            while crate::start::running().is_none() {
                id += 1;
                match pipe::request(&name, &Msg::ModalPoll { id }) {
                    Ok(Msg::ModalOp {
                        op: Some(ipc::ModalOp::Open { plugin, modal }),
                        ..
                    }) => {
                        if let Err(e) = sink.open(&plugin, modal.into()) {
                            Logger::from_env().log(&format!("modal: {plugin}: {e}"));
                        }
                    }
                    Ok(Msg::ModalOp {
                        op: Some(ipc::ModalOp::Close { plugin, modal }),
                        ..
                    }) => sink.close(&plugin, &modal),
                    Ok(_) => {}
                    // No proxy (yet): ask again later.
                    Err(_) => std::thread::sleep(Duration::from_secs(2)),
                }
            }
        });
    if let Err(e) = spawned {
        Logger::from_env().log(&format!("modal: no thread for the proxy's windows ({e})"));
    }
}

/// The menu's entries and clicks through the proxy (loader IPC, one connection per request).
#[cfg(target_arch = "x86_64")]
struct IpcMenu(String);

#[cfg(target_arch = "x86_64")]
impl crate::hooks::context_menu::MenuSink for IpcMenu {
    fn items(&self) -> Vec<crate::hooks::context_menu::Item> {
        self.try_items().unwrap_or_default()
    }

    fn try_items(&self) -> Option<Vec<crate::hooks::context_menu::Item>> {
        match pipe::request(&self.0, &Msg::MenuGet { id: 1 }) {
            Ok(Msg::MenuItems { items, .. }) => Some(
                items
                    .into_iter()
                    .inspect(|i| {
                        // The switches run in the proxy: keep what the bar reads in step.
                        if let Some(on) = i.on {
                            let flag = match i.plugin.as_str() {
                                "silent_message_toggle" => {
                                    phoecord_plugins::silent_message_toggle::shared_armed()
                                }
                                "spoiler_mode" => phoecord_plugins::spoiler_mode::shared_armed(),
                                "fake_deafen" => phoecord_plugins::fake_deafen::shared_on(),
                                _ => return,
                            };
                            flag.store(on, std::sync::atomic::Ordering::Relaxed);
                        }
                    })
                    .map(|i| crate::hooks::context_menu::Item {
                        plugin: i.plugin,
                        entry: i.entry,
                        label: i.label,
                        menu: i.menu,
                        icon: i.icon,
                    })
                    .collect(),
            ),
            _ => None,
        }
    }

    fn click(&self, plugin: &str, entry: &str, click: phoecord_transport::menu::MenuClick) {
        let msg = ipc::menu_action(plugin, entry, &ipc_click(click));
        if let Err(e) = pipe::send_all(&self.0, &[msg]) {
            Logger::from_env().log(&format!("message menu: click not sent to the proxy ({e})"));
        }
    }
}

/// A click in the IPC's form.
#[cfg(target_arch = "x86_64")]
fn ipc_click(click: phoecord_transport::menu::MenuClick) -> ipc::Click {
    use phoecord_transport::menu::MenuClick as C;
    let menu = click.kind().name().to_string();
    match click {
        C::Message {
            channel_id,
            message_id,
        } => ipc::Click {
            menu,
            channel_id: Some(channel_id),
            message_id: Some(message_id),
            ..ipc::Click::default()
        },
        C::User {
            user_id,
            guild_id,
            channel_id,
        } => ipc::Click {
            menu,
            user_id: Some(user_id),
            guild_id,
            channel_id,
            ..ipc::Click::default()
        },
        C::Channel {
            channel_id,
            guild_id,
        } => ipc::Click {
            menu,
            channel_id: Some(channel_id),
            guild_id,
            ..ipc::Click::default()
        },
        C::Server { guild_id } => ipc::Click {
            menu,
            guild_id: Some(guild_id),
            ..ipc::Click::default()
        },
        C::ChatBar | C::ServerList | C::SettingsPage => ipc::Click {
            menu,
            ..ipc::Click::default()
        },
        C::Shortcut { channel_id } | C::TitleBar { channel_id } => ipc::Click {
            menu,
            channel_id,
            ..ipc::Click::default()
        },
    }
}

/// The menu's entries and clicks through the engine of an in-process launch once it runs, else
/// through the proxy: asked anew on each call, as the chat bar is set up before the transport.
#[cfg(target_arch = "x86_64")]
struct LazyMenu;

#[cfg(target_arch = "x86_64")]
impl LazyMenu {
    fn sink() -> Option<Box<dyn crate::hooks::context_menu::MenuSink>> {
        match crate::start::running() {
            Some(t) => Some(Box::new(InProcessMenu(t))),
            None => pipe::current_pipe_name().ok().map(|name| {
                Box::new(IpcMenu(name)) as Box<dyn crate::hooks::context_menu::MenuSink>
            }),
        }
    }
}

#[cfg(target_arch = "x86_64")]
impl crate::hooks::context_menu::MenuSink for LazyMenu {
    fn items(&self) -> Vec<crate::hooks::context_menu::Item> {
        LazyMenu::sink().map(|s| s.items()).unwrap_or_default()
    }

    fn try_items(&self) -> Option<Vec<crate::hooks::context_menu::Item>> {
        LazyMenu::sink()?.try_items()
    }

    fn click(&self, plugin: &str, entry: &str, click: phoecord_transport::menu::MenuClick) {
        match LazyMenu::sink() {
            Some(s) => s.click(plugin, entry, click),
            None => Logger::from_env().log("chat bar: a click with no engine and no proxy"),
        }
    }
}

/// The menu's entries and clicks through the engine of an in-process launch.
#[cfg(target_arch = "x86_64")]
struct InProcessMenu(std::sync::Arc<crate::transport::InProcessTransport>);

#[cfg(target_arch = "x86_64")]
impl crate::hooks::context_menu::MenuSink for InProcessMenu {
    fn items(&self) -> Vec<crate::hooks::context_menu::Item> {
        self.0
            .menu_items()
            .into_iter()
            .map(|i| crate::hooks::context_menu::Item {
                plugin: i.plugin,
                entry: i.entry,
                label: i.label,
                menu: i.menu,
                icon: i.icon,
            })
            .collect()
    }

    fn click(&self, plugin: &str, entry: &str, click: phoecord_transport::menu::MenuClick) {
        if let Err(e) = self.0.menu_action(plugin, entry, click) {
            Logger::from_env().log(&format!("message menu: {e}"));
        }
    }
}

/// What the structural locators found on the running build (2.4.22), once [`locate_structural`]
/// ran; every [`crate::hooks::found::Scan`] of this process asks it first.
fn structural() -> Option<&'static crate::structural::Structural> {
    crate::structural::current()
}

/// Runs the structural locators on the mapped exe (its `.text` replaced by `pristine`, the
/// file's, when another DLL patched the running code), or reads what they found on this build
/// from `%LOCALAPPDATA%\PhoeCord\locators.json`, and logs each target.
fn locate_structural(log: &Logger, v: &version::ClientVersion, pristine: Option<&[u8]>) {
    if crate::structural::current().is_some() {
        return;
    }
    let started = Instant::now();
    // SAFETY: a null module name returns the host exe's base, mapped for the life of the
    // process; `SizeOfImage` bytes from it are the mapped image. Only the readable sections are
    // read, through the headers' own section table.
    let image = unsafe {
        let base = GetModuleHandleW(std::ptr::null()) as *const u8;
        if base.is_null() {
            return log.log("structural locators: cannot get the host module");
        }
        let Ok(size) = crate::pe::Pe::image_size(std::slice::from_raw_parts(base, 0x1000)) else {
            return log.log("structural locators: cannot read the image size");
        };
        std::slice::from_raw_parts(base, size)
    };
    let Ok(pe) = crate::pe::Pe::parse_mapped(image) else {
        return log.log("structural locators: cannot parse the mapped exe");
    };
    let cache = crate::structural::Cache::default_path(std::env::var_os("LOCALAPPDATA"));
    let found =
        crate::structural::cached_or(cache.as_deref(), &crate::structural::build_key(v), || {
            crate::structural::locate(&pe, image.as_ptr() as usize, pristine)
        });
    let Some((targets, cached)) = found else {
        return log
            .log("structural locators: not an x86-64 exe with a function table; signatures only");
    };
    log.log(&format!(
        "structural locators: {} in {} ms (source {})",
        if cached { "read from the cache" } else { "ran" },
        started.elapsed().as_millis(),
        phoecord_sigs::SOURCE
    ));
    let s = crate::structural::Structural { targets };
    for line in s.report() {
        log.log(&line);
    }
    crate::structural::set_current(s);
}

/// `SizeOfImage` of the host exe, 0 when unreadable (every locator then fails as out of image).
fn image_len() -> u32 {
    // SAFETY: a null module name returns the host exe's base, mapped for the life of the process;
    // its first page holds the PE headers.
    unsafe {
        let base = GetModuleHandleW(std::ptr::null()) as *const u8;
        if base.is_null() {
            return 0;
        }
        crate::pe::Pe::image_size(std::slice::from_raw_parts(base, 0x1000))
            .map_or(0, |n| u32::try_from(n).unwrap_or(0))
    }
}

/// Logs which network entry points this Phoenix build could run in-process, and whether the
/// launch would (all or nothing, 2.2.8); returns what the locators found. The transport is
/// started only by an `in-process` launch ([`start_in_process`]).
fn report_network_plan(
    log: &Logger,
    sigs: &[signatures::Signature],
    text: &[u8],
    v: &version::ClientVersion,
    image_len: u32,
) -> crate::hooks::found::HookPlan {
    #[allow(unused_mut)]
    let mut found = crate::hooks::found::HookPlan::locate(&crate::hooks::found::Scan {
        sigs,
        text,
        text_rva: v.text_rva,
        image_len,
        structural: structural(),
        build: v.file_version.as_deref().unwrap_or(""),
    });
    // Hooked from `DllMain`: the rescan cannot match its patched first bytes.
    #[cfg(target_arch = "x86_64")]
    if crate::hooks::gateway_send_text::early() {
        found.send_text = Ok(crate::hooks::found::Found {
            rva: crate::hooks::gateway_send_text::rva(),
            target: crate::hooks::found::GatewaySendText,
        });
    }
    for line in found.failures() {
        log.log(&line);
    }
    let plan = crate::plan::Plan::from_hooks(&found);
    // The network half only: every UI surface logs its own line when it installs.
    for line in plan.report_network() {
        log.log(&line);
    }
    log.log(if plan.all_in_process() {
        "network: every entry point found; an in-process launch runs here without the proxy"
    } else {
        "network: through the proxy for this launch"
    });
    found
}

/// An `in-process` launch (2.2.8): the loader runs the plugin chain (2.2.7). On other targets
/// than Windows x64 there is no detour, so nothing starts.
fn start_in_process(
    launched: &crate::choice::Launched,
    found: crate::hooks::found::HookPlan,
    text_hash: &str,
) {
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let log: crate::hooks::guard::LogFn =
            std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
        crate::start::start(
            launched,
            found,
            base..base + image_len() as usize,
            text_hash,
            log,
        );
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (launched, found, text_hash);
        Logger::from_env().log("in-process: not on this architecture; nothing hooked");
    }
}

/// A launch on the proxy transport (task 2.4.28): the gateway inflate hook goes in read-only, and
/// the loader's own observer engine ([`crate::start::observer_engine_from`]) is handed each
/// dispatch the client decodes, so the UI parts fed by plugin state have data on a build where the
/// in-process transport cannot start. Nothing is changed, dropped, sent, written or notified: the
/// proxy keeps the wire. No `send` or `poll` detour, never marks the build failed, and never runs
/// when the in-process transport started (the caller only gets here for a launch that did not
/// choose it).
fn install_gateway_observer(log: &Logger, found: &crate::hooks::found::HookPlan) {
    #[cfg(target_arch = "x86_64")]
    {
        let off = |why: &str| log.log(&format!("gateway observer: off ({why})"));
        let inflate = match &found.inflate {
            Ok(f) => f.rva,
            Err(e) => return off(&e.to_string()),
        };
        let paths = phoecord_transport::config::Paths::resolve();
        let out: crate::hooks::guard::LogFn =
            std::sync::Arc::new(|l: &str| Logger::from_env().log(l));
        let engine = crate::start::observer_engine_from(&paths, &*out);
        // SAFETY: a null module name returns the host exe's base, mapped for the life of the
        // process.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        let Ok(mut set) = crate::hook::global().lock() else {
            return off("hook set poisoned");
        };
        let sink = crate::observer::ObserverSink::with_config(
            engine.clone(),
            paths.config.clone(),
            out.clone(),
        );
        // SAFETY: `base + inflate` is the unique match of the `gateway_inflate` locator inside
        // this image.
        let prepared = unsafe {
            crate::hooks::gateway_recv::prepare_read_only(
                &mut set,
                base + inflate as usize,
                Box::new(sink),
                out,
            )
        };
        match prepared.and_then(|()| set.install_all()) {
            Ok(()) => {
                learn_account(engine.clone());
                crate::start::set_observer(engine);
                log.log(
                    "gateway observer: read-only gateway inflate hook installed; the loader's plugins see dispatches, the proxy keeps the wire",
                );
            }
            Err(e) => off(&e.to_string()),
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = found;
        log.log("gateway observer: off (not on this architecture)");
    }
}

/// Keeps the observer's account id as the proxy has it: the launch's `READY` can pass before the
/// read-only hook is in, and without the id no voice state is known to be this account's.
#[cfg(target_arch = "x86_64")]
fn learn_account(engine: std::sync::Arc<phoecord_transport::Engine>) {
    let spawned = std::thread::Builder::new()
        .name("phoecord-account".into())
        .spawn(move || {
            let mut said = false;
            loop {
                let answer = pipe::current_pipe_name()
                    .and_then(|name| pipe::request(&name, &Msg::AccountGet { id: 1 }));
                let found = match answer {
                    Ok(Msg::AccountValue {
                        user_id: Some(id), ..
                    }) => engine.shared.account.lock().is_ok_and(|mut account| {
                        account.user_id = Some(id);
                        true
                    }),
                    _ => false,
                };
                if found && !said {
                    said = true;
                    Logger::from_env().log("gateway observer: account id from the proxy");
                }
                // Often until it is known, then now and then: another account may log in.
                std::thread::sleep(Duration::from_secs(if found { 30 } else { 2 }));
            }
        });
    if let Err(e) = spawned {
        Logger::from_env().log(&format!("gateway observer: no account thread ({e})"));
    }
}

/// Whether the message rows got the image functions: FakeNitro's pictures are drawn.
static ROW_IMAGES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The client's `Svg` builders, for the icon buttons.
#[cfg(target_arch = "x86_64")]
fn located_icons(base: usize) -> Result<crate::hooks::element::Icons, String> {
    use crate::hooks::element::{Icons, Two};
    let found = structural()
        .ok_or("no structural locators")?
        .targets
        .tweaks
        .svg
        .as_ref()
        .map_err(Clone::clone)?;
    // SAFETY: each address is the structural locator's match for that function in this image.
    Ok(unsafe {
        Icons {
            new: std::mem::transmute::<usize, Two>(base + found.new),
            path: std::mem::transmute::<
                usize,
                unsafe extern "C-unwind" fn(usize, usize, *const u8, usize),
            >(base + found.path),
            into_any: std::mem::transmute::<usize, Two>(base + found.into_any),
            style_box: found.style_box,
            size: found.size,
        }
    })
}

/// The client's image functions (2.4.12), for the surfaces that draw pictures.
fn located_images(
    scan: &crate::hooks::found::Scan<'_>,
    base: usize,
) -> Result<crate::hooks::image::Images, String> {
    let found = scan.element_image().map_err(|e| e.to_string())?;
    let abs = |rva: u32| base + rva as usize;
    // SAFETY: each address is the unique match of that function's locator in this image, and the
    // constructor's style default was checked to be the located `element_layout`.
    Ok(unsafe {
        crate::hooks::image::Images::at(
            abs(found.target.source_rva),
            abs(found.rva),
            abs(found.target.into_any_rva),
        )
    })
}

#[cfg(test)]
mod layout_gate_tests {
    use super::*;

    fn with(f: Option<&str>) -> version::ClientVersion {
        version::ClientVersion {
            file_version: f.map(str::to_string),
            text_hash: String::new(),
            text_rva: 0,
            text_len: 0,
        }
    }
    fn at(f: &str) -> version::ClientVersion {
        with(Some(f))
    }

    #[test]
    fn hooks_that_read_moved_layouts_stay_off_on_2498() {
        assert!(build_checked(&at("0.1.0.2208")).is_ok());
        assert!(build_checked(&at("0.1.0.2498")).is_ok());
        assert!(build_checked(&at("0.1.0.9999")).is_err());
        assert!(build_checked(&with(None)).is_err());
        assert!(layouts_adapted(&at("0.1.0.2208")).is_ok());
        let e = layouts_adapted(&at("0.1.0.2498")).unwrap_err();
        assert!(e.contains("0.1.0.2498"), "{e}");
        assert!(layouts_adapted(&with(None)).is_err());
    }

    #[test]
    fn the_settings_area_is_on_for_both_checked_builds_and_off_for_others() {
        assert!(settings_adapted(&at("0.1.0.2208")).is_ok());
        assert!(settings_adapted(&at("0.1.0.2498")).is_ok());
        assert!(settings_adapted(&at("0.1.0.7")).is_err());
        assert!(settings_adapted(&with(None)).is_err());
    }
}
