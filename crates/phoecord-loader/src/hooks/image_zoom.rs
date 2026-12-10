//! ImageZoom on the client's own media viewer (task 2.3.18): a callback on `Viewer`'s render
//! ([`View::MediaViewer`](crate::found::View::MediaViewer), through the view wrap) that reads the
//! viewer's zoom and pan (and the mouse, where that is known), asks
//! [`Session::step`](crate::ui::image_zoom::Session::step) what to change and writes the zoom
//! back, before the client's render, so the frame shows it.
//!
//! The offsets are per build ([`for_build`]); only 0.1.0.2498 has them, from live probes of the
//! viewer (`phoecord-recon`, `re-2-3-18-viewer-2498-2026-12-08.md` §1, §6, §7, §8). Two facts are
//! per build, each one field of [`ViewerLayout`], both confirmed on 0.1.0.2498 by probe v7 (§8):
//! - [`ViewerLayout::window_mouse`]: where the window keeps the mouse (`Window+0x3d58`, two `f32`
//!   in logical px; it matched the OS cursor on 237 of 240 viewer renders and the drag's mouse on
//!   all of them). `None` reads no mouse;
//! - [`ViewerLayout::zoom_writable`]: whether a zoom written from outside is taken by the client
//!   (1.5 written before a render stayed for the 30 renders after it). `false` writes nothing.
//!
//! With `zoom_writable` off the callback can change nothing, so the loader does not register it
//! ([`wanted`]). The writes are the kept zoom of `saveZoomValues` (a new opening at fit starts at
//! the zoom last left) and the wheel's zoom.
//!
//! The wheel: on the first render the callback puts a `WH_GETMESSAGE` hook on its own thread,
//! the client's window thread ([`message_hook`]). Each `WM_MOUSEWHEEL` the client takes off its
//! queue is offered to [`WHEEL`]; one it takes (the viewer rendered within the last second, no
//! button held) is turned into a mouse move at the same point, so the client neither pans nor
//! zooms by it but still renders, and that render zooms by the turn. Not run live yet: whether
//! the client's queue is read by `GetMessage`/`PeekMessage` (so the hook sees it) and whether a
//! mouse move makes the viewer render are the two things to confirm.
//!
//! The lens: while the left button is held in the client's focused window (`GetAsyncKeyState`
//! on the render's thread, [`crate::lens_window::left_held_here`]), the render passes
//! `held: true`; the wheel then sizes the lens (the message hook takes it with only the left
//! button down), and the lens the session asks for is armed in [`crate::lens_window`], a window
//! of PhoeCord's own that follows the cursor until the button is let go. Not run live yet.

use crate::hooks::guard::LogFn;
use crate::hooks::theme::MemoryWrite;
use crate::hooks::view_wrap::{RenderCall, ViewHook};
use crate::ui::image_zoom::{Decision, Point, Seen, Session, Settings, WheelInbox};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// Where one build keeps what the callback reads and writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewerLayout {
    /// `Viewer`'s zoom (`f32`, `1.0` fits the picture). Its neighbour `+0x4bc` holds `1.25`,
    /// likely the step; the drag's start and mouse (`+0x4ac`, `+0x4b4`, `NaN` until the first
    /// press) are not read.
    pub zoom: usize,
    /// `Viewer`'s pan (two `f32`, x then y, logical px).
    pub pan: usize,
    /// The mouse in `Window` (two `f32`, logical px), once confirmed during this render.
    pub window_mouse: Option<usize>,
    /// Whether a zoom written into the viewer is known to be taken.
    pub zoom_writable: bool,
}

/// 0.1.0.2498 (live probe, 2026-12-08).
pub const LAYOUT_2498: ViewerLayout = ViewerLayout {
    zoom: 0x4c0,
    pan: 0x490,
    // Probe v7 (recon §8): the OS cursor's position during the viewer's render.
    window_mouse: Some(0x3d58),
    // Probe v7 (recon §8): a zoom written before the render stays.
    zoom_writable: true,
};

/// The layout of the build `file_version` (`None` for a build nobody read).
pub fn for_build(file_version: Option<&str>) -> Option<ViewerLayout> {
    match file_version? {
        "0.1.0.2498" => Some(LAYOUT_2498),
        _ => structural_layout(),
    }
}

