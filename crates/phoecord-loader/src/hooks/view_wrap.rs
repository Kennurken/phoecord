//! The generic view-render wrap (task 2.3.10): run PhoeCord code around a Phoenix view's
//! `Render::render`, keyed by [`View`].
//!
//! A surface implements [`ViewHook`] and adds it to a [`ViewHooks`] registry:
//!
//! ```
//! use phoecord_loader::found::View;
//! use phoecord_loader::hooks::view_wrap::{RenderCall, ViewHook, ViewHooks};
//!
//! struct MySurface;
//! impl ViewHook for MySurface {
//!     fn after(&self, call: &RenderCall) {
//!         // The client's render has run: `call.out` holds what it returned.
//!         let _ = call.out;
//!     }
//! }
//!
//! let mut hooks = ViewHooks::new();
//! hooks.add(View::MemberRow, MySurface);
//! assert_eq!(hooks.views(), [View::MemberRow]);
//! ```
//!
//! The loader's one registry is built in its worker (`view_surfaces` in `entry.rs`): a surface
//! adds its callbacks there and never installs a detour itself. `prepare` (Windows x64) puts one
//! inline detour on each hooked view's render, located by
//! [`Scan::view_render`](crate::found::Scan::view_render); a view whose
//! signature misses, or whose prologue the detour refuses, stays off on its own. A view with no
//! callback is not touched.
//!
//! Every view's render takes the same four arguments in Rust's own order, read statically on
//! 0.1.0.2208 (`RowView` and `ProfileView`): the output, the view (`&mut self`), the window and the
//! app context; [`RenderCall`] has them. An older pass of the recon notes had the window and the
//! view the other way round.
//!
//! **Appending a child** is the callback's job, in [`ViewHook::after`]: what a render writes into
//! `out` can differ per view type, and the wrap neither reads nor changes it. The notes do not
//! record it per view, so there is no shared append helper.

use crate::found::View;
use std::sync::Arc;

/// One call of a hooked render, as the client made it. The addresses are valid only until the
/// callback returns, on the client's UI thread; read them through
/// [`Memory`](crate::hooks::abi::Memory), which fails instead of faulting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderCall {
    /// The view being rendered.
    pub view: View,
    /// Where render returns its element. Not yet written in [`ViewHook::before`].
    pub out: usize,
    /// The view itself: render's `&mut self`, its second argument.
    pub state: usize,
    /// `&mut Window`, the third.
    pub window: usize,
    /// `&mut App`.
    pub cx: usize,
}

/// Code a surface runs around one view's render. Both run on the client's UI thread on every
/// redraw: be quick, and never block.
///
/// A panic in either is caught and logged, and turns off every callback of that view for the rest
/// of the run; the client's render runs and returns as without PhoeCord. A panic cannot undo what
/// the callback already wrote, and a bad memory write is not a panic: it crashes the client.
pub trait ViewHook: Send + Sync + 'static {
    /// Before the client's render.
    fn before(&self, _call: &RenderCall) {}
    /// After the client's render wrote [`RenderCall::out`].
    fn after(&self, _call: &RenderCall) {}
}

/// The callbacks of every surface, by view. Several surfaces may hook one view; their callbacks
/// run in the order they were added.
#[derive(Default)]
pub struct ViewHooks {
    list: Vec<(View, Arc<dyn ViewHook>)>,
}

impl ViewHooks {
    pub fn new() -> ViewHooks {
        ViewHooks::default()
    }

