//! Every other thread of the client held still around a patch, on Linux (task 3.4.3).
//!
//! Windows has `SuspendThread` and `GetThreadContext`; Linux has neither for threads of one's own
//! process. The same effect: each other thread (`/proc/self/task`) is sent a real-time signal with
//! `tgkill`; its handler records the thread's id and instruction pointer, then spins until the
//! round is released. Once every thread signalled has checked in, no thread runs client code, and
//! [`Suspended::any_inside`] can tell whether one was stopped inside a patch site, exactly as on
//! Windows (`hook::Suspended`).
//!
//! - The signal is a real-time one nobody handles (default disposition) when the first round
//!   runs; the handler stays installed afterwards, since a late copy of the signal reaching a
//!   default disposition would end the process. Outside a round it returns at once.
//! - A thread that does not check in within [`ARRIVAL`] (it blocks the signal, say) fails the
//!   round: the others are released and the patch is not made ([`HookError::Suspend`]).
//! - The handler only touches atomics and makes `gettid` / `sched_yield` system calls, all of them
//!   async-signal-safe; it saves and restores `errno`.
//! - Nothing in the window may wait for a lock a stopped thread could hold, `malloc`'s included:
//!   [`super::detour`] prepares everything (the trampoline, the protection to put back) before,
//!   and its patch is two `mprotect` calls and a 5-byte copy.

use crate::hook::HookError;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicI32, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// Most threads one round records; a client with more fails the round instead of guessing.
const MAX_THREADS: usize = 2048;
/// How long the stopping thread waits for every other one to check in.
const ARRIVAL: Duration = Duration::from_secs(1);
/// How long it waits for them to leave the handler once released.
const DEPARTURE: Duration = Duration::from_millis(500);

/// The round in progress, or the last one; 0 before the first.
static ROUND: AtomicU64 = AtomicU64::new(0);
/// The last round released: a handler of a round at or below it returns.
static RELEASED: AtomicU64 = AtomicU64::new(0);
/// Slots taken this round.
static ARRIVED: AtomicUsize = AtomicUsize::new(0);
/// Handlers that left this round.
static DEPARTED: AtomicUsize = AtomicUsize::new(0);
#[allow(clippy::declare_interior_mutable_const)]
const NO_TID: AtomicI32 = AtomicI32::new(0);
#[allow(clippy::declare_interior_mutable_const)]
const NO_IP: AtomicU64 = AtomicU64::new(0);
/// Per slot: the thread that took it (written last, so its instruction pointer is visible).
static TIDS: [AtomicI32; MAX_THREADS] = [NO_TID; MAX_THREADS];
static IPS: [AtomicU64; MAX_THREADS] = [NO_IP; MAX_THREADS];

fn gettid() -> i32 {
    // SAFETY: `gettid` takes no arguments and cannot fail.
    unsafe { libc::syscall(libc::SYS_gettid) as i32 }
}

/// The instruction pointer the interrupted thread will return to.
///
/// # Safety
/// `ctx` is the `ucontext_t` the kernel handed a `SA_SIGINFO` handler.
#[cfg(target_arch = "x86_64")]
unsafe fn interrupted_ip(ctx: *mut libc::c_void) -> u64 {
    // SAFETY: forwarded: a valid `ucontext_t` for the duration of the handler.
    unsafe { (*ctx.cast::<libc::ucontext_t>()).uc_mcontext.gregs[libc::REG_RIP as usize] as u64 }
}

#[cfg(not(target_arch = "x86_64"))]
unsafe fn interrupted_ip(_ctx: *mut libc::c_void) -> u64 {
    0
}

extern "C" fn on_signal(_sig: libc::c_int, _info: *mut libc::siginfo_t, ctx: *mut libc::c_void) {
    // SAFETY: `__errno_location` returns this thread's `errno`, valid for the thread's life.
    let errno = unsafe { libc::__errno_location() };
    // SAFETY: as above.
    let saved = unsafe { *errno };
    let round = ROUND.load(Ordering::Acquire);
    if round != 0 && RELEASED.load(Ordering::Acquire) < round {
        let slot = ARRIVED.fetch_add(1, Ordering::AcqRel);
        if slot < MAX_THREADS {
            // SAFETY: the kernel hands an `SA_SIGINFO` handler its `ucontext_t`.
            IPS[slot].store(unsafe { interrupted_ip(ctx) }, Ordering::Relaxed);
            TIDS[slot].store(gettid(), Ordering::Release);
        }
        while RELEASED.load(Ordering::Acquire) < round {
            std::hint::spin_loop();
            // SAFETY: plain system call, async-signal-safe.
            unsafe { libc::sched_yield() };
        }
        DEPARTED.fetch_add(1, Ordering::AcqRel);
    }
    // SAFETY: as above.
    unsafe { *errno = saved };
}

/// The signal the rounds use, its handler installed on first use; `None` when every candidate
/// is taken by the client.
fn signal() -> Option<libc::c_int> {
    static SIGNAL: OnceLock<Option<libc::c_int>> = OnceLock::new();
    *SIGNAL.get_or_init(|| {
        // glibc keeps the first real-time signals for itself; the next ones are free for use.
        let (low, high) = (libc::SIGRTMIN() + 3, libc::SIGRTMAX() - 1);
        (low..=high).rev().find(|&sig| {
            // SAFETY: `sigaction` with a null new action only reads the current one into `old`,
            // a zeroed plain-data struct.
            let free = unsafe {
                let mut old: libc::sigaction = std::mem::zeroed();
                libc::sigaction(sig, std::ptr::null(), &mut old) == 0
                    && old.sa_sigaction == libc::SIG_DFL
            };
            free && install(sig)
        })
    })
}

