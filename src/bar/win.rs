//! The bar's window on Windows: see-through, always on top, never in the way.

use std::cell::RefCell;
use std::ptr::{null, null_mut};
use std::time::Duration;

use anyhow::{bail, Result};
use tiny_skia::Pixmap;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Input::{GetCurrentInputMessageSource, IMO_HARDWARE, INPUT_MESSAGE_SOURCE};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::{Bar, Ev};

const KEY: i32 = 7;
const ZERO: POINT = POINT { x: 0, y: 0 };
const NONE: RECT = RECT { left: 0, top: 0, right: 0, bottom: 0 };

#[derive(Default)]
struct Hands {
    out: Vec<Ev>,
    k: f32,
    /// Where the pointer went down, where the window was, and whether it was dragged.
    drag: Option<(POINT, POINT, bool)>,
    high: Option<u16>,
}

thread_local! {
    static HANDS: RefCell<Hands> = RefCell::default();
}

pub struct Window {
    h: HWND,
    size: (i32, i32),
    k: f32,
    unseen: bool,
    up: bool,
    dc: HDC,
    bits: *mut u8,
    before: HWND,
}

fn real() -> bool {
    let mut s = INPUT_MESSAGE_SOURCE { deviceType: 0, originId: 0 };
    // Windows itself says where a click came from. Anything else than a real mouse, pen
    // or finger, also when it cannot tell, does not count as yours.
    unsafe { GetCurrentInputMessageSource(&mut s) != 0 && s.originId == IMO_HARDWARE }
}

fn screen() -> RECT {
    let mut m =
        MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, rcMonitor: NONE, rcWork: NONE, dwFlags: 0 };
    unsafe { GetMonitorInfoW(MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY), &mut m) };
    m.rcMonitor
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let at = || ((l & 0xffff) as i16 as f32, (l >> 16 & 0xffff) as i16 as f32);
    let push = |e: Ev| HANDS.with_borrow_mut(|x| x.out.push(e));
    let k = HANDS.with_borrow(|x| x.k.max(0.5));
    match m {
        WM_LBUTTONDOWN => {
            let (mut p, mut r) = (ZERO, NONE);
            GetCursorPos(&mut p);
            GetWindowRect(h, &mut r);
            SetCapture(h);
            HANDS.with_borrow_mut(|x| x.drag = Some((p, POINT { x: r.left, y: r.top }, false)));
            push(Ev::Down { x: at().0 / k, y: at().1 / k, real: real() });
            return 0;
        }
        WM_MOUSEMOVE => {
            let mut p = ZERO;
            GetCursorPos(&mut p);
            let to = HANDS.with_borrow_mut(|x| {
                let (a, w, moved) = x.drag.as_mut()?;
                let (dx, dy) = (p.x - a.x, p.y - a.y);
                *moved |= dx.abs() + dy.abs() > 8;
                moved.then_some((w.x + dx, w.y + dy))
            });
            if let Some((x, y)) = to {
                let (s, mut r) = (screen(), NONE);
                GetWindowRect(h, &mut r);
                let half = (r.right - r.left) / 2;
                let x = x.clamp(s.left - half + 80, s.right - half - 80);
                let y = y.clamp(s.top, s.bottom - (60.0 * k) as i32);
                SetWindowPos(h, null_mut(), x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            }
            return 0;
        }
        WM_LBUTTONUP => {
            ReleaseCapture();
            let moved = HANDS.with_borrow_mut(|x| x.drag.take()).is_some_and(|d| d.2);
            if moved {
                let (s, mut r) = (screen(), NONE);
                GetWindowRect(h, &mut r);
                let x = ((r.left + r.right) / 2 - s.left) as f32 / (s.right - s.left).max(1) as f32;
                push(Ev::Moved([x, (r.top - s.top) as f32 / (s.bottom - s.top).max(1) as f32]));
            } else {
                push(Ev::Up { x: at().0 / k, y: at().1 / k, real: real() });
            }
            return 0;
        }
        WM_CHAR => {
            let u = w as u16;
            match u {
                8 => push(Ev::Back),
                13 => push(Ev::Enter),
                27 => push(Ev::Esc),
                22 => {
                    if let Ok(t) = arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
                        push(Ev::Text(t));
                    }
                }
                0xD800..=0xDBFF => HANDS.with_borrow_mut(|x| x.high = Some(u)),
                0xDC00..=0xDFFF => {
                    if let Some(a) = HANDS.with_borrow_mut(|x| x.high.take()) {
                        push(Ev::Text(String::from_utf16_lossy(&[a, u])));
                    }
                }
                u if u >= 32 => push(Ev::Text(String::from_utf16_lossy(&[u]))),
                _ => {}
            }
            return 0;
        }
        WM_HOTKEY => {
            push(Ev::Shortcut);
            return 0;
        }
        WM_KILLFOCUS => push(Ev::Unfocused),
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        WM_SETCURSOR => {
            SetCursor(LoadCursorW(null_mut(), IDC_ARROW));
            return 1;
        }
        _ => {}
    }
    DefWindowProcW(h, m, w, l)
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn chord(s: &str) -> Option<(u32, u32)> {
    let (mut m, mut key) = (0, None);
    for p in s.split('+').map(|p| p.trim().to_lowercase()) {
        match p.as_str() {
            "ctrl" | "control" => m |= MOD_CONTROL,
            "alt" => m |= MOD_ALT,
            "shift" => m |= MOD_SHIFT,
            "win" | "super" | "meta" => m |= MOD_WIN,
            "space" => key = Some(0x20),
            k if k.len() == 1 => key = Some(k.to_uppercase().as_bytes()[0] as u32),
            k => key = k.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()).map(|n| 0x6f + n),
        }
    }
    key.filter(|_| m != 0).map(|k| (m | MOD_NOREPEAT, k))
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            UnregisterHotKey(self.h, KEY);
            DestroyWindow(self.h);
            DeleteDC(self.dc);
        }
        super::keys_are(None);
        HANDS.take();
    }
}

