//! The overlay: just before SeaDive clicks, types or drags, a glowing ring
//! appears where it will act, with a small label of what it is doing. Both are
//! click-through and gone before the action, so they never get in the way
//! or into the screenshots the model sees.

use anyhow::Result;

/// Shows the ring at (x, y) in screen pixels with `label`, for `ms`, then
/// removes it. Blocking; call it off the async runtime.
pub fn flash(x: i32, y: i32, label: &str, ms: u64) -> Result<()> {
    imp::flash(x, y, label, ms)
}

#[cfg(any(target_os = "linux", windows))]
const RING: u16 = 46;
#[cfg(any(target_os = "linux", windows))]
const THICK: u16 = 4;
#[cfg(any(target_os = "linux", windows))]
const SEA_GLOW: u32 = 0x2EE6D6;

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use std::time::Duration;
    use x11rb::connection::Connection;
    use x11rb::protocol::shape::{ConnectionExt as _, SK, SO};
    use x11rb::protocol::xproto::{
        ClipOrdering, ConnectionExt as _, CreateGCAux, CreateWindowAux, Rectangle, WindowClass,
    };
    use x11rb::COPY_DEPTH_FROM_PARENT;

    pub fn flash(x: i32, y: i32, label: &str, ms: u64) -> Result<()> {
        let (conn, n) = x11rb::connect(None)?;
        let root = conn.setup().roots[n].root;
        let ring = conn.generate_id()?;
        let half = (RING / 2) as i32;
        conn.create_window(
            COPY_DEPTH_FROM_PARENT,
            ring,
            root,
            (x - half) as i16,
            (y - half) as i16,
            RING,
            RING,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &CreateWindowAux::new().override_redirect(1).background_pixel(SEA_GLOW),
        )?;
        let (r, t) = (RING, THICK);
        let bars = [
            Rectangle { x: 0, y: 0, width: r, height: t },
            Rectangle { x: 0, y: (r - t) as i16, width: r, height: t },
            Rectangle { x: 0, y: 0, width: t, height: r },
            Rectangle { x: (r - t) as i16, y: 0, width: t, height: r },
            // A dot in the middle marks the exact point.
            Rectangle { x: (r / 2 - 3) as i16, y: (r / 2 - 3) as i16, width: 6, height: 6 },
        ];
        conn.shape_rectangles(SO::SET, SK::BOUNDING, ClipOrdering::UNSORTED, ring, 0, 0, &bars)?;
        // No input region: clicks go straight through.
        conn.shape_rectangles(SO::SET, SK::INPUT, ClipOrdering::UNSORTED, ring, 0, 0, &[])?;

        let text: String = label.chars().filter(|c| c.is_ascii() && !c.is_control()).take(60).collect();
        let tag = conn.generate_id()?;
        let (tw, th) = (text.len() as u16 * 6 + 16, 20u16);
        conn.create_window(
            COPY_DEPTH_FROM_PARENT,
            tag,
            root,
            (x + half + 6) as i16,
            (y - (th as i32) / 2) as i16,
            tw.max(40),
            th,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &CreateWindowAux::new().override_redirect(1).background_pixel(0x062036).border_pixel(SEA_GLOW),
        )?;
        conn.shape_rectangles(SO::SET, SK::INPUT, ClipOrdering::UNSORTED, tag, 0, 0, &[])?;
        conn.map_window(ring)?;
        if !text.is_empty() {
            conn.map_window(tag)?;
        }
        conn.flush()?;
        if !text.is_empty() {
            let font = conn.generate_id()?;
            let gc = conn.generate_id()?;
            if conn.open_font(font, b"fixed").ok().is_some_and(|c| c.check().is_ok()) {
                conn.create_gc(gc, tag, &CreateGCAux::new().foreground(0xE8FFFB).background(0x062036).font(font))?;
                std::thread::sleep(Duration::from_millis(15));
                conn.image_text8(tag, gc, 8, 14, text.as_bytes())?;
                conn.flush()?;
            }
        }
        std::thread::sleep(Duration::from_millis(ms));
        conn.destroy_window(tag)?;
        conn.destroy_window(ring)?;
        conn.flush()?;
        Ok(())
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        CombineRgn, CreateRectRgn, CreateSolidBrush, DeleteObject, SetWindowRgn, RGN_DIFF, RGN_OR,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, PeekMessageW, RegisterClassW, SetWindowPos,
        ShowWindow, TranslateMessage, HWND_TOPMOST, MSG, PM_REMOVE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SW_SHOWNOACTIVATE, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
        WS_EX_TRANSPARENT, WS_POPUP,
    };

    unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        DefWindowProcW(h, m, w, l)
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn flash(x: i32, y: i32, _label: &str, ms: u64) -> Result<()> {
        let (r, t) = (RING as i32, THICK as i32);
        let class = wide("SeaDiveOverlay");
        unsafe {
            let inst = GetModuleHandleW(std::ptr::null());
            // COLORREF is 0x00BBGGRR.
            let glow = ((SEA_GLOW & 0xFF) << 16) | (SEA_GLOW & 0xFF00) | ((SEA_GLOW >> 16) & 0xFF);
            let wc = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: inst,
                lpszClassName: class.as_ptr(),
                hbrBackground: CreateSolidBrush(glow),
                ..std::mem::zeroed()
            };
            RegisterClassW(&wc); // A second registration fails harmlessly.
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.as_ptr(),
                class.as_ptr(),
                WS_POPUP,
                x - r / 2,
                y - r / 2,
                r,
                r,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                inst,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                anyhow::bail!("could not create the overlay window");
            }
            // Fully opaque layered window: click-through thanks to WS_EX_TRANSPARENT.
            windows_sys::Win32::UI::WindowsAndMessaging::SetLayeredWindowAttributes(hwnd, 0, 255, 2);
            // A ring with a dot in the middle.
            let ring = CreateRectRgn(0, 0, r, r);
            let hole = CreateRectRgn(t, t, r - t, r - t);
            CombineRgn(ring, ring, hole, RGN_DIFF);
            let dot = CreateRectRgn(r / 2 - 3, r / 2 - 3, r / 2 + 3, r / 2 + 3);
            CombineRgn(ring, ring, dot, RGN_OR);
            DeleteObject(hole);
            DeleteObject(dot);
            SetWindowRgn(hwnd, ring, 1);
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            let end = Instant::now() + Duration::from_millis(ms);
            let mut msg: MSG = std::mem::zeroed();
            while Instant::now() < end {
                while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            DestroyWindow(hwnd);
        }
        Ok(())
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod imp {
    use super::*;
    /// macOS needs a native window from the main thread; not drawn yet.
    pub fn flash(_x: i32, _y: i32, _label: &str, _ms: u64) -> Result<()> {
        Ok(())
    }
}