fn install(sig: libc::c_int) -> bool {
    // SAFETY: `act` is fully initialised: the handler has the `SA_SIGINFO` signature, every other
    // signal is blocked while it runs (no nested handler on a stopped thread), and interrupted
    // system calls restart.
    unsafe {
        let mut act: libc::sigaction = std::mem::zeroed();
        let handler: extern "C" fn(libc::c_int, *mut libc::siginfo_t, *mut libc::c_void) =
            on_signal;
        act.sa_sigaction = handler as libc::sighandler_t;
        act.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART;
        libc::sigfillset(&mut act.sa_mask);
        libc::sigaction(sig, &act, std::ptr::null_mut()) == 0
    }
}

/// Every other thread of this process, by id; read before the round, so the window allocates
/// nothing for it.
fn other_threads() -> Option<Vec<i32>> {
    let me = gettid();
    let mut out = Vec::new();
    for e in std::fs::read_dir("/proc/self/task").ok()? {
        let tid = e.ok()?.file_name().to_str()?.parse::<i32>().ok()?;
        if tid != me {
            out.push(tid);
        }
    }
    Some(out)
}

/// All other threads of this process held in the handler; released on drop.
pub(crate) struct Suspended {
    round: u64,
    tids: Vec<i32>,
}

impl Suspended {
    /// Stops every other thread. Fails, with every thread running again, when one cannot be
    /// signalled or does not check in.
    pub(crate) fn all_other_threads() -> Result<Suspended, HookError> {
        let sig = signal().ok_or(HookError::Suspend)?;
        let candidates = other_threads().ok_or(HookError::Suspend)?;
        if candidates.len() > MAX_THREADS {
            return Err(HookError::Suspend);
        }
        let round = ROUND.load(Ordering::Acquire) + 1;
        for t in &TIDS {
            t.store(0, Ordering::Relaxed);
        }
        ARRIVED.store(0, Ordering::Release);
        DEPARTED.store(0, Ordering::Release);
        ROUND.store(round, Ordering::Release);
        let mut guard = Suspended {
            round,
            tids: Vec::with_capacity(candidates.len()),
        };
        // SAFETY: plain system call.
        let pid = unsafe { libc::getpid() };
        for tid in candidates {
            // SAFETY: `tgkill` to a thread of our own process with the signal whose handler is
            // installed; a thread that exited meanwhile gives `ESRCH` and is skipped.
            let r = unsafe { libc::syscall(libc::SYS_tgkill, pid, tid, sig) };
            if r == 0 {
                guard.tids.push(tid);
            } else if std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH) {
                return Err(HookError::Suspend);
            }
        }
        let until = Instant::now() + ARRIVAL;
        while !guard.all_in() {
            if Instant::now() >= until {
                // A thread that exited after the signal was sent never checks in: one that is
                // gone from `/proc` is no longer waited for.
                guard
                    .tids
                    .retain(|&t| std::fs::metadata(format!("/proc/self/task/{t}")).is_ok());
                if guard.all_in() {
                    break;
                }
                return Err(HookError::Suspend);
            }
            std::thread::yield_now();
        }
        Ok(guard)
    }

    fn slots(&self) -> usize {
        ARRIVED.load(Ordering::Acquire).min(MAX_THREADS)
    }

    fn all_in(&self) -> bool {
        let n = self.slots();
        self.tids
            .iter()
            .all(|&t| TIDS[..n].iter().any(|s| s.load(Ordering::Acquire) == t))
    }

    /// True if any stopped thread is executing within `span` bytes after one of `sites`.
    pub(crate) fn any_inside(&self, sites: &[usize], span: usize) -> bool {
        let n = self.slots();
        (0..n).any(|i| {
            let tid = TIDS[i].load(Ordering::Acquire);
            if !self.tids.contains(&tid) {
                return false;
            }
            let ip = IPS[i].load(Ordering::Relaxed) as usize;
            sites.iter().any(|&s| ip >= s && ip < s + span)
        })
    }
}

impl Drop for Suspended {
    fn drop(&mut self) {
        RELEASED.store(self.round, Ordering::Release);
        // Waits for the handlers to leave, so the next round's reset never races one of them.
        let arrived = self.slots();
        let until = Instant::now() + DEPARTURE;
        while DEPARTED.load(Ordering::Acquire) < arrived && Instant::now() < until {
            std::hint::spin_loop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    /// Busy threads stop and go on; the counter does not move while they are held.
    #[test]
    fn busy_threads_are_held_and_released() {
        let _serial = crate::hook::serial();
        let stop = Arc::new(AtomicBool::new(false));
        let count = Arc::new(AtomicU64::new(0));
        let workers: Vec<_> = (0..4)
            .map(|_| {
                let (stop, count) = (stop.clone(), count.clone());
                std::thread::spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        count.fetch_add(1, Ordering::Relaxed);
                    }
                })
            })
            .collect();
        while count.load(Ordering::Relaxed) < 1000 {
            std::thread::yield_now();
        }
        for _ in 0..20 {
            let held = Suspended::all_other_threads().expect("every thread checks in");
            let before = count.load(Ordering::Relaxed);
            std::thread::sleep(Duration::from_millis(5));
            assert_eq!(
                count.load(Ordering::Relaxed),
                before,
                "nothing ran while held"
            );
            assert!(!held.any_inside(&[0x10], 16));
            drop(held);
        }
        let after = count.load(Ordering::Relaxed);
        while count.load(Ordering::Relaxed) == after {
            std::thread::yield_now();
        }
        stop.store(true, Ordering::Relaxed);
        for w in workers {
            w.join().unwrap();
        }
    }
}