impl Window {
    pub fn open(size: (u32, u32), at: Option<[f32; 2]>, keys: &str, seen: bool) -> Result<Self> {
        unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let s = screen();
            let (mut dx, mut dy) = (96u32, 96u32);
            GetDpiForMonitor(
                MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY),
                MDT_EFFECTIVE_DPI,
                &mut dx,
                &mut dy,
            );
            let k = (dx as f32 / 96.0).clamp(1.0, 4.0);
            let (w, h) = ((size.0 as f32 * k).round() as i32, (size.1 as f32 * k).round() as i32);
            let at = at.unwrap_or([0.5, 0.0]);
            let x = s.left + (at[0].clamp(0.05, 0.95) * (s.right - s.left) as f32) as i32 - w / 2;
            let y = s.top + (at[1].clamp(0.0, 0.9) * (s.bottom - s.top) as f32) as i32;
            let class = wide("SeaDiveBar");
            let inst = GetModuleHandleW(null());
            let wc = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: inst,
                lpszClassName: class.as_ptr(),
                ..std::mem::zeroed()
            };
            RegisterClassW(&wc);
            HANDS.with_borrow_mut(|x| x.k = k);
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.as_ptr(),
                wide("SeaDive bar").as_ptr(),
                WS_POPUP,
                x,
                y,
                w,
                h,
                null_mut(),
                null_mut(),
                inst,
                null(),
            );
            if hwnd.is_null() {
                bail!("no window for the bar");
            }
            // Not in screenshots, not in shared screens, not in what the AI sees.
            let unseen = !seen && SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) != 0;
            // Another program may have taken the keys already.
            let free = [keys, "Ctrl+Shift+Space", "Ctrl+Alt+D", "Ctrl+Alt+F9"]
                .into_iter()
                .find(|k| chord(k).is_some_and(|(m, key)| RegisterHotKey(hwnd, KEY, m, key) != 0));
            super::keys_are(free.filter(|_| !keys.is_empty()));
            let dc = CreateCompatibleDC(null_mut());
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..std::mem::zeroed()
                },
                ..std::mem::zeroed()
            };
            let mut bits = null_mut();
            let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bmp.is_null() {
                bail!("no picture for the bar");
            }
            SelectObject(dc, bmp as _);
            Ok(Window { h: hwnd, size: (w, h), k, unseen, up: false, dc, bits: bits as *mut u8, before: null_mut() })
        }
    }

    pub fn poll(&mut self, wait: Duration) -> Result<Vec<Ev>> {
        unsafe {
            MsgWaitForMultipleObjects(0, null(), 0, wait.as_millis() as u32, QS_ALLINPUT);
            let mut m: MSG = std::mem::zeroed();
            while PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if m.message == WM_QUIT {
                    bail!("closed");
                }
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
        Ok(HANDS.with_borrow_mut(|x| std::mem::take(&mut x.out)))
    }

    pub fn mouse(&self) -> (f32, f32) {
        let (mut p, mut r) = (ZERO, NONE);
        unsafe {
            GetCursorPos(&mut p);
            GetWindowRect(self.h, &mut r);
        }
        ((p.x - r.left) as f32 / self.k, (p.y - r.top) as f32 / self.k)
    }

    pub fn drop(&self) -> f32 {
        let mut r = NONE;
        unsafe { GetWindowRect(self.h, &mut r) };
        (r.top - screen().top) as f32 / self.k
    }

    pub fn scale(&self) -> f32 {
        self.k
    }

    pub fn unseen(&self) -> bool {
        self.unseen
    }

    /// Whether a film, a game or a presentation fills the screen.
    pub fn filled(&self) -> bool {
        let mut s = 0;
        let ok = unsafe { SHQueryUserNotificationState(&mut s) } >= 0;
        ok && matches!(s, QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE)
    }

    pub fn keyboard(&mut self, on: bool) {
        unsafe {
            let style = GetWindowLongW(self.h, GWL_EXSTYLE);
            let style = if on { style & !(WS_EX_NOACTIVATE as i32) } else { style | WS_EX_NOACTIVATE as i32 };
            SetWindowLongW(self.h, GWL_EXSTYLE, style);
            if on {
                self.before = GetForegroundWindow();
                SetForegroundWindow(self.h);
                SetFocus(self.h);
            } else if !self.before.is_null() && GetForegroundWindow() == self.h {
                // Back to the window you were in.
                SetForegroundWindow(self.before);
            }
        }
    }

    pub fn hide(&mut self) {
        if self.up {
            unsafe { ShowWindow(self.h, SW_HIDE) };
            self.up = false;
        }
    }

    pub fn show(&mut self, p: &Pixmap, _bar: &Bar) -> Result<()> {
        let n = (self.size.0 * self.size.1 * 4) as usize;
        if p.data().len() != n {
            bail!("the picture has another size");
        }
        unsafe {
            let to = std::slice::from_raw_parts_mut(self.bits, n);
            for (d, s) in to.chunks_exact_mut(4).zip(p.data().chunks_exact(4)) {
                (d[0], d[1], d[2], d[3]) = (s[2], s[1], s[0], s[3]);
            }
            let (size, from) = (SIZE { cx: self.size.0, cy: self.size.1 }, POINT { x: 0, y: 0 });
            let mix = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            UpdateLayeredWindow(self.h, null_mut(), null(), &size, self.dc, &from, 0, &mix, ULW_ALPHA);
            if !self.up {
                ShowWindow(self.h, SW_SHOWNOACTIVATE);
                SetWindowPos(self.h, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                self.up = true;
            }
        }
        Ok(())
    }
}

#[test]
fn chords() {
    assert_eq!(chord("Ctrl+Alt+Space"), Some((MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 0x20)));
    assert_eq!((chord("Space"), chord("")), (None, None));
}
