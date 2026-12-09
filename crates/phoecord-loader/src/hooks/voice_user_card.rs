//! CallTimer's hover card on a voice user (task P.25): an inline hook on the function that builds
//! a voice user's row under a voice channel (`voice_user_row`). It is not a view's render: the
//! channel list calls it for each row. It calls through and then puts the card
//! ([`crate::hooks::call_timer::user_card`]) over the element the builder wrote, which is the
//! whole of `out`.
//!
//! The third argument is a flag and, when it is set, the fourth is taken to be the row's user id.
//! A card is drawn only for an id the `call_timer` plugin has a join time for, so a fourth
//! argument that is something else draws nothing.
//!
//! **Static on 0.1.0.2498; not run on Phoenix** (2.5.1): that the fourth argument is the user id,
//! that the card takes on the builder's `out`, and whether its time moves while the pointer rests
//! (nothing here asks for a frame). With `PHOECORD_RE_VOICE_ROW=1` the hook also logs what it
//! was called with ([`probe_line`]), which is how the first of those is checked.

use crate::hooks::abi::Memory;
use crate::hooks::call_timer::user_card;
use crate::hooks::element::Builders;
use crate::ui::call_timer::Format;
use std::time::Duration;

/// The environment variable that turns the argument log on.
pub const PROBE_VAR: &str = "PHOECORD_RE_VOICE_ROW";
/// The word read behind the fifth argument.
const ARG5_AT: usize = 0x48;
/// The words of the sixth argument's struct.
const ARG6_WORDS: usize = 5;
/// The most users the argument log names.
pub const PROBE_MAX: usize = 100;

/// The row's user, from the flag and the fourth argument.
pub fn row_user(flag: usize, key: usize) -> Option<u64> {
    ((flag & 0xff) != 0 && key != 0).then_some(key as u64)
}

/// Draws the card over the row at `out` when `elapsed` knows the row's user.
///
/// # Safety
/// As [`user_card`]: the builders are the client's own, `out` the element the row builder has
/// just written, and this runs on the thread that built it.
pub unsafe fn decorate(
    builders: &Builders,
    mem: &dyn Memory,
    out: usize,
    (flag, key): (usize, usize),
    elapsed: impl Fn(u64) -> Option<Duration>,
    format: Format,
) {
    let Some(time) = row_user(flag, key).and_then(elapsed) else {
        return;
    };
    // SAFETY: forwarded. A refusal leaves the row as the client drew it.
    let _ = unsafe { user_card(builders, mem, out, time, format) };
}