/// The layout decoded from the running build's code (2.0.x Stable and Canary): the zoom and pan
/// the viewer's render reads right after their animation ids, the mouse the window's tooltip code
/// reads. Writing the zoom is taken as on 0.1.0.2498, where the same render reads the same field
/// every frame (probe v7); not confirmed live on these builds.
fn structural_layout() -> Option<ViewerLayout> {
    let found = crate::structural::layouts()?.viewer_layout.as_ref().ok()?;
    Some(ViewerLayout {
        zoom: found.zoom,
        pan: found.pan,
        window_mouse: Some(found.window_mouse),
        zoom_writable: true,
    })
}

/// Whether the callback has anything to do on `layout`: today only writing the zoom changes
/// anything (the kept zoom of `saveZoomValues`; the wheel once it has a source).
pub fn wanted(layout: &ViewerLayout) -> bool {
    layout.zoom_writable
}

/// The wheel turns the message hook took, for the viewer's next render.
pub static WHEEL: Mutex<WheelInbox> = Mutex::new(WheelInbox::new());

/// Milliseconds on one process-wide clock, for [`WheelInbox`].
pub fn now_ms() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let start = START.get_or_init(std::time::Instant::now);
    u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// The callback on `Viewer`'s render.
pub struct ViewerZoom<M> {
    mem: M,
    /// Where the wheel's turns wait ([`WHEEL`]; a test's own in tests).
    inbox: &'static Mutex<WheelInbox>,
    /// Whether the render puts the message hook on its thread (off in tests).
    hook_messages: bool,
    layout: ViewerLayout,
    settings: Settings,
    session: Mutex<Session>,
    /// Cleared by the first refused write: the field is not where the layout says.
    writes: AtomicBool,
    log: LogFn,
}

impl<M: MemoryWrite> ViewerZoom<M> {
    pub fn new(mem: M, layout: ViewerLayout, settings: Settings, log: LogFn) -> ViewerZoom<M> {
        ViewerZoom {
            mem,
            inbox: &WHEEL,
            hook_messages: true,
            layout,
            settings,
            session: Mutex::new(Session::new()),
            writes: AtomicBool::new(layout.zoom_writable),
            log,
        }
    }

    /// Reads its wheel turns from `inbox` and puts no message hook (tests).
    pub fn with_inbox(mut self, inbox: &'static Mutex<WheelInbox>) -> ViewerZoom<M> {
        self.inbox = inbox;
        self.hook_messages = false;
        self
    }

    fn f32_at(&self, addr: usize) -> Option<f32> {
        let mut b = [0u8; 4];
        self.mem.read(addr, &mut b).then(|| f32::from_le_bytes(b))
    }

    fn pair_at(&self, addr: usize) -> Option<(f32, f32)> {
        Some((self.f32_at(addr)?, self.f32_at(addr.checked_add(4)?)?))
    }

    /// What the viewer shows now, `None` when its fields cannot be read.
    pub fn read(&self, call: &RenderCall) -> Option<Seen> {
        let zoom = self.f32_at(call.state.checked_add(self.layout.zoom)?)?;
        let pan = self.pair_at(call.state.checked_add(self.layout.pan)?)?;
        let mouse = self
            .layout
            .window_mouse
            .and_then(|at| self.pair_at(call.window.checked_add(at)?))
            .map(|(x, y)| Point { x, y });
        Some(Seen {
            zoom,
            pan,
            mouse,
            // Filled from the inbox by the render (`before`).
            wheel: None,
            held: false,
        })
    }

    /// Writes what `decision` changes, if writes are on. Returns whether it wrote.
    pub fn apply(&self, call: &RenderCall, decision: &Decision) -> bool {
        if !self.writes.load(Ordering::Acquire) {
            return false;
        }
        let mut wrote = false;
        let mut put = |at: usize, value: f32| {
            let ok = call
                .state
                .checked_add(at)
                .is_some_and(|addr| self.mem.write_u32(addr, value.to_bits()));
            if !ok && self.writes.swap(false, Ordering::AcqRel) {
                (self.log)(&format!(
                    "image zoom: writes off (the viewer's field at +{at:#x} refused a write)"
                ));
            }
            wrote |= ok;
            ok
        };
        if let Some(zoom) = decision.zoom
            && put(self.layout.zoom, zoom)
            && let Some((x, y)) = decision.pan
        {
            let _ = put(self.layout.pan, x) && put(self.layout.pan + 4, y);
        }
        wrote
    }
}

