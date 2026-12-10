//! ImageZoom's lens over the client's media viewer (task 2.3.18).
//!
//! Phoenix draws the viewer on the GPU with no element of PhoeCord's own in it, so the lens is a
//! small window of PhoeCord's own: topmost, click-through (`WS_EX_LAYERED | WS_EX_TRANSPARENT`),
//! never activated, and left out of screen capture (`WDA_EXCLUDEFROMCAPTURE`, Windows 10 2004
//! and later). About 60 times a second, while the left button is held, it is centred on the
//! cursor and shows the screen under it enlarged ([`blit`]), round or square, sharp or smoothed.
//!
//! The viewer's render hook ([`crate::hooks::image_zoom`]) arms it with [`show`] for one press of
//! the left button; the lens hides itself and forgets that press when the button is let go, so a
//! later press elsewhere in the client shows nothing. Where capture cannot be excluded the lens
//! would show itself, so it is not shown at all (one log line).

use std::sync::Mutex;

/// What one press of the left button shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spec {
    /// The lens's side, physical px.
    pub side: i32,
    /// How much the part under the cursor is enlarged.
    pub magnification: f32,
    pub square: bool,
    /// Sharp pixels (`nearestNeighbour`) instead of smoothing.
    pub nearest: bool,
}

/// A rectangle on the screen, physical px.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScreenRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// Where the lens goes for a cursor at `cursor`, and the part of the screen it shows there.
pub fn blit(cursor: (i32, i32), spec: &Spec) -> (ScreenRect, ScreenRect) {
    let side = spec.side.max(1);
    let magnification = if spec.magnification.is_finite() {
        spec.magnification.max(1.0)
    } else {
        1.0
    };
    let src = ((side as f32 / magnification).round() as i32).max(1);
    let around = |s: i32| ScreenRect {
        x: cursor.0 - s / 2,
        y: cursor.1 - s / 2,
        width: s,
        height: s,
    };
    (around(side), around(src))
}

/// The lens's side in physical px for `logical` px at `dpi` (96 is 100 %).
pub fn physical(logical: f32, dpi: u32) -> i32 {
    let dpi = if dpi == 0 { 96 } else { dpi };
    (logical * dpi as f32 / 96.0).round().max(1.0) as i32
}

/// The press the lens shows, until the button is let go.
static ARMED: Mutex<Option<Spec>> = Mutex::new(None);

/// Shows the lens for the press going on now (the first call starts its window).
pub fn show(spec: Spec) {
    *ARMED.lock().unwrap_or_else(|e| e.into_inner()) = Some(spec);
    #[cfg(all(windows, target_arch = "x86_64"))]
    win::start_once();
}

