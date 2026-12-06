//! The supported Discord build in the window (task 2.4.22): which Phoenix build PhoeCord supports,
//! and a download of Discord's own package of it, run off the UI thread. The work is
//! `phoecord_installer::discord_build`; this module keeps the row's state and starts the jobs.
//!
//! `--dry-run` never reaches the network: the manifest is the compiled-in one and the download is
//! simulated (a few seconds of progress, then "staged"), so the row can be looked at anywhere.

use crate::backend::{Backend, Msg};
use phoecord_installer::discord_build::{self, Applied, Error, HttpRange, Progress};
use phoecord_loader::supported::{Distro, Manifest};
use std::cmp::Ordering;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::time::Duration;

/// Pause between tries of one range.
const RETRY_WAIT: Duration = Duration::from_secs(2);

/// What a job reports.
#[derive(Debug)]
pub enum Event {
    /// The manifest (fetched, else the compiled-in one), and a build already staged.
    Checked {
        manifest: Manifest,
        staged: Option<String>,
        partial: u64,
    },
    Progress(Progress),
    /// The download ended: the staged version, or why not.
    Staged(Result<String, Fail>),
    /// "Install now" ended.
    Applied(Result<Applied, String>),
}

/// Why a download stopped, as the row words it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fail {
    Cancelled,
    Network,
    Hash,
    DiskFull,
    Server,
    Refused,
    Other(String),
}

impl From<Error> for Fail {
    fn from(e: Error) -> Fail {
        match e {
            Error::Cancelled => Fail::Cancelled,
            Error::Network(_) => Fail::Network,
            Error::HashMismatch => Fail::Hash,
            Error::DiskFull => Fail::DiskFull,
            Error::Server(_) => Fail::Server,
            Error::Refused(_) => Fail::Refused,
            e @ (Error::Unpack(_) | Error::Io(_)) => Fail::Other(e.to_string()),
        }
    }
}

/// Where the row is.
#[derive(Clone, Debug, Default)]
pub enum Step {
    /// Not checked yet (no Phoenix found so far).
    #[default]
    Unchecked,
    Checking,
    /// Checked; nothing running.
    Idle,
    Downloading {
        done: u64,
        total: u64,
        /// Window time of the first byte of this run and the bytes there were then (a resumed
        /// download starts above zero), for the speed.
        started: Option<(f64, u64)>,
    },
    Unpacking,
    /// Downloaded and checked, waiting to go in. `running`: the last "Install now" found Discord
    /// running.
    Staged {
        version: String,
        running: bool,
    },
    Installing,
    Failed(Fail),
    InstallFailed(String),
}

/// The row's state, kept by the window.
#[derive(Default)]
pub struct State {
    pub step: Step,
    pub manifest: Option<Manifest>,
    /// Bytes of an earlier, unfinished download of the supported build.
    pub partial: u64,
    /// `--dry-run`: the Windows entries stand in on any OS, so the row can be looked at.
    dry: bool,
    cancel: Arc<AtomicBool>,
}

/// How the installed build compares with the supported one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Supported,
    Older,
    Newer,
    /// The installed version could not be read, or nothing is listed for this OS.
    Unknown,
}

impl State {
    pub fn new(dry: bool) -> State {
        State {
            dry,
            ..State::default()
        }
    }

    pub fn supported(&self) -> Option<&str> {
        let m = self.manifest.as_ref()?;
        m.supported().or_else(|| {
            self.dry
                .then(|| m.desktop.get("windows").map(String::as_str))
                .flatten()
        })
    }

    /// Discord's package for this system.
    pub fn distro(&self) -> Option<&Distro> {
        let m = self.manifest.as_ref()?;
        m.distro()
            .or_else(|| self.dry.then(|| m.distros.get("windows-x86_64")).flatten())
    }

    pub fn verdict(&self, installed: Option<&str>) -> Verdict {
        match (installed, self.supported()) {
            (Some(i), Some(s)) => match phoecord_loader::supported::compare(i, s) {
                Some(Ordering::Equal) => Verdict::Supported,
                Some(Ordering::Less) => Verdict::Older,
                Some(Ordering::Greater) => Verdict::Newer,
                None => Verdict::Unknown,
            },
            _ => Verdict::Unknown,
        }
    }

    /// Something runs that must not be started twice.
    pub fn busy(&self) -> bool {
        matches!(
            self.step,
            Step::Checking | Step::Downloading { .. } | Step::Unpacking | Step::Installing
        )
    }