impl<M: MemoryWrite + Send + Sync + 'static> ViewHook for ViewerZoom<M> {
    fn before(&self, call: &RenderCall) {
        if self.hook_messages {
            message_hook::install_once(&self.log);
        }
        let Some(mut seen) = self.read(call) else {
            return;
        };
        {
            let now = now_ms();
            let mut inbox = self.inbox.lock().unwrap_or_else(|e| e.into_inner());
            seen.wheel = inbox.take(now);
            inbox.rendered(now);
        }
        let held = crate::lens_window::left_held_here();
        seen.held = held.is_some();
        let decision = self.session.lock().unwrap_or_else(|e| e.into_inner()).step(
            &self.settings,
            call.state,
            &seen,
        );
        match (decision.lens, held) {
            (Some(lens), Some(dpi)) => crate::lens_window::show(crate::lens_window::Spec {
                side: crate::lens_window::physical(lens.rect.width, dpi),
                magnification: lens.magnification,
                square: lens.square,
                nearest: lens.nearest,
            }),
            _ => crate::lens_window::hide(),
        }
        self.apply(call, &decision);
    }
}

/// The `WH_GETMESSAGE` hook that hands the viewer its wheel turns (Windows only).
pub mod message_hook {
    use crate::hooks::guard::LogFn;