/// One line of the argument log: the flag, the fourth argument, whether the plugin has seen that
/// id in a voice channel (and which), the word at the fifth argument's `+0x48` and the sixth
/// argument's first words.
pub fn probe_line(
    mem: &dyn Memory,
    flag: usize,
    key: usize,
    arg5: usize,
    arg6: usize,
    channel: Option<u64>,
) -> String {
    let word = |at: Option<usize>| match at.and_then(|at| mem.word(at)) {
        Some(w) => format!("{w:#x}"),
        None => "?".into(),
    };
    let words: Vec<String> = (0..ARG6_WORDS)
        .map(|i| word(arg6.checked_add(8 * i)))
        .collect();
    let seen = match channel {
        Some(channel) => format!("yes channel={channel}"),
        None => "no".into(),
    };
    format!(
        "voice row probe: r8={} r9={key} in_voice={seen} arg5+0x48={} arg6=[{}]",
        flag & 0xff,
        word(arg5.checked_add(ARG5_AT)),
        words.join(" ")
    )
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub use install::prepare;

#[cfg(all(windows, target_arch = "x86_64"))]
mod install {
    use super::*;
    use crate::hook::{HookError, HookSet};
    use crate::hooks::detour::ProcessMemory;
    use crate::hooks::guard::LogFn;
    use std::collections::HashSet;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Mutex, OnceLock, PoisonError};

    /// Windows x64: the row builder takes four registers and at least five stack words. Twelve
    /// words are passed on, so that none it reads is lost; the spare ones are the caller's own
    /// stack, which it never looks at.
    type RowFn = unsafe extern "C-unwind" fn(
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
    ) -> usize;

    struct State {
        builders: Builders,
        format: Format,
        log: LogFn,
        /// The ids already logged; `None` when the argument log is off.
        probed: Option<Mutex<HashSet<usize>>>,
    }

    static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
    static STATE: OnceLock<State> = OnceLock::new();

    /// Prepares the hook over the row builder at `target`; the caller installs the set.
    ///
    /// # Safety
    /// `target` must be the entry of the voice user row builder, located by its signature, and
    /// `builders` (with text, styling and layout) the client's own functions.
    pub unsafe fn prepare(
        set: &mut HookSet,
        target: usize,
        builders: Builders,
        format: Format,
        probe: bool,
        log: LogFn,
    ) -> Result<(), HookError> {
        let _ = STATE.set(State {
            builders,
            format,
            log,
            probed: probe.then(Mutex::default),
        });
        // SAFETY: forwarded from the caller's contract; `row` has the ABI of the function it
        // covers and passes its arguments on unchanged.
        let hook = unsafe { set.add(target as *const (), row as RowFn as *const ()) }?;
        ORIGINAL.store(hook.original() as usize, Ordering::Release);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    unsafe extern "C-unwind" fn row(
        out: usize,
        a2: usize,
        flag: usize,
        key: usize,
        a5: usize,
        a6: usize,
        a7: usize,
        a8: usize,
        a9: usize,
        a10: usize,
        a11: usize,
        a12: usize,
    ) -> usize {
        // Before the call: the builder may consume what the arguments point at.
        let _ = std::panic::catch_unwind(|| probe(flag, key, a5, a6));
        // SAFETY: the trampoline stored before install, called with the arguments given here.
        let returned = unsafe {
            let original: RowFn = std::mem::transmute(ORIGINAL.load(Ordering::Acquire));
            original(out, a2, flag, key, a5, a6, a7, a8, a9, a10, a11, a12)
        };
        let _ = std::panic::catch_unwind(|| card(out, flag, key));
        returned
    }

    fn probe(flag: usize, key: usize, arg5: usize, arg6: usize) {
        let Some(state) = STATE.get() else {
            return;
        };
        let Some(probed) = &state.probed else {
            return;
        };
        {
            let mut probed = probed.lock().unwrap_or_else(PoisonError::into_inner);
            if probed.len() >= PROBE_MAX || !probed.insert(key) {
                return;
            }
        }
        let channel = phoecord_plugins::call_timer::shared_call().channel_of(key as u64);
        (state.log)(&probe_line(&ProcessMemory, flag, key, arg5, arg6, channel));
    }

    fn card(out: usize, flag: usize, key: usize) {
        let Some(state) = STATE.get() else {
            return;
        };
        // Switched off while running: the plugin no longer hears who leaves.
        let enabled = crate::start::engine()
            .map(|e| e.cfg().is_enabled(crate::ui::call_timer::ID))
            .unwrap_or(true);
        if !enabled {
            return;
        }
        let call = phoecord_plugins::call_timer::shared_call();
        // SAFETY: `prepare`'s contract: the builders are the client's own, and the original has
        // just written the row's element to `out`, on this thread.
        unsafe {
            decorate(
                &state.builders,
                &ProcessMemory,
                out,
                (flag, key),
                |user| call.in_channel(user),
                state.format,
            )
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::element::stand_in;
    use std::collections::HashMap;

    const ORIGINAL: [u64; 4] = [0x11, 0x22, 0x33, 0];
    const USER: u64 = 1_315_719_335_662_190_733;

    #[derive(Default)]
    struct Words(HashMap<usize, u64>);
    impl Memory for Words {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            buf.chunks_mut(8).enumerate().all(|(i, chunk)| {
                self.0.get(&(addr + i * 8)).is_some_and(|w| {
                    chunk.copy_from_slice(&w.to_le_bytes()[..chunk.len()]);
                    true
                })
            })
        }
    }

    fn run(flag: usize, key: u64) -> ([u64; 4], Vec<stand_in::Call>) {
        let mut out = ORIGINAL;
        let at = (&raw mut out) as usize;
        let mut words = Words::default();
        for (i, w) in ORIGINAL.into_iter().enumerate() {
            words.0.insert(at + i * 8, w);
        }
        stand_in::take();
        // SAFETY: the stand-in builders over this test's buffer.
        unsafe {
            decorate(
                &stand_in::BUILDERS,
                &words,
                at,
                (flag, key as usize),
                |user| (user == USER).then(|| Duration::from_secs(65)),
                Format::Stopwatch,
            )
        };
        (out, stand_in::take())
    }

    #[test]
    fn the_row_of_a_user_with_a_time_gets_the_card_over_its_whole_element() {
        // The flag is a byte: what is above it in the register does not matter.
        let (out, calls) = run(0xff00 | 1, USER);
        assert_ne!(out, ORIGINAL);
        assert!(
            calls
                .iter()
                .any(|c| matches!(c, stand_in::Call::Text { text, .. } if text == "05"))
        );
    }

    #[test]
    fn nothing_is_built_without_the_flag_or_a_known_user() {
        for (flag, key) in [(0, USER), (0x100, USER), (1, 0), (1, USER + 1)] {
            let (out, calls) = run(flag, key);
            assert_eq!(out, ORIGINAL, "{flag} {key}");
            assert!(calls.is_empty());
        }
    }

    #[test]
    fn the_argument_log_names_what_is_needed_and_marks_what_does_not_read() {
        let mut words = Words::default();
        words.0.insert(0x1000 + 0x48, 0xabc);
        words.0.insert(0x2000, 7);
        assert_eq!(
            probe_line(&words, 1, 42, 0x1000, 0x2000, Some(9)),
            "voice row probe: r8=1 r9=42 in_voice=yes channel=9 arg5+0x48=0xabc \
             arg6=[0x7 ? ? ? ?]"
        );
        assert!(probe_line(&words, 1, 42, 0, 0, None).contains("in_voice=no arg5+0x48=?"));
    }
}