/// Hides the lens and forgets the press.
pub fn hide() {
    *ARMED.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn armed() -> Option<Spec> {
    *ARMED.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether the left button is held down in a window of the calling thread that has the focus
/// (the client's, when called from its render), and that window's DPI.
pub fn left_held_here() -> Option<u32> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        win::left_held_here()
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        None
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod win {
    use super::{Spec, armed, blit, hide};
    use crate::log::Logger;
    use std::sync::atomic::{AtomicBool, Ordering};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        COLORONCOLOR, CreateEllipticRgn, CreateRectRgn, GetDC, HALFTONE, ReleaseDC, SRCCOPY,
        SetBrushOrgEx, SetStretchBltMode, SetWindowRgn, StretchBlt,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetCursorPos, GetForegroundWindow,
        GetMessageW, GetWindowThreadProcessId, HWND_TOPMOST, LWA_ALPHA, MSG, RegisterClassW,
        SW_HIDE, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetLayeredWindowAttributes, SetTimer,
        SetWindowDisplayAffinity, SetWindowPos, ShowWindow, TranslateMessage,
        WDA_EXCLUDEFROMCAPTURE, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    };

    fn log(line: &str) {
        Logger::from_env().log(line);
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    fn left_down() -> bool {
        // SAFETY: no pointers.
        (unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON)) } as u16 & 0x8000) != 0
    }

    pub fn left_held_here() -> Option<u32> {
        if !left_down() {
            return None;
        }
        // SAFETY: no pointers but the null out-parameter, which the call allows.
        unsafe {
            let front = GetForegroundWindow();
            if front.is_null()
                || GetWindowThreadProcessId(front, std::ptr::null_mut()) != GetCurrentThreadId()
            {
                return None;
            }
            Some(GetDpiForWindow(front))
        }
    }

    /// The lens's window, its state between ticks (this thread only).
    struct Shown {
        hwnd: HWND,
        /// The spec and side the window's shape was last made for.
        shape: Option<(i32, bool)>,
        visible: bool,
    }

    thread_local! {
        static SHOWN: std::cell::RefCell<Option<Shown>> = const { std::cell::RefCell::new(None) };
    }

    fn tick() {
        SHOWN.with(|s| {
            let mut s = s.borrow_mut();
            let Some(shown) = s.as_mut() else { return };
            let spec = armed().filter(|_| left_down());
            let Some(spec) = spec else {
                hide();
                if shown.visible {
                    // SAFETY: this thread's window.
                    unsafe { ShowWindow(shown.hwnd, SW_HIDE) };
                    shown.visible = false;
                }
                return;
            };
            let mut p = POINT { x: 0, y: 0 };
            // SAFETY: `p` is a local.
            if unsafe { GetCursorPos(&mut p) } == 0 {
                return;
            }
            draw(shown, &spec, (p.x, p.y));
        });
    }

    fn draw(shown: &mut Shown, spec: &Spec, cursor: (i32, i32)) {
        let (dst, src) = blit(cursor, spec);
        // SAFETY: this thread's window; the region is handed to the system.
        unsafe {
            if shown.shape != Some((dst.width, spec.square)) {
                let rgn = if spec.square {
                    CreateRectRgn(0, 0, dst.width, dst.height)
                } else {
                    CreateEllipticRgn(0, 0, dst.width + 1, dst.height + 1)
                };
                SetWindowRgn(shown.hwnd, rgn, 1);
                shown.shape = Some((dst.width, spec.square));
            }
            SetWindowPos(
                shown.hwnd,
                HWND_TOPMOST,
                dst.x,
                dst.y,
                dst.width,
                dst.height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            shown.visible = true;
            let screen = GetDC(std::ptr::null_mut());
            let own = GetDC(shown.hwnd);
            if !screen.is_null() && !own.is_null() {
                if spec.nearest {
                    SetStretchBltMode(own, COLORONCOLOR);
                } else {
                    SetStretchBltMode(own, HALFTONE);
                    SetBrushOrgEx(own, 0, 0, std::ptr::null_mut());
                }
                StretchBlt(
                    own, 0, 0, dst.width, dst.height, screen, src.x, src.y, src.width, src.height,
                    SRCCOPY,
                );
            }
            if !own.is_null() {
                ReleaseDC(shown.hwnd, own);
            }
            if !screen.is_null() {
                ReleaseDC(std::ptr::null_mut(), screen);
            }
        }
    }

    unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if msg == WM_TIMER {
            tick();
            return 0;
        }
        // SAFETY: the window's own message.
        unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
    }

    fn run() {
        let class = wide("PhoeCordLens");
        // SAFETY: plain Win32 calls on this thread's own window; the strings outlive them.
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wnd_proc),
                hInstance: instance,
                lpszClassName: class.as_ptr(),
                ..std::mem::zeroed()
            };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE,
                class.as_ptr(),
                class.as_ptr(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                log("image zoom: no lens (its window was refused)");
                return;
            }
            SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
            if SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) == 0 {
                log("image zoom: no lens (this Windows cannot leave a window out of capture)");
                return;
            }
            SHOWN.with(|s| {
                *s.borrow_mut() = Some(Shown {
                    hwnd,
                    shape: None,
                    visible: false,
                })
            });
            SetTimer(hwnd, 1, 16, None);
            log("image zoom: lens window ready");
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    pub fn start_once() {
        static STARTED: AtomicBool = AtomicBool::new(false);
        if STARTED.swap(true, Ordering::AcqRel) {
            return;
        }
        if std::thread::Builder::new()
            .name("phoecord-lens".into())
            .spawn(run)
            .is_err()
        {
            log("image zoom: no lens (its thread did not start)");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(side: i32, magnification: f32) -> Spec {
        Spec {
            side,
            magnification,
            square: false,
            nearest: false,
        }
    }

    #[test]
    fn the_lens_is_centred_on_the_cursor_and_shows_a_part_magnification_times_smaller() {
        let (dst, src) = blit((500, 300), &spec(200, 2.0));
        let rect = |x, y, side| ScreenRect {
            x,
            y,
            width: side,
            height: side,
        };
        assert_eq!(dst, rect(400, 200, 200));
        assert_eq!(src, rect(450, 250, 100));
    }

    #[test]
    fn odd_values_stay_sane() {
        let (_, src) = blit((0, 0), &spec(100, 1000.0));
        assert_eq!(src.width, 1, "never an empty source");
        let (dst, src) = blit((0, 0), &spec(0, f32::NAN));
        assert_eq!((dst.width, src.width), (1, 1));
        let (_, src) = blit((0, 0), &spec(100, 0.5));
        assert_eq!(src.width, 100, "never shrunk");
    }

    #[test]
    fn the_side_follows_the_windows_dpi() {
        assert_eq!(physical(100.0, 96), 100);
        assert_eq!(physical(100.0, 144), 150);
        assert_eq!(physical(100.0, 0), 100);
    }

    #[test]
    fn a_hide_forgets_the_press() {
        show(spec(100, 2.0));
        assert!(armed().is_some());
        hide();
        assert!(armed().is_none());
    }
}