    /// Runs `hook` around every render of `view`.
    pub fn add(&mut self, view: View, hook: impl ViewHook) {
        self.list.push((view, Arc::new(hook)));
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Drops the callbacks of the views `skip` names.
    pub fn skip(&mut self, skip: impl Fn(View) -> bool) {
        self.list.retain(|(view, _)| !skip(*view));
    }

    /// The views with a callback, each once, in the order first added.
    pub fn views(&self) -> Vec<View> {
        let mut views = Vec::new();
        for (view, _) in &self.list {
            if !views.contains(view) {
                views.push(*view);
            }
        }
        views
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub use install::{Render, prepare};

#[cfg(all(windows, target_arch = "x86_64"))]
mod install {
    use super::{RenderCall, ViewHook, ViewHooks};
    use crate::found::View;
    use crate::hook::HookSet;
    use crate::hooks::guard::{Breaker, LogFn};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, OnceLock};

    /// Windows x64: a view's `render(out, self, window, cx)`, which returns what the client's
    /// function leaves in `rax` (its `out`), and a fifth and sixth argument on the stack for a
    /// hooked function that takes them (the roles section's builder, P.1; the chat input's
    /// button row, whose window and context are its fifth and sixth).
    ///
    /// Every detour takes and passes on both: under the Windows x64 convention they are the
    /// caller's stack words past the four home slots, which are there whether or not the caller
    /// meant them, and a render of four arguments never reads them.
    pub type Render =
        unsafe extern "C-unwind" fn(usize, usize, usize, usize, usize, usize) -> usize;

    struct Wrap {
        view: View,
        hooks: Vec<Arc<dyn ViewHook>>,
        breaker: Breaker,
        log: LogFn,
    }

    impl Wrap {
        fn run(&self, call: &RenderCall, step: fn(&dyn ViewHook, &RenderCall)) {
            self.breaker.guard(
                &self.log,
                || (),
                || {
                    for hook in &self.hooks {
                        step(hook.as_ref(), call);
                    }
                },
            );
        }
    }

    /// What one view's detour works with.
    struct Slot {
        /// Entry of the relocated original render.
        original: AtomicUsize,
        wrap: OnceLock<Wrap>,
    }

    /// Room for every [`View`]; a view's slot is its place in [`View::ALL`].
    const SLOTS_LEN: usize = 32;
    const _: () = assert!(View::ALL.len() <= SLOTS_LEN);

    static SLOTS: [Slot; SLOTS_LEN] = [const {
        Slot {
            original: AtomicUsize::new(0),
            wrap: OnceLock::new(),
        }
    }; SLOTS_LEN];

    macro_rules! entries {
        ($($slot:literal)*) => { [$(entry::<$slot> as Render),*] };
    }

    /// One detour per slot: a render's arguments do not say which view it is.
    static ENTRIES: [Render; SLOTS_LEN] = entries!(
        0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31
    );

    /// The detour of the view in slot `SLOT`: the callbacks around the original render. The
    /// callbacks never unwind (they run under the view's breaker); the original unwinds through
    /// this frame as it would without it.
    ///
    /// # Safety
    /// Called only as the replacement of the render [`prepare`] put in that slot.
    unsafe extern "C-unwind" fn entry<const SLOT: usize>(
        out: usize,
        state: usize,
        window: usize,
        cx: usize,
        fifth: usize,
        sixth: usize,
    ) -> usize {
        let slot = &SLOTS[SLOT];
        // SAFETY: `prepare` stored the trampoline of this slot's target before the detour could
        // be installed; it has the target's signature.
        let original: Render =
            unsafe { std::mem::transmute(slot.original.load(Ordering::Acquire)) };
        let wrap = slot.wrap.get();
        let call = wrap.map(|wrap| RenderCall {
            view: wrap.view,
            out,
            state,
            window,
            cx,
        });
        if let (Some(wrap), Some(call)) = (wrap, &call) {
            wrap.run(call, |hook, call| hook.before(call));
        }
        // SAFETY: the client's own call, with the arguments it made it with.
        let ret = unsafe { original(out, state, window, cx, fifth, sixth) };
        if let (Some(wrap), Some(call)) = (wrap, &call) {
            wrap.run(call, |hook, call| hook.after(call));
        }
        ret
    }

    /// Prepares one detour for each view of `hooks`, at the address `locate` gives for it (not
    /// active until the set is installed). Each view stands alone: a locator miss or a target the
    /// detour refuses turns off only that view. Returns what happened to each, in the order of
    /// [`ViewHooks::views`]. A view is prepared once per process.
    ///
    /// # Safety
    /// Every address `locate` returns must be the entry of that view's `Render::render` (or a
    /// function with the signature [`Render`]) in this process.
    pub unsafe fn prepare(
        set: &mut HookSet,
        hooks: ViewHooks,
        mut locate: impl FnMut(View) -> Result<usize, String>,
        log: &LogFn,
    ) -> Vec<(View, Result<(), String>)> {
        hooks
            .views()
            .into_iter()
            .map(|view| {
                let of_view = hooks
                    .list
                    .iter()
                    .filter(|(v, _)| *v == view)
                    .map(|(_, hook)| hook.clone())
                    .collect();
                let result = locate(view).and_then(|target| {
                    // SAFETY: forwarded from the caller's contract.
                    unsafe { prepare_one(set, view, target, of_view, log.clone()) }
                });
                (view, result)
            })
            .collect()
    }

    /// # Safety
    /// As [`prepare`], for the one `target`.
    unsafe fn prepare_one(
        set: &mut HookSet,
        view: View,
        target: usize,
        hooks: Vec<Arc<dyn ViewHook>>,
        log: LogFn,
    ) -> Result<(), String> {
        let index = View::ALL
            .iter()
            .position(|v| *v == view)
            .ok_or("the view is not in View::ALL")?;
        let slot = &SLOTS[index];
        if slot.wrap.get().is_some() {
            return Err("the render is already wrapped".into());
        }
        // SAFETY: forwarded from the caller's contract; the entry has the target's signature and
        // calls the original with the same arguments.
        let hook = unsafe { set.add(target as *const (), ENTRIES[index] as *const ()) }
            .map_err(|e| e.to_string())?;
        // Both stored before the set is installed, so the entry never runs without them.
        slot.original
            .store(hook.original() as usize, Ordering::Release);
        slot.wrap
            .set(Wrap {
                view,
                hooks,
                breaker: Breaker::new(view.signature()),
                log,
            })
            .map_err(|_| "the render is already wrapped".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Nothing;
    impl ViewHook for Nothing {}

    #[test]
    fn the_registry_names_each_hooked_view_once() {
        let mut hooks = ViewHooks::new();
        assert!(hooks.is_empty());
        hooks.add(View::MemberRow, Nothing);
        hooks.add(View::Composer, Nothing);
        hooks.add(View::MemberRow, Nothing);
        assert!(!hooks.is_empty());
        assert_eq!(hooks.views(), [View::MemberRow, View::Composer]);
    }
}

#[cfg(all(test, windows, target_arch = "x86_64"))]
mod detour_tests {
    use super::*;
    use crate::hook::HookSet;
    use crate::hooks::guard::LogFn;
    use std::hint::black_box;
    use std::sync::Mutex;

    // Each test uses views of its own: a view is prepared once per process.

    type Journal = Arc<Mutex<Vec<String>>>;

    fn note(journal: &Journal, line: String) {
        journal.lock().unwrap().push(line);
    }

    fn take(journal: &Journal) -> Vec<String> {
        std::mem::take(&mut journal.lock().unwrap())
    }

    fn logger(journal: &Journal) -> LogFn {
        let journal = journal.clone();
        Arc::new(move |line: &str| note(&journal, line.into()))
    }

    /// A callback that writes down what it saw; it panics before the render when `panics`.
    struct Recorder {
        name: &'static str,
        journal: Journal,
        panics: bool,
    }

    impl Recorder {
        fn new(name: &'static str, journal: &Journal) -> Recorder {
            Recorder {
                name,
                journal: journal.clone(),
                panics: false,
            }
        }
    }

    impl ViewHook for Recorder {
        fn before(&self, call: &RenderCall) {
            note(
                &self.journal,
                format!("{} before {:?}", self.name, call.view),
            );
            assert!(!self.panics, "boom");
        }

        fn after(&self, call: &RenderCall) {
            // SAFETY: the tests pass a valid buffer as `out`.
            let out = unsafe { *(call.out as *const usize) };
            note(
                &self.journal,
                format!(
                    "{} after out={out} state={} window={} cx={}",
                    self.name, call.state, call.window, call.cx
                ),
            );
        }
    }

    // Stand-ins with a render's ABI: they write their output and return its address.
    macro_rules! stand_in {
        ($name:ident, $base:literal) => {
            #[inline(never)]
            unsafe extern "C-unwind" fn $name(
                out: usize,
                state: usize,
                window: usize,
                cx: usize,
                fifth: usize,
                sixth: usize,
            ) -> usize {
                // SAFETY: the test passes a valid buffer.
                unsafe {
                    (out as *mut usize)
                        .write(black_box($base + state + window + cx + fifth + 100 * sixth))
                };
                out
            }
        };
    }
    stand_in!(composer, 1000);
    stand_in!(panel, 2000);
    stand_in!(viewer, 3000);
    stand_in!(tile, 4000);

    /// Calls `render` and returns what it wrote; it must return its output's address.
    fn render(render: Render) -> usize {
        let mut out = 0usize;
        let at = &raw mut out as usize;
        // The second argument is the view, the third the window.
        // SAFETY: `out` is a valid buffer for every stand-in.
        let back = unsafe { black_box(render)(at, 1, 2, 3, 0, 0) };
        assert_eq!(back, at);
        out
    }

    /// As [`render`], with a fifth and a sixth argument.
    fn render_with(render: Render, fifth: usize, sixth: usize) -> usize {
        let mut out = 0usize;
        let at = &raw mut out as usize;
        // SAFETY: `out` is a valid buffer for every stand-in.
        unsafe { black_box(render)(at, 1, 2, 3, fifth, sixth) };
        out
    }

    #[test]
    fn callbacks_run_around_the_render_in_the_order_added() {
        let journal = Journal::default();
        let mut hooks = ViewHooks::new();
        hooks.add(View::Composer, Recorder::new("a", &journal));
        hooks.add(View::Composer, Recorder::new("b", &journal));
        let mut set = HookSet::new();
        // SAFETY: the target is a function of this test with a render's ABI.
        let results = unsafe {
            prepare(
                &mut set,
                hooks,
                |_| Ok(composer as Render as usize),
                &logger(&journal),
            )
        };
        assert_eq!(results, [(View::Composer, Ok(()))]);
        set.install_all().unwrap();
        assert_eq!(render(composer), 1006);
        assert_eq!(
            take(&journal),
            [
                "a before Composer",
                "b before Composer",
                "a after out=1006 state=1 window=2 cx=3",
                "b after out=1006 state=1 window=2 cx=3",
            ]
        );
        // The fifth and sixth arguments (on the stack) reach the original through the detour.
        assert_eq!(render_with(composer, 40, 5), 1546);
        take(&journal);
        set.uninstall_all().unwrap();
        assert_eq!(render(composer), 1006);
        assert!(take(&journal).is_empty());
    }

    #[test]
    fn a_panic_turns_off_only_its_view_and_the_render_still_runs() {
        let journal = Journal::default();
        let mut hooks = ViewHooks::new();
        hooks.add(
            View::AccountPanel,
            Recorder {
                panics: true,
                ..Recorder::new("bad", &journal)
            },
        );
        hooks.add(View::MediaViewer, Recorder::new("good", &journal));
        let mut set = HookSet::new();
        // SAFETY: both targets are functions of this test with a render's ABI.
        unsafe {
            prepare(
                &mut set,
                hooks,
                |view| {
                    Ok(match view {
                        View::AccountPanel => panel as Render as usize,
                        _ => viewer as Render as usize,
                    })
                },
                &logger(&journal),
            );
        }
        set.install_all().unwrap();
        assert_eq!(render(panel), 2006);
        let lines = take(&journal);
        assert_eq!(lines.len(), 2, "no `after`: {lines:?}");
        assert_eq!(lines[0], "bad before AccountPanel");
        assert!(
            lines[1].contains("account_panel_render") && lines[1].contains("boom"),
            "{lines:?}"
        );
        assert_eq!(render(panel), 2006);
        assert!(take(&journal).is_empty(), "the view stays off");
        assert_eq!(render(viewer), 3006);
        assert_eq!(take(&journal).len(), 2);
        set.uninstall_all().unwrap();
    }

    #[test]
    fn a_miss_or_a_refused_target_turns_off_only_its_view() {
        // Not code: retour refuses it.
        static NOT_CODE: [u8; 64] = [0; 64];
        let journal = Journal::default();
        let mut hooks = ViewHooks::new();
        for view in [View::Video, View::Rail, View::RailTile] {
            hooks.add(view, Recorder::new("r", &journal));
        }
        let mut set = HookSet::new();
        let locate = |view| match view {
            View::Video => Err("video_view_render: no signature for this build".to_string()),
            View::Rail => Ok(NOT_CODE.as_ptr() as usize),
            _ => Ok(tile as Render as usize),
        };
        // SAFETY: the one executable target is a function of this test with a render's ABI.
        let results = unsafe { prepare(&mut set, hooks, locate, &logger(&journal)) };
        assert_eq!(
            results[0],
            (
                View::Video,
                Err("video_view_render: no signature for this build".to_string())
            )
        );
        assert!(matches!(results[1], (View::Rail, Err(_))), "{results:?}");
        assert_eq!(results[2], (View::RailTile, Ok(())));
        assert_eq!(set.len(), 1);
        set.install_all().unwrap();
        assert_eq!(render(tile), 4006);
        assert_eq!(take(&journal).len(), 2);

        // A view is prepared once: a second registry cannot replace its callbacks.
        let mut again = ViewHooks::new();
        again.add(View::RailTile, Recorder::new("late", &journal));
        // SAFETY: as above.
        let results = unsafe { prepare(&mut set, again, locate, &logger(&journal)) };
        assert!(
            matches!(results[0], (View::RailTile, Err(_))),
            "{results:?}"
        );
        set.uninstall_all().unwrap();
    }
}