    /// Read the manifest and what is staged, once per window unless `again`.
    pub fn check(&mut self, backend: &Backend, again: bool) {
        if self.busy() || (!again && !matches!(self.step, Step::Unchecked)) {
            return;
        }
        self.step = Step::Checking;
        let mode = backend.mode.clone();
        backend.spawn_job("discord-build-check", move || {
            let manifest = if mode.is_dry() {
                Manifest::builtin()
            } else {
                discord_build::manifest(&HttpRange).0
            };
            let data = mode.paths().data;
            let staged = discord_build::staged(&data).map(|(v, _)| v);
            let partial = manifest
                .distro()
                .map_or(0, |d| discord_build::partial_bytes(&data, &d.version));
            Some(Msg::DiscordBuild(Event::Checked {
                manifest,
                staged,
                partial,
            }))
        });
    }

    /// Download and stage the supported build.
    pub fn download(&mut self, backend: &Backend) {
        let Some(distro) = self.distro().cloned() else {
            return;
        };
        if self.busy() {
            return;
        }
        self.cancel = Arc::new(AtomicBool::new(false));
        self.step = Step::Downloading {
            done: self.partial,
            total: distro.size,
            started: None,
        };
        let cancel = self.cancel.clone();
        let mode = backend.mode.clone();
        let b = backend.clone();
        backend.spawn_job("discord-build-download", move || {
            let mut report = |p: Progress| b.send(Msg::DiscordBuild(Event::Progress(p)));
            let r = if mode.is_dry() {
                simulate(&distro, &cancel, &mut report)
            } else {
                discord_build::stage(
                    &HttpRange,
                    &distro,
                    &mode.paths().data,
                    &cancel,
                    RETRY_WAIT,
                    &mut report,
                )
                .map(|_| distro.version.clone())
                .map_err(Fail::from)
            };
            Some(Msg::DiscordBuild(Event::Staged(r)))
        });
    }

    pub fn cancel(&self) {
        self.cancel.store(true, AtomicOrdering::Relaxed);
    }

    /// Move the staged build into Phoenix's folder now (Discord must be closed).
    pub fn install(&mut self, backend: &Backend, app: PathBuf) {
        if self.busy() {
            return;
        }
        self.step = Step::Installing;
        let mode = backend.mode.clone();
        backend.spawn_job("discord-build-install", move || {
            let data = mode.paths().data;
            let r = if mode.is_dry() {
                std::thread::sleep(Duration::from_millis(600));
                Ok(discord_build::staged(&data)
                    .map_or(Applied::Installed("0.1.0.2498".into()), |(v, _)| {
                        Applied::Installed(v)
                    }))
            } else {
                discord_build::apply(&data, &app).map_err(|e| format!("{e:#}"))
            };
            Some(Msg::DiscordBuild(Event::Applied(r)))
        });
    }

    /// Fold a job's event in; returns the version just installed, for a toast.
    pub fn handle(&mut self, e: Event, now: f64) -> Option<String> {
        match e {
            Event::Checked {
                manifest,
                staged,
                partial,
            } => {
                self.manifest = Some(manifest);
                self.partial = partial;
                self.step = match staged {
                    Some(version) => Step::Staged {
                        version,
                        running: false,
                    },
                    None => Step::Idle,
                };
            }
            Event::Progress(Progress::Downloading { done, total }) => {
                if let Step::Downloading { started, .. } = &self.step {
                    let started = started.or(Some((now, done)));
                    self.step = Step::Downloading {
                        done,
                        total,
                        started,
                    };
                }
            }
            Event::Progress(Progress::Unpacking) => self.step = Step::Unpacking,
            Event::Staged(Ok(version)) => {
                self.partial = 0;
                self.step = Step::Staged {
                    version,
                    running: false,
                };
            }
            Event::Staged(Err(f)) => {
                // A cancel or network drop mid-download keeps the bytes so far: the button
                // offers to resume. A hash mismatch deletes the `.part` (nothing to resume), and
                // so does any failure once the download itself is done (unpacking): `self.step`
                // is past `Downloading` by then, and leaving `self.partial` at its last download
                // value would offer to "resume" a file that is no longer on disk.
                self.partial = match &self.step {
                    Step::Downloading { done, .. } if f != Fail::Hash => *done,
                    _ => 0,
                };
                self.step = if f == Fail::Cancelled {
                    Step::Idle
                } else {
                    Step::Failed(f)
                };
            }
            Event::Applied(Ok(Applied::Installed(v))) => {
                self.step = Step::Idle;
                return Some(v);
            }
            Event::Applied(Ok(Applied::Running(version))) => {
                self.step = Step::Staged {
                    version,
                    running: true,
                }
            }
            Event::Applied(Ok(Applied::Nothing | Applied::Kept(_))) => self.step = Step::Idle,
            Event::Applied(Err(why)) => self.step = Step::InstallFailed(why),
        }
        None
    }
}

