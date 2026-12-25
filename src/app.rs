//! SeaDive as an app: a window of its own instead of a browser tab, and on
//! Windows an icon next to the clock to open it, stop everything or quit.

use std::process::Command;

/// Opens the app in its own window: Edge or Chrome without tabs and address bar,
/// so nothing big has to be downloaded for it. Without them, a normal browser tab.
pub fn open_window(url: &str, browser: Option<&str>) {
    let found = browser.map(String::from).or_else(crate::browser::find_browser);
    if let Some(exe) = found {
        let mut c = Command::new(exe);
        c.arg(format!("--app={url}")).arg("--window-size=1180,820");
        #[cfg(target_os = "linux")]
        if std::env::var("HOME").is_ok_and(|h| h == "/root") {
            c.arg("--no-sandbox");
        }
        c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        if let Ok(mut child) = c.spawn() {
            std::thread::spawn(move || child.wait());
            return;
        }
    }
    let _ = crate::desk::open_with_os(url);
}

pub enum Do {
    Open,
    Stop,
    Quit,
}

/// The icon next to the clock. `act` is called for every choice.
#[cfg(windows)]
pub fn tray(act: impl Fn(Do) + Send + 'static) {
    std::thread::spawn(move || {
        if let Err(e) = win::run(Box::new(act)) {
            tracing::warn!("no icon next to the clock: {e}");
        }
    });
}

#[cfg(not(windows))]
pub fn tray(_act: impl Fn(Do) + Send + 'static) {}

#[cfg(windows)]
mod win {
    use super::Do;
    use std::cell::RefCell;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    const ICO: &[u8] = include_bytes!("../packaging/seadive.ico");
    const CLICKED: u32 = WM_APP + 1;
    type Act = Box<dyn Fn(Do)>;

    thread_local! {
        static ACT: RefCell<Option<Act>> = const { RefCell::new(None) };
        static AGAIN: RefCell<u32> = const { RefCell::new(0) };
        static ICON: RefCell<HICON> = const { RefCell::new(std::ptr::null_mut()) };
    }

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    /// The picture in the .ico file that is closest to 32 pixels.
    fn icon() -> HICON {
        let n = u16::from_le_bytes([ICO[4], ICO[5]]) as usize;
        let best = (0..n).map(|i| &ICO[6 + i * 16..22 + i * 16]).min_by_key(|e| (e[0] as i32 - 32).abs());
        let Some(e) = best else { return null_mut() };
        let u = |i: usize| u32::from_le_bytes([e[i], e[i + 1], e[i + 2], e[i + 3]]) as usize;
        let data = &ICO[u(12)..u(12) + u(8)];
        // SAFETY: the bytes live as long as the program.
        unsafe { CreateIconFromResourceEx(data.as_ptr(), data.len() as u32, 1, 0x0003_0000, 0, 0, 0) }
    }

    fn show(hwnd: HWND) {
        unsafe {
            let mut d: NOTIFYICONDATAW = std::mem::zeroed();
            d.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            d.hWnd = hwnd;
            d.uID = 1;
            d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
            d.uCallbackMessage = CLICKED;
            d.hIcon = ICON.with(|i| *i.borrow());
            for (a, b) in d.szTip.iter_mut().zip(w("SeaDive")) {
                *a = b;
            }
            Shell_NotifyIconW(NIM_ADD, &d);
        }
    }

    fn hide(hwnd: HWND) {
        unsafe {
            let mut d: NOTIFYICONDATAW = std::mem::zeroed();
            d.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            d.hWnd = hwnd;
            d.uID = 1;
            Shell_NotifyIconW(NIM_DELETE, &d);
        }
    }

    fn act(d: Do) {
        ACT.with(|a| {
            if let Some(f) = a.borrow().as_ref() {
                f(d)
            }
        });
    }

    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            CLICKED if lp as u32 == WM_LBUTTONUP => act(Do::Open),
            CLICKED if lp as u32 == WM_RBUTTONUP => {
                let m = CreatePopupMenu();
                for (id, text) in [(1, "Open SeaDive"), (2, "Stop everything"), (3, "Quit")] {
                    AppendMenuW(m, MF_STRING, id, w(text).as_ptr());
                }
                let mut p: POINT = std::mem::zeroed();
                GetCursorPos(&mut p);
                // Without this the menu stays open when the person clicks elsewhere.
                SetForegroundWindow(hwnd);
                let id = TrackPopupMenu(m, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, p.x, p.y, 0, hwnd, null());
                DestroyMenu(m);
                match id {
                    1 => act(Do::Open),
                    2 => act(Do::Stop),
                    3 => {
                        hide(hwnd);
                        act(Do::Quit)
                    }
                    _ => {}
                }
            }
            // Explorer started again and forgot its icons.
            m if m != 0 && AGAIN.with(|a| *a.borrow()) == m => show(hwnd),
            WM_DESTROY => {
                hide(hwnd);
                PostQuitMessage(0);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        0
    }

    pub fn run(f: Box<dyn Fn(Do)>) -> Result<(), String> {
        unsafe {
            ACT.with(|a| *a.borrow_mut() = Some(f));
            AGAIN.with(|a| *a.borrow_mut() = RegisterWindowMessageW(w("TaskbarCreated").as_ptr()));
            ICON.with(|i| *i.borrow_mut() = icon());
            let class = w("SeaDiveTray");
            let mut c: WNDCLASSW = std::mem::zeroed();
            c.lpfnWndProc = Some(proc);
            c.hInstance = GetModuleHandleW(null());
            c.lpszClassName = class.as_ptr();
            RegisterClassW(&c);
            let h = CreateWindowExW(
                0,
                class.as_ptr(),
                w("SeaDive tray").as_ptr(),
                0,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                c.hInstance,
                null(),
            );
            if h.is_null() {
                return Err(std::io::Error::last_os_error().to_string());
            }
            show(h);
            let mut m: MSG = std::mem::zeroed();
            while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
        Ok(())
    }
}