    /// Puts the hook on the calling thread, once per process; logs a failure once.
    pub fn install_once(log: &LogFn) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            if let Err(e) = install() {
                log(&format!("image zoom: no wheel ({e})"));
            }
        });
    }

    #[cfg(windows)]
    fn install() -> Result<(), String> {
        use windows_sys::Win32::System::Threading::GetCurrentThreadId;
        use windows_sys::Win32::UI::WindowsAndMessaging::{SetWindowsHookExW, WH_GETMESSAGE};
        // SAFETY: a thread hook of this process's own code on this thread: no module handle.
        let hook = unsafe {
            SetWindowsHookExW(
                WH_GETMESSAGE,
                Some(get_message),
                std::ptr::null_mut(),
                GetCurrentThreadId(),
            )
        };
        if hook.is_null() {
            return Err(format!(
                "the message hook was refused: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(())
    }

    #[cfg(not(windows))]
    fn install() -> Result<(), String> {
        Err("not Windows".into())
    }

    /// Offers each removed `WM_MOUSEWHEEL` to [`super::WHEEL`]; a taken one becomes a mouse
    /// move at the same point.
    #[cfg(windows)]
    unsafe extern "system" fn get_message(
        code: i32,
        wparam: windows_sys::Win32::Foundation::WPARAM,
        lparam: windows_sys::Win32::Foundation::LPARAM,
    ) -> windows_sys::Win32::Foundation::LRESULT {
        use windows_sys::Win32::Foundation::POINT;
        use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CallNextHookEx, HC_ACTION, MSG, PM_REMOVE, WM_MOUSEMOVE, WM_MOUSEWHEEL,
        };
        // MK_RBUTTON | MK_MBUTTON | MK_XBUTTON1 | MK_XBUTTON2: with one of these held the wheel
        // stays the client's. The left button (`MK_LBUTTON`) is the lens's: the wheel sizes it.
        const BUTTONS: usize = 0x0002 | 0x0010 | 0x0020 | 0x0040;
        let removed = wparam == PM_REMOVE as usize;
        if code == HC_ACTION as i32 && removed && lparam != 0 {
            let msg = lparam as *mut MSG;
            // SAFETY: for `HC_ACTION` the system passes the message about to be returned.
            let m = unsafe { &mut *msg };
            if m.message == WM_MOUSEWHEEL {
                let keys = m.wParam & 0xffff;
                let raw = ((m.wParam >> 16) & 0xffff) as u16 as i16;
                let taken = super::WHEEL
                    .try_lock()
                    .is_ok_and(|mut inbox| inbox.offer(super::now_ms(), raw, keys & BUTTONS != 0));
                if taken {
                    // The wheel's point is on the screen; a mouse move's is in the client area.
                    let mut p = POINT {
                        x: i32::from((m.lParam & 0xffff) as u16 as i16),
                        y: i32::from(((m.lParam >> 16) & 0xffff) as u16 as i16),
                    };
                    // SAFETY: `m.hwnd` is the message's window; `p` is a local.
                    unsafe { ScreenToClient(m.hwnd, &mut p) };
                    m.message = WM_MOUSEMOVE;
                    m.wParam = keys;
                    m.lParam = ((p.y as u16 as isize) << 16) | (p.x as u16 as isize);
                }
            }
        }
        // SAFETY: passing the hook's own arguments on.
        unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::found::View;
    use crate::hooks::abi::Memory;
    use std::collections::HashMap;
    use std::sync::Arc;

    /// A stand-in address space: four-byte words by address; a missing word is unreadable, and
    /// a word in `read_only` refuses writes.
    #[derive(Default)]
    struct Words {
        words: Mutex<HashMap<usize, u32>>,
        read_only: Vec<usize>,
    }

    impl Words {
        fn put(&self, addr: usize, value: f32) {
            self.words.lock().unwrap().insert(addr, value.to_bits());
        }
        fn get(&self, addr: usize) -> f32 {
            f32::from_bits(self.words.lock().unwrap()[&addr])
        }
    }

    impl Memory for Words {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            let words = self.words.lock().unwrap();
            buf.chunks_mut(4).enumerate().all(|(i, chunk)| {
                words
                    .get(&(addr + i * 4))
                    .map(|w| chunk.copy_from_slice(&w.to_le_bytes()[..chunk.len()]))
                    .is_some()
            })
        }
    }

    impl MemoryWrite for &'static Words {
        fn write_u32(&self, addr: usize, value: u32) -> bool {
            if self.read_only.contains(&addr) {
                return false;
            }
            self.words.lock().unwrap().insert(addr, value);
            true
        }
    }

    impl Memory for &'static Words {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            (**self).read(addr, buf)
        }
    }

    const STATE: usize = 0x10_000;
    const WINDOW: usize = 0x20_000;

    fn call() -> RenderCall {
        RenderCall {
            view: View::MediaViewer,
            out: 0,
            state: STATE,
            window: WINDOW,
            cx: 0,
        }
    }

    /// A viewer at `zoom` and `pan`, the mouse at (400, 300).
    fn viewer(zoom: f32, pan: (f32, f32), read_only: Vec<usize>) -> &'static Words {
        let words = Box::leak(Box::new(Words {
            read_only,
            ..Words::default()
        }));
        words.put(STATE + 0x4c0, zoom);
        words.put(STATE + 0x490, pan.0);
        words.put(STATE + 0x494, pan.1);
        words.put(WINDOW + 0x3d58, 400.0);
        words.put(WINDOW + 0x3d5c, 300.0);
        words
    }

    type Journal = Arc<Mutex<Vec<String>>>;

    fn logger(journal: &Journal) -> LogFn {
        let journal = journal.clone();
        Arc::new(move |line: &str| journal.lock().unwrap().push(line.into()))
    }

    fn hook(
        mem: &'static Words,
        layout: ViewerLayout,
        journal: &Journal,
    ) -> ViewerZoom<&'static Words> {
        let inbox: &'static Mutex<WheelInbox> = Box::leak(Box::new(Mutex::new(WheelInbox::new())));
        ViewerZoom::new(mem, layout, Settings::default(), logger(journal)).with_inbox(inbox)
    }

    const CONFIRMED: ViewerLayout = LAYOUT_2498;

    /// A build whose two facts nobody checked.
    const UNCONFIRMED: ViewerLayout = ViewerLayout {
        window_mouse: None,
        zoom_writable: false,
        ..LAYOUT_2498
    };

    #[test]
    fn only_2498_has_a_layout_and_its_mouse_and_write_are_on() {
        assert_eq!(for_build(Some("0.1.0.2498")), Some(LAYOUT_2498));
        assert_eq!(for_build(Some("0.1.0.2208")), None);
        assert_eq!(for_build(None), None);
        assert_eq!(LAYOUT_2498.window_mouse, Some(0x3d58), "probe v7");
        assert!(wanted(&LAYOUT_2498), "probe v7");
        assert!(!wanted(&UNCONFIRMED));
    }

    #[test]
    fn the_viewer_and_the_mouse_are_read_at_the_layouts_offsets() {
        let journal = Journal::default();
        let mem = viewer(2.5, (10.0, -4.0), Vec::new());
        let seen = hook(mem, CONFIRMED, &journal).read(&call()).unwrap();
        assert_eq!((seen.zoom, seen.pan), (2.5, (10.0, -4.0)));
        assert_eq!(seen.mouse, Some(Point { x: 400.0, y: 300.0 }));
        assert_eq!((seen.wheel, seen.held), (None, false), "not wired");
        // Unconfirmed: no mouse read.
        let seen = hook(mem, UNCONFIRMED, &journal).read(&call()).unwrap();
        assert_eq!(seen.mouse, None);
        // An unreadable field: nothing.
        let empty = Box::leak(Box::default());
        assert_eq!(hook(empty, CONFIRMED, &journal).read(&call()), None);
    }

    #[test]
    fn a_kept_zoom_is_written_before_the_render_only_where_writes_are_confirmed() {
        let journal = Journal::default();
        let mem = viewer(1.0, (0.0, 0.0), Vec::new());
        let zoom = hook(mem, CONFIRMED, &journal);
        // The client's button zooms; a new opening (another viewer) at fit gets it back.
        zoom.before(&call());
        mem.put(STATE + 0x4c0, 2.5);
        zoom.before(&call());
        let other = RenderCall {
            state: STATE + 0x1000,
            ..call()
        };
        mem.put(other.state + 0x4c0, 1.0);
        mem.put(other.state + 0x490, 0.0);
        mem.put(other.state + 0x494, 0.0);
        zoom.before(&other);
        assert_eq!(mem.get(other.state + 0x4c0), 2.5);

        // The same with writes unconfirmed: read, decided, never written.
        let mem = viewer(1.0, (0.0, 0.0), Vec::new());
        let zoom = hook(mem, UNCONFIRMED, &journal);
        let decision = Decision {
            zoom: Some(3.0),
            ..Decision::default()
        };
        assert!(!zoom.apply(&call(), &decision));
        assert_eq!(mem.get(STATE + 0x4c0), 1.0);
        assert!(journal.lock().unwrap().is_empty());
    }

    #[test]
    fn the_pan_goes_with_a_zoom_back_to_fit_and_a_refused_write_turns_writes_off() {
        let journal = Journal::default();
        let mem = viewer(2.0, (30.0, 12.0), Vec::new());
        let zoom = hook(mem, CONFIRMED, &journal);
        let fit = Decision {
            zoom: Some(1.0),
            pan: Some((0.0, 0.0)),
            ..Decision::default()
        };
        assert!(zoom.apply(&call(), &fit));
        assert_eq!(
            (
                mem.get(STATE + 0x4c0),
                mem.get(STATE + 0x490),
                mem.get(STATE + 0x494)
            ),
            (1.0, 0.0, 0.0)
        );

        let mem = viewer(2.0, (30.0, 12.0), vec![STATE + 0x4c0]);
        let zoom = hook(mem, CONFIRMED, &journal);
        assert!(!zoom.apply(&call(), &fit));
        assert_eq!(mem.get(STATE + 0x490), 30.0, "no pan without the zoom");
        let lines = journal.lock().unwrap().clone();
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("+0x4c0"), "{lines:?}");
        // Off for the rest of the run, and logged once.
        assert!(!zoom.apply(&call(), &fit));
        assert_eq!(journal.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_wheel_turn_in_the_inbox_zooms_the_next_render() {
        let mem = viewer(1.0, (0.0, 0.0), vec![]);
        let journal = Journal::default();
        let h = hook(mem, LAYOUT_2498, &journal);
        let c = call();
        h.before(&c);
        // One notch up, while the viewer renders.
        assert!(h.inbox.lock().unwrap().offer(now_ms(), 120, false));
        h.before(&c);
        let zoom = mem.get(c.state + LAYOUT_2498.zoom);
        assert_eq!(zoom, 1.0 + Settings::default().zoom_speed);
        // Taken once: the next render keeps it.
        h.before(&c);
        assert_eq!(mem.get(c.state + LAYOUT_2498.zoom), zoom);
    }
}