/// `--dry-run`: progress over about three seconds, then a staged build, nothing written outside
/// the sandbox and nothing downloaded.
fn simulate(
    distro: &Distro,
    cancel: &AtomicBool,
    report: &mut dyn FnMut(Progress),
) -> Result<String, Fail> {
    let steps = 60;
    for i in 1..=steps {
        if cancel.load(AtomicOrdering::Relaxed) {
            return Err(Fail::Cancelled);
        }
        std::thread::sleep(Duration::from_millis(50));
        report(Progress::Downloading {
            done: distro.size * i / steps,
            total: distro.size,
        });
    }
    report(Progress::Unpacking);
    std::thread::sleep(Duration::from_millis(700));
    Ok(distro.version.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checked(s: &mut State) {
        let mut m = Manifest::builtin();
        m.desktop
            .insert(phoecord_loader::supported::OS.into(), "0.1.0.2498".into());
        s.handle(
            Event::Checked {
                manifest: m,
                staged: None,
                partial: 0,
            },
            0.0,
        );
    }

    #[test]
    fn verdicts() {
        let mut s = State::default();
        assert_eq!(s.verdict(Some("0.1.0.2498")), Verdict::Unknown);
        checked(&mut s);
        assert_eq!(s.verdict(Some("0.1.0.2498")), Verdict::Supported);
        assert_eq!(s.verdict(Some("0.1.0.2208")), Verdict::Older);
        assert_eq!(s.verdict(Some("0.1.1.0")), Verdict::Newer);
        assert_eq!(s.verdict(None), Verdict::Unknown);
        assert_eq!(s.verdict(Some("dev")), Verdict::Unknown);
    }

    #[test]
    fn a_cancel_keeps_the_bytes_and_a_bad_hash_drops_them() {
        let mut s = State::default();
        checked(&mut s);
        s.step = Step::Downloading {
            done: 0,
            total: 100,
            started: None,
        };
        s.handle(
            Event::Progress(Progress::Downloading {
                done: 40,
                total: 100,
            }),
            5.0,
        );
        assert!(matches!(
            s.step,
            Step::Downloading {
                done: 40,
                started: Some((5.0, 40)),
                ..
            }
        ));
        s.handle(Event::Staged(Err(Fail::Cancelled)), 6.0);
        assert!(matches!(s.step, Step::Idle));
        assert_eq!(s.partial, 40);
        s.step = Step::Downloading {
            done: 100,
            total: 100,
            started: None,
        };
        s.handle(Event::Staged(Err(Fail::Hash)), 7.0);
        assert_eq!(s.step_fail(), Some(Fail::Hash));
        assert_eq!(s.partial, 0);

        // A failure once the download itself finished (unpacking) leaves nothing on disk to
        // resume from, even though `self.partial` was last set to a real download's bytes.
        s.partial = 100;
        s.step = Step::Unpacking;
        s.handle(Event::Staged(Err(Fail::Other("bad tar".into()))), 8.0);
        assert_eq!(s.step_fail(), Some(Fail::Other("bad tar".into())));
        assert_eq!(s.partial, 0);
    }

    #[test]
    fn install_now_while_discord_runs_waits() {
        let mut s = State::default();
        s.handle(
            Event::Applied(Ok(Applied::Running("0.1.0.2498".into()))),
            0.0,
        );
        assert!(matches!(s.step, Step::Staged { running: true, .. }));
        assert_eq!(
            s.handle(
                Event::Applied(Ok(Applied::Installed("0.1.0.2498".into()))),
                0.0
            ),
            Some("0.1.0.2498".into())
        );
        assert!(!s.busy());
    }

    impl State {
        fn step_fail(&self) -> Option<Fail> {
            match &self.step {
                Step::Failed(f) => Some(f.clone()),
                _ => None,
            }
        }
    }
}
