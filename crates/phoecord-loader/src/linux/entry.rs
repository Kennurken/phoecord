//! The Linux loader's entry (task 3.4.3): an `.init_array` constructor and the worker thread.
//!
//! The dynamic linker runs every preloaded object's constructors before the program's `main`,
//! with the process single-threaded: the same moment as `DllMain` in a launcher-injected Phoenix.
//! The constructor ([`init`]) decides whether this process is the client ([`super::start`]),
//! places the early hooks ([`super::early`]) and starts the worker; it does not log. The worker
//! identifies the build, has the structural locators run (or reads their cached result), logs what
//! they found, reports to the proxy over the socket (`crate::pipe`) and leaves the client alone.
//!
//! Every step runs under `catch_unwind`; a failure is a log line and the client goes on as if the
//! loader were not there.

use super::{locate, running::Running, start};
use crate::{
    choice::{Launched, Mode},
    ipc::{self, Msg},
    log::Logger,
    pipe, version,
};
use std::time::{Duration, Instant};

/// The constructor, in the shared object's `.init_array`.
#[used]
#[unsafe(link_section = ".init_array")]
static INIT: extern "C" fn() = init;

/// When the constructor ran, for the worker's first line.
static STARTED: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

/// The process's arguments, from `/proc/self/cmdline` (glibc hands a constructor `argv` too, but
/// not every libc does).
fn args() -> Vec<String> {
    std::fs::read("/proc/self/cmdline")
        .map(|b| {
            b.split(|&c| c == 0)
                .filter(|a| !a.is_empty())
                .map(|a| String::from_utf8_lossy(a).into_owned())
                .collect()
        })
        .unwrap_or_default()
}

extern "C" fn init() {
    // A panic must never unwind into the dynamic linker.
    let _ = std::panic::catch_unwind(constructor);
}

fn constructor() {
    let exe = std::fs::read_link("/proc/self/exe").ok();
    let name = exe
        .as_deref()
        .and_then(std::path::Path::file_name)
        .and_then(|n| n.to_str());
    let start::Start::Run {
        gate_only,
        launched,
    } = start::decide(name, &args(), |k| std::env::var(k).ok())
    else {
        return;
    };
    let _ = STARTED.set(Instant::now());
    // Linux Phoenix has no access screen: gate-only does not apply, the start is a full one.
    super::early::install(crate::log::data_dir_from_env());
    let _ = std::thread::Builder::new()
        .name("phoecord-loader".into())
        .spawn(move || {
            let _ = std::panic::catch_unwind(|| worker(gate_only, launched));
        });
}

/// What the worker tells the proxy.
struct Report {
    version: version::ClientVersion,
    detect_ms: u64,
    reason: String,
}

fn worker(gate_only: bool, launched: Option<Launched>) {
    let log = Logger::from_env();
    let exe = std::env::current_exe().unwrap_or_default();
    log.log(&format!(
        "phoecord-loader {} started in {} (Linux, LD_PRELOAD; constructor {} ms ago)",
        env!("CARGO_PKG_VERSION"),
        exe.display(),
        STARTED.get().map_or(0, |t| t.elapsed().as_millis())
    ));
    for line in super::early::status() {
        log.log(line);
    }
    match &launched {
        Some(l) => log.log(&format!("launched with transport {}", l.mode.name())),
        None => log.log("no transport from phoecord launch: LD_PRELOAD was set by hand"),
    }
    if gate_only {
        log.log("gate-only asked, ignored: Linux Phoenix has no access screen; a full start");
    }
    if let Some(r) = analyze(&log, launched.as_ref()) {
        report_to_proxy(&log, &r);
    }
}

/// Identifies the build, locates the targets and logs them; `None` when the build cannot be read.
fn analyze(log: &Logger, launched: Option<&Launched>) -> Option<Report> {
    let running = match Running::read() {
        Ok(r) => r,
        Err(e) => {
            log.log(&format!("cannot read the client's image: {e}"));
            return None;
        }
    };
    log.log(&format!(
        "image: {} loaded at {:#x}",
        running.exe.display(),
        running.bias
    ));
    let started = Instant::now();
    let data = crate::log::data_dir_from_env();
    let cache = data.as_deref().map(locate::cache_path);
    let (v, targets, cached) = match locate::cached_or_located(cache.as_deref(), &running.exe) {
        Ok(found) => found,
        Err(e) => {
            log.log(&format!("cannot identify the client build: {e}"));
            return None;
        }
    };
    let detect_ms = started.elapsed().as_millis() as u64;
    let build = v.file_version.clone().unwrap_or_else(|| "unknown".into());
    log.log(&format!(
        "client build: version {build} code sha256 {} (structural locators {} in {detect_ms} ms, \
         source {})",
        v.text_hash,
        if cached { "read from the cache" } else { "ran" },
        phoecord_sigs::SOURCE
    ));
    if let Some(line) =
        crate::supported::mismatch_line(Some(&build), &crate::supported::Manifest::builtin())
    {
        log.log(&line);
    }
    let s = crate::structural::Structural { targets };
    for line in s.report() {
        log.log(&line);
    }
    crate::structural::set_current(s);
    report_network(log, &running, &build);
    match launched.map(|l| l.mode) {
        Some(Mode::InProcess) => log.log(
            "in-process: not on Linux yet (the network detours read Win64 registers; their \
             System V entries are task 3.4.4): this launch's traffic does not pass PhoeCord; \
             start with --transport proxy",
        ),
        Some(Mode::Proxy) => log.log("network: the proxy runs the plugin chain for this launch"),
        None => {}
    }
    log.log("UI hooks: none on Linux yet (task 3.4.4); the client runs untouched");
    Some(Report {
        version: v,
        detect_ms,
        reason: "Linux: the on-screen hooks come with task 3.4.4".into(),
    })
}

/// Which network entry points this build has, as on Windows (`entry::report_network_plan`).
fn report_network(log: &Logger, running: &Running, build: &str) {
    let (text_rva, text) = match running.code() {
        Ok(c) => c,
        Err(e) => return log.log(&format!("network: {e}")),
    };
    let found = crate::found::HookPlan::locate(&crate::found::Scan {
        sigs: &[],
        text,
        text_rva,
        image_len: running.image_len(),
        structural: crate::structural::current(),
        build,
    });
    for line in found.failures() {
        log.log(&line);
    }
    let plan = crate::plan::Plan::from_hooks(&found);
    for line in plan.report_network() {
        log.log(&line);
    }
}

/// Retries in the background a few times, then gives up quietly: no proxy means a client started
/// without `phoecord launch`, which is fine.
fn report_to_proxy(log: &Logger, r: &Report) {
    let name = match pipe::current_pipe_name() {
        Ok(n) => n,
        Err(e) => return log.log(&format!("ipc: cannot name the socket: {e}")),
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
            ui: false,
            reason: Some(r.reason.clone()),
        },
    ];
    let mut last = None;
    for (i, delay) in ipc::CONNECT_DELAYS_MS.iter().enumerate() {
        std::thread::sleep(Duration::from_millis(*delay));
        match pipe::send_all(&name, &msgs) {
            Ok(()) => return log.log(&format!("ipc: reported to the proxy (attempt {})", i + 1)),
            Err(e) => last = Some(e),
        }
    }
    if let Some(e) = last {
        log.log(&format!(
            "ipc: no proxy reachable on {name} ({e}); giving up, the client runs without it"
        ));
    }
}
