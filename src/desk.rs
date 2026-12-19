//! The desk: one OS thread that owns screen capture, the accessibility tree
//! and input. Platform handles (COM on Windows, CoreGraphics on macOS, X11
//! connections on Linux) never cross threads; the rest of the program talks to
//! the desk through [`DeskHandle`].

use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::sync::{mpsc, Arc};

use anyhow::{anyhow, bail, Result};
use image::RgbaImage;
use serde::Serialize;

use crate::command::Btn;

/// One accessible control, in physical screen pixels.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Element {
    pub id: usize,
    pub role: String,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub enabled: bool,
}

impl Element {
    pub fn center(&self) -> (i32, i32) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }
}

pub struct Capture {
    pub img: RgbaImage,
    /// Top-left of the captured monitor in desktop coordinates.
    pub origin: (i32, i32),
}

pub trait Desktop {
    fn name(&self) -> &'static str;
    fn capture(&mut self) -> Result<Capture>;
    /// Controls of the foreground window, in screen pixels. Empty when the
    /// platform has no accessibility backend yet.
    fn elements(&mut self, _limit: usize) -> Result<Vec<Element>> {
        Ok(Vec::new())
    }
    fn move_to(&mut self, x: i32, y: i32) -> Result<()>;
    fn button(&mut self, b: Btn, down: bool) -> Result<()>;
    fn click(&mut self, b: Btn, count: u32) -> Result<()> {
        for _ in 0..count.max(1) {
            self.button(b, true)?;
            self.button(b, false)?;
        }
        Ok(())
    }
    /// Positive `dy` scrolls down, positive `dx` scrolls right, in wheel notches.
    fn scroll(&mut self, dx: i32, dy: i32) -> Result<()>;
    /// `keys` like `["ctrl", "shift", "t"]`: modifiers first, held while the last key is pressed.
    fn chord(&mut self, keys: &[String]) -> Result<()>;
    fn type_text(&mut self, text: &str) -> Result<()>;
    fn cursor(&mut self) -> Result<(i32, i32)>;
    /// Title of the window that has the keyboard focus, when the OS tells.
    fn window_title(&mut self) -> Option<String> {
        None
    }
    fn open(&mut self, target: &str) -> Result<()> {
        open_with_os(target)
    }
    /// Internal state as JSON, for tests of simulated desktops.
    fn state(&self) -> serde_json::Value {
        serde_json::Value::Null
    }
}

/// What the input guard needs to tell our input from the person's.
#[derive(Default)]
pub struct InjectState {
    pub last_inject_ms: AtomicU64,
    pub expect_x: AtomicI32,
    pub expect_y: AtomicI32,
}

impl InjectState {
    pub fn mark(&self) {
        self.last_inject_ms.store(crate::now_ms(), Ordering::SeqCst);
    }
    pub fn expect(&self, x: i32, y: i32) {
        self.expect_x.store(x, Ordering::SeqCst);
        self.expect_y.store(y, Ordering::SeqCst);
        self.mark();
    }
}

type Job = Box<dyn FnOnce(&mut dyn Desktop) + Send>;

/// Cheap, cloneable, `Send` handle to the desk thread.
#[derive(Clone)]
pub struct DeskHandle {
    tx: mpsc::Sender<Job>,
    pub inject: Arc<InjectState>,
    pub backend: &'static str,
}

impl DeskHandle {
    /// Starts the desk thread. `make` runs on that thread.
    pub fn spawn<F>(make: F) -> Result<Self>
    where
        F: FnOnce() -> Result<Box<dyn Desktop>> + Send + 'static,
    {
        let (tx, rx) = mpsc::channel::<Job>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<&'static str>>();
        std::thread::Builder::new().name("seadive-desk".into()).spawn(move || {
            let mut desk = match make() {
                Ok(d) => {
                    let _ = ready_tx.send(Ok(d.name()));
                    d
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    return;
                }
            };
            while let Ok(job) = rx.recv() {
                job(desk.as_mut());
            }
        })?;
        let backend = ready_rx.recv().map_err(|_| anyhow!("desk thread died"))??;
        Ok(Self { tx, inject: Arc::new(InjectState::default()), backend })
    }

    /// Runs `f` on the desk thread and waits for its result.
    pub async fn run<R, F>(&self, f: F) -> Result<R>
    where
        R: Send + 'static,
        F: FnOnce(&mut dyn Desktop) -> Result<R> + Send + 'static,
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let job: Job = Box::new(move |d| {
            let _ = tx.send(f(d));
        });
        self.tx.send(job).map_err(|_| anyhow!("desk thread stopped"))?;
        rx.await.map_err(|_| anyhow!("desk thread dropped the job"))?
    }

    /// Like [`run`](Self::run), for jobs that send input: the guard is told so
    /// it does not mistake our own events for the person taking over.
    pub async fn input<R, F>(&self, f: F) -> Result<R>
    where
        R: Send + 'static,
        F: FnOnce(&mut dyn Desktop) -> Result<R> + Send + 'static,
    {
        let inject = self.inject.clone();
        self.run(move |d| {
            inject.mark();
            let r = f(d);
            if let Ok((x, y)) = d.cursor() {
                inject.expect(x, y);
            } else {
                inject.mark();
            }
            r
        })
        .await
    }
}

pub fn open_with_os(target: &str) -> Result<()> {
    let t = target.trim();
    if t.is_empty() {
        bail!("nothing to open");
    }
    let mut cmd;
    #[cfg(target_os = "windows")]
    {
        // `start` resolves URLs, files and App Paths names like "notepad" or "chrome".
        cmd = std::process::Command::new("cmd");
        cmd.args(["/C", "start", "", t]);
    }
    #[cfg(target_os = "macos")]
    {
        cmd = std::process::Command::new("open");
        if t.contains("://") || t.starts_with('/') || t.starts_with('~') {
            cmd.arg(t);
        } else {
            cmd.args(["-a", t]);
        }
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if t.contains("://") || t.starts_with('/') {
            cmd = std::process::Command::new("xdg-open");
            cmd.arg(t);
        } else {
            // An app name: run it directly, without a shell.
            let mut parts = t.split_whitespace();
            cmd = std::process::Command::new(parts.next().unwrap_or(t));
            cmd.args(parts);
        }
    }
    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    cmd.spawn().map_err(|e| anyhow!("could not open {t}: {e}"))?;
    Ok(())
}

/// Splits `"ctrl+shift+t"` into keys, normalising names.
pub fn split_chord(chord: &str) -> Vec<String> {
    let chord = chord.trim().to_ascii_lowercase();
    // "ctrl++" means ctrl and the plus key.
    let mut keys: Vec<String> = Vec::new();
    let mut rest = chord.as_str();
    while !rest.is_empty() {
        if let Some(stripped) = rest.strip_prefix('+') {
            if stripped.is_empty() || stripped.starts_with('+') {
                keys.push("+".into());
                rest = stripped.strip_prefix('+').unwrap_or(stripped);
                continue;
            }
            rest = stripped;
            continue;
        }
        let end = rest.find('+').unwrap_or(rest.len());
        keys.push(rest[..end].trim().to_string());
        rest = &rest[end..];
    }
    keys.into_iter()
        .filter(|k| !k.is_empty())
        .map(|k| match k.as_str() {
            "control" | "ctl" => "ctrl".into(),
            "command" | "super" | "win" | "windows" | "meta" | "mod4" => "cmd".into(),
            "option" | "opt" => "alt".into(),
            "return" => "enter".into(),
            "esc" => "escape".into(),
            "del" => "delete".into(),
            "pgup" => "pageup".into(),
            "pgdn" => "pagedown".into(),
            "spacebar" => "space".into(),
            "up_arrow" | "arrowup" => "up".into(),
            "down_arrow" | "arrowdown" => "down".into(),
            "left_arrow" | "arrowleft" => "left".into(),
            "right_arrow" | "arrowright" => "right".into(),
            _ => k,
        })
        .collect()
}

// ---------------------------------------------------------------- native ---

pub mod native {
    use super::*;
    use enigo::{Axis, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings};

    pub struct Native {
        enigo: Enigo,
        cap: capture::Backend,
        #[cfg(target_os = "windows")]
        uia: Option<a11y::Uia>,
        #[cfg(target_os = "linux")]
        atspi: Option<atspi_tree::Tree>,
    }

    impl Native {
        pub fn new() -> Result<Self> {
            #[cfg(target_os = "windows")]
            unsafe {
                // Physical pixels everywhere, so capture and input agree on HiDPI screens.
                use windows_sys::Win32::UI::HiDpi::{
                    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
                };
                SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            }
            let settings = Settings { linux_delay: 1, ..Settings::default() };
            let enigo = Enigo::new(&settings).map_err(|e| anyhow!("input backend: {e}"))?;
            Ok(Self {
                enigo,
                cap: capture::Backend::new()?,
                #[cfg(target_os = "windows")]
                uia: a11y::Uia::new().ok(),
                #[cfg(target_os = "linux")]
                atspi: if std::env::var_os("SEADIVE_NO_ATSPI").is_some() { None } else { atspi_tree::Tree::new().ok() },
            })
        }
    }

    fn btn(b: Btn) -> enigo::Button {
        match b {
            Btn::Left => enigo::Button::Left,
            Btn::Right => enigo::Button::Right,
            Btn::Middle => enigo::Button::Middle,
        }
    }

    pub fn key(name: &str) -> Result<Key> {
        Ok(match name {
            "ctrl" => Key::Control,
            "shift" => Key::Shift,
            "alt" => Key::Alt,
            "cmd" => Key::Meta,
            "enter" => Key::Return,
            "tab" => Key::Tab,
            "escape" => Key::Escape,
            "space" => Key::Space,
            "backspace" => Key::Backspace,
            "delete" => Key::Delete,
            "home" => Key::Home,
            "end" => Key::End,
            "pageup" => Key::PageUp,
            "pagedown" => Key::PageDown,
            "up" => Key::UpArrow,
            "down" => Key::DownArrow,
            "left" => Key::LeftArrow,
            "right" => Key::RightArrow,
            "capslock" => Key::CapsLock,
            "f1" => Key::F1,
            "f2" => Key::F2,
            "f3" => Key::F3,
            "f4" => Key::F4,
            "f5" => Key::F5,
            "f6" => Key::F6,
            "f7" => Key::F7,
            "f8" => Key::F8,
            "f9" => Key::F9,
            "f10" => Key::F10,
            "f11" => Key::F11,
            "f12" => Key::F12,
            "plus" => Key::Unicode('+'),
            "minus" => Key::Unicode('-'),
            other => {
                let mut cs = other.chars();
                match (cs.next(), cs.next()) {
                    (Some(c), None) => Key::Unicode(c),
                    _ => bail!("unknown key {other:?}"),
                }
            }
        })
    }

    impl Desktop for Native {
        fn name(&self) -> &'static str {
            capture::Backend::NAME
        }
        fn capture(&mut self) -> Result<Capture> {
            self.cap.grab()
        }
        fn elements(&mut self, limit: usize) -> Result<Vec<Element>> {
            #[cfg(target_os = "windows")]
            if let Some(u) = self.uia.as_ref() {
                return u.foreground(limit);
            }
            #[cfg(target_os = "linux")]
            if let Some(t) = self.atspi.as_ref() {
                let title = self.cap.active_title();
                return t.foreground(limit, title.as_deref());
            }
            let _ = limit;
            Ok(Vec::new())
        }
        fn window_title(&mut self) -> Option<String> {
            self.cap.active_title().filter(|t| !t.trim().is_empty())
        }
        fn move_to(&mut self, x: i32, y: i32) -> Result<()> {
            self.enigo.move_mouse(x, y, Coordinate::Abs).map_err(|e| anyhow!("move: {e}"))
        }
        fn button(&mut self, b: Btn, down: bool) -> Result<()> {
            let d = if down { Direction::Press } else { Direction::Release };
            self.enigo.button(btn(b), d).map_err(|e| anyhow!("button: {e}"))
        }
        fn click(&mut self, b: Btn, count: u32) -> Result<()> {
            for i in 0..count.max(1) {
                if i > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(40));
                }
                self.enigo.button(btn(b), Direction::Click).map_err(|e| anyhow!("click: {e}"))?;
            }
            Ok(())
        }
        fn scroll(&mut self, dx: i32, dy: i32) -> Result<()> {
            if dy != 0 {
                self.enigo.scroll(dy, Axis::Vertical).map_err(|e| anyhow!("scroll: {e}"))?;
            }
            if dx != 0 {
                self.enigo.scroll(dx, Axis::Horizontal).map_err(|e| anyhow!("scroll: {e}"))?;
            }
            Ok(())
        }
        fn chord(&mut self, keys: &[String]) -> Result<()> {
            let ks: Vec<Key> = keys.iter().map(|k| key(k)).collect::<Result<_>>()?;
            let Some((last, mods)) = ks.split_last() else { bail!("empty chord") };
            let mut held = Vec::new();
            let mut res = Ok(());
            for m in mods {
                if let Err(e) = self.enigo.key(*m, Direction::Press) {
                    res = Err(anyhow!("key: {e}"));
                    break;
                }
                held.push(*m);
            }
            if res.is_ok() {
                res = self.enigo.key(*last, Direction::Click).map_err(|e| anyhow!("key: {e}"));
            }
            // Always release what we pressed, even after an error.
            for m in held.iter().rev() {
                let _ = self.enigo.key(*m, Direction::Release);
            }
            res
        }
        fn type_text(&mut self, text: &str) -> Result<()> {
            // Newlines as Enter presses: some apps drop a literal "\n".
            for (i, part) in text.split('\n').enumerate() {
                if i > 0 {
                    self.enigo.key(Key::Return, Direction::Click).map_err(|e| anyhow!("key: {e}"))?;
                }
                if !part.is_empty() {
                    self.enigo.text(part).map_err(|e| anyhow!("type: {e}"))?;
                }
            }
            Ok(())
        }
        fn cursor(&mut self) -> Result<(i32, i32)> {
            self.enigo.location().map_err(|e| anyhow!("cursor: {e}"))
        }
    }

    // ------------------------------------------------------------ capture ---

    #[cfg(target_os = "linux")]
    pub mod capture {
        use super::super::Capture;
        use anyhow::{anyhow, Result};
        use image::RgbaImage;
        use x11rb::connection::Connection;
        use x11rb::protocol::xproto::{ConnectionExt, ImageFormat};
        use x11rb::rust_connection::RustConnection;

        /// X11 root-window capture. Pure Rust, no C libraries.
        pub struct Backend {
            conn: RustConnection,
            root: u32,
            w: u16,
            h: u16,
            depth: u8,
        }

        impl Backend {
            pub const NAME: &'static str = "x11";
            pub fn new() -> Result<Self> {
                let (conn, screen_num) = x11rb::connect(None)
                    .map_err(|e| anyhow!("X11 display: {e} (Wayland: use an X11 session or XWayland)"))?;
                let s = &conn.setup().roots[screen_num];
                Ok(Self { root: s.root, w: s.width_in_pixels, h: s.height_in_pixels, depth: s.root_depth, conn })
            }
            pub fn grab(&mut self) -> Result<Capture> {
                let reply = self.conn.get_image(ImageFormat::Z_PIXMAP, self.root, 0, 0, self.w, self.h, !0)?.reply()?;
                let (w, h) = (self.w as u32, self.h as u32);
                let data = reply.data;
                let bpp = data.len() / (w as usize * h as usize).max(1);
                if bpp != 4 || self.depth < 24 {
                    return Err(anyhow!("unsupported X11 visual: depth {} with {bpp} bytes per pixel", self.depth));
                }
                // BGRX little-endian to RGBA.
                let mut rgba = Vec::with_capacity(data.len());
                for px in data.chunks_exact(4) {
                    rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
                }
                let img = RgbaImage::from_raw(w, h, rgba).ok_or_else(|| anyhow!("bad frame size"))?;
                Ok(Capture { img, origin: (0, 0) })
            }

            /// `_NET_ACTIVE_WINDOW`, then its `_NET_WM_NAME` (or `WM_NAME`).
            pub fn active_title(&self) -> Option<String> {
                use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};
                let atom = |n: &str| self.conn.intern_atom(false, n.as_bytes()).ok()?.reply().ok().map(|r| r.atom);
                let active = atom("_NET_ACTIVE_WINDOW")?;
                let r = self.conn.get_property(false, self.root, active, AtomEnum::WINDOW, 0, 1).ok()?.reply().ok()?;
                let win = r.value32()?.next()?;
                if win == 0 {
                    return None;
                }
                let utf8 = atom("UTF8_STRING")?;
                let name = atom("_NET_WM_NAME")?;
                let r = self.conn.get_property(false, win, name, utf8, 0, 1024).ok()?.reply().ok()?;
                if !r.value.is_empty() {
                    return Some(String::from_utf8_lossy(&r.value).into_owned());
                }
                let r = self
                    .conn
                    .get_property(false, win, AtomEnum::WM_NAME, AtomEnum::STRING, 0, 1024)
                    .ok()?
                    .reply()
                    .ok()?;
                Some(String::from_utf8_lossy(&r.value).into_owned())
            }
        }
    }

    #[cfg(any(target_os = "windows", target_os = "macos"))]
    pub mod capture {
        use super::super::Capture;
        use anyhow::{anyhow, Result};

        /// Capture through xcap: the primary monitor, one chosen monitor, or all
        /// of them stitched into one picture of the whole desktop.
        pub struct Backend {
            monitors: Vec<xcap::Monitor>,
        }

        impl Backend {
            #[cfg(target_os = "windows")]
            pub const NAME: &'static str = "windows";
            #[cfg(target_os = "macos")]
            pub const NAME: &'static str = "macos";
            pub fn new() -> Result<Self> {
                let sel = std::env::var("SEADIVE_MONITOR").unwrap_or_default();
                let mons = xcap::Monitor::all().map_err(|e| anyhow!("monitors: {e}"))?;
                let primary = mons
                    .iter()
                    .find(|m| m.is_primary().unwrap_or(false))
                    .or_else(|| mons.first())
                    .cloned()
                    .ok_or_else(|| anyhow!("no monitor found"))?;
                let monitors = match sel.trim() {
                    "all" => mons,
                    "" | "primary" => vec![primary],
                    n => {
                        let i: usize = n.parse().map_err(|_| anyhow!("monitor must be primary, all or a number"))?;
                        let m = mons.get(i.saturating_sub(1)).cloned();
                        vec![m.ok_or_else(|| anyhow!("there is no monitor {i}; this computer has {}", mons.len()))?]
                    }
                };
                Ok(Self { monitors })
            }
            pub fn grab(&mut self) -> Result<Capture> {
                if self.monitors.len() == 1 {
                    let m = &self.monitors[0];
                    let img = m.capture_image().map_err(|e| anyhow!("capture: {e}"))?;
                    return Ok(Capture { img, origin: (m.x().unwrap_or(0), m.y().unwrap_or(0)) });
                }
                // Several monitors: place each picture where it sits on the desktop.
                let mut shots = Vec::with_capacity(self.monitors.len());
                for m in &self.monitors {
                    let img = m.capture_image().map_err(|e| anyhow!("capture: {e}"))?;
                    shots.push((m.x().unwrap_or(0), m.y().unwrap_or(0), img));
                }
                let min_x = shots.iter().map(|s| s.0).min().unwrap_or(0);
                let min_y = shots.iter().map(|s| s.1).min().unwrap_or(0);
                let max_x = shots.iter().map(|s| s.0 + s.2.width() as i32).max().unwrap_or(1);
                let max_y = shots.iter().map(|s| s.1 + s.2.height() as i32).max().unwrap_or(1);
                let mut canvas = image::RgbaImage::new((max_x - min_x) as u32, (max_y - min_y) as u32);
                for (x, y, img) in &shots {
                    image::imageops::replace(&mut canvas, img, (*x - min_x) as i64, (*y - min_y) as i64);
                }
                Ok(Capture { img: canvas, origin: (min_x, min_y) })
            }

            #[cfg(target_os = "windows")]
            pub fn active_title(&self) -> Option<String> {
                use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowTextW};
                let mut buf = [0u16; 512];
                let n = unsafe {
                    let hwnd = GetForegroundWindow();
                    if hwnd.is_null() {
                        return None;
                    }
                    GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32)
                };
                (n > 0).then(|| String::from_utf16_lossy(&buf[..n as usize]))
            }

            #[cfg(target_os = "macos")]
            pub fn active_title(&self) -> Option<String> {
                let out = std::process::Command::new("osascript")
                    .args(["-e", "tell application \"System Events\" to get name of first application process whose frontmost is true"])
                    .output()
                    .ok()?;
                out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
            }
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    pub mod capture {
        use super::super::Capture;
        use anyhow::{bail, Result};
        pub struct Backend;
        impl Backend {
            pub const NAME: &'static str = "unsupported";
            pub fn new() -> Result<Self> {
                bail!("screen capture is not supported on this OS")
            }
            pub fn grab(&mut self) -> Result<Capture> {
                bail!("screen capture is not supported on this OS")
            }
            pub fn active_title(&self) -> Option<String> {
                None
            }
        }
    }

    // ------------------------------------------------------- Linux AT-SPI ---

    /// The controls of the focused window from the Linux accessibility bus
    /// (GTK, Qt, Firefox, Chrome, LibreOffice and most desktop apps).
    #[cfg(target_os = "linux")]
    pub mod atspi_tree {
        use super::super::Element;
        use anyhow::{anyhow, Result};
        use atspi::proxy::accessible::{AccessibleProxy, ObjectRefExt};
        use atspi::proxy::proxy_ext::ProxyExt;
        use atspi::{CoordType, Role, State};
        use std::time::{Duration, Instant};

        pub struct Tree {
            rt: tokio::runtime::Runtime,
            conn: atspi::AccessibilityConnection,
        }

        fn kind(r: Role) -> Option<&'static str> {
            Some(match r {
                Role::Button | Role::PushButtonMenu | Role::ToggleButton => "button",
                Role::CheckBox | Role::CheckMenuItem => "checkbox",
                Role::RadioButton | Role::RadioMenuItem => "radio",
                Role::Entry | Role::PasswordText | Role::Text | Role::Terminal | Role::Autocomplete => "edit",
                Role::ComboBox => "combobox",
                Role::Link => "link",
                Role::MenuItem => "menuitem",
                Role::PageTab => "tab",
                Role::ListItem | Role::TreeItem => "item",
                Role::Slider | Role::SpinButton => "slider",
                _ => return None,
            })
        }

        impl Tree {
            pub fn new() -> Result<Self> {
                let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
                let conn = rt
                    .block_on(async {
                        tokio::time::timeout(Duration::from_secs(2), atspi::AccessibilityConnection::new()).await
                    })
                    .map_err(|_| anyhow!("the accessibility bus did not answer"))?
                    .map_err(|e| anyhow!("accessibility bus: {e}"))?;
                Ok(Self { rt, conn })
            }

            /// Interactive controls of the active window (or the one titled `title`).
            pub fn foreground(&self, limit: usize, title: Option<&str>) -> Result<Vec<Element>> {
                let conn = self.conn.connection();
                let fut = async {
                    let root = self.conn.root_accessible_on_registry().await?;
                    let mut frames: Vec<(AccessibleProxy<'_>, bool, bool)> = vec![];
                    for app in root.get_children().await.unwrap_or_default() {
                        let Ok(app) = app.into_accessible_proxy(conn).await else { continue };
                        for f in app.get_children().await.unwrap_or_default() {
                            let Ok(f) = f.into_accessible_proxy(conn).await else { continue };
                            let st = f.get_state().await.unwrap_or_default();
                            if !st.contains(State::Showing) {
                                continue;
                            }
                            let named = match title {
                                Some(t) => f.name().await.map(|n| !n.is_empty() && t.contains(&n)).unwrap_or(false),
                                None => false,
                            };
                            frames.push((f, st.contains(State::Active), named));
                        }
                    }
                    // The active window, else the one with the focused title, else the newest.
                    let pick = frames
                        .iter()
                        .position(|f| f.1)
                        .or_else(|| frames.iter().position(|f| f.2))
                        .or_else(|| frames.len().checked_sub(1));
                    let Some(i) = pick else { return Ok::<_, anyhow::Error>(vec![]) };
                    let frame = frames.swap_remove(i).0;
                    let t0 = Instant::now();
                    let mut out = vec![];
                    let mut queue = std::collections::VecDeque::from([(frame, 0u32)]);
                    let mut visited = 0;
                    while let Some((a, depth)) = queue.pop_front() {
                        visited += 1;
                        if out.len() >= limit || visited > limit * 15 || t0.elapsed() > Duration::from_millis(700) {
                            break;
                        }
                        let st = a.get_state().await.unwrap_or_default();
                        if depth > 0 && !st.contains(State::Showing) {
                            continue;
                        }
                        let role = a.get_role().await.unwrap_or(Role::Invalid);
                        if let Some(k) = kind(role) {
                            if let Ok(c) = a.proxies().await {
                                if let Ok(comp) = c.component().await {
                                    if let Ok((x, y, w, h)) = comp.get_extents(CoordType::Screen).await {
                                        if w > 2 && h > 2 {
                                            let mut name = a.name().await.unwrap_or_default();
                                            if name.is_empty() {
                                                name = a.description().await.unwrap_or_default();
                                            }
                                            out.push(Element {
                                                id: out.len() + 1,
                                                role: k.into(),
                                                name: name.chars().take(80).collect(),
                                                x,
                                                y,
                                                w,
                                                h,
                                                enabled: st.contains(State::Sensitive) || st.contains(State::Enabled),
                                            });
                                        }
                                    }
                                }
                            }
                        }
                        if depth < 25 {
                            for ch in a.get_children().await.unwrap_or_default() {
                                if let Ok(p) = ch.into_accessible_proxy(conn).await {
                                    queue.push_back((p, depth + 1));
                                }
                            }
                        }
                    }
                    Ok(out)
                };
                self.rt
                    .block_on(async { tokio::time::timeout(Duration::from_secs(2), fut).await })
                    .map_err(|_| anyhow!("accessibility tree timed out"))?
            }
        }
    }

    // --------------------------------------------------- Windows UI Automation ---

    #[cfg(target_os = "windows")]
    pub mod a11y {
        use super::super::Element;
        use anyhow::{anyhow, Result};
        use uiautomation::types::{ControlType, Handle};
        use uiautomation::{UIAutomation, UIElement, UITreeWalker};

        pub struct Uia {
            auto: UIAutomation,
            walker: UITreeWalker,
        }

        const INTERACTIVE: &[ControlType] = &[
            ControlType::Button,
            ControlType::CheckBox,
            ControlType::ComboBox,
            ControlType::Edit,
            ControlType::Hyperlink,
            ControlType::ListItem,
            ControlType::MenuItem,
            ControlType::RadioButton,
            ControlType::TabItem,
            ControlType::TreeItem,
            ControlType::SplitButton,
            ControlType::Slider,
            ControlType::Document,
            ControlType::DataItem,
            ControlType::Spinner,
        ];

        impl Uia {
            pub fn new() -> Result<Self> {
                let auto = UIAutomation::new().map_err(|e| anyhow!("UI Automation: {e}"))?;
                let walker = auto.get_control_view_walker().map_err(|e| anyhow!("{e}"))?;
                Ok(Self { auto, walker })
            }

            /// Breadth-first walk of the foreground window's control view.
            pub fn foreground(&self, limit: usize) -> Result<Vec<Element>> {
                let hwnd = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
                if hwnd.is_null() {
                    return Ok(Vec::new());
                }
                let root = self.auto.element_from_handle(Handle::from(hwnd as isize)).map_err(|e| anyhow!("{e}"))?;
                let mut out = Vec::new();
                let mut queue: std::collections::VecDeque<(UIElement, u32)> = std::collections::VecDeque::new();
                queue.push_back((root, 0));
                let mut visited = 0usize;
                while let Some((el, depth)) = queue.pop_front() {
                    visited += 1;
                    if out.len() >= limit || visited > limit * 12 {
                        break;
                    }
                    if let Some(e) = self.describe(&el, out.len() + 1) {
                        out.push(e);
                    }
                    if depth >= 14 {
                        continue;
                    }
                    let mut child = self.walker.get_first_child(&el).ok();
                    while let Some(c) = child {
                        let next = self.walker.get_next_sibling(&c).ok();
                        queue.push_back((c, depth + 1));
                        child = next;
                    }
                }
                Ok(out)
            }

            fn describe(&self, el: &UIElement, id: usize) -> Option<Element> {
                if el.is_offscreen().unwrap_or(false) {
                    return None;
                }
                let ct = el.get_control_type().ok()?;
                let name = el.get_name().unwrap_or_default();
                let interactive = INTERACTIVE.contains(&ct) || el.is_keyboard_focusable().unwrap_or(false);
                if !interactive && name.trim().is_empty() {
                    return None;
                }
                if !interactive && ct != ControlType::Text {
                    return None;
                }
                let r = el.get_bounding_rectangle().ok()?;
                let (x, y) = (r.get_left(), r.get_top());
                let (w, h) = (r.get_right() - x, r.get_bottom() - y);
                if w < 3 || h < 3 {
                    return None;
                }
                let role = format!("{ct:?}").to_lowercase();
                let mut name: String = name.split_whitespace().collect::<Vec<_>>().join(" ");
                if name.chars().count() > 60 {
                    name = name.chars().take(57).collect::<String>() + "...";
                }
                Some(Element { id, role, name, x, y, w, h, enabled: el.is_enabled().unwrap_or(true) })
            }
        }
    }
}

// ------------------------------------------------------------------ fake ---

/// A simulated app for tests, demos and the offline benchmark: a search box,
/// a Search button and a Send button. It reacts to clicks and typing, and
/// exposes its controls through [`Desktop::elements`].
pub mod fake {
    use super::*;
    use image::Rgba;

    pub struct Fake {
        pub w: u32,
        pub h: u32,
        pub cursor: (i32, i32),
        pub focused: bool,
        pub text: String,
        pub searched: Option<String>,
        pub sent: u32,
        pub scroll: i32,
        pub log: Vec<String>,
    }

    pub const FIELD: (i32, i32, i32, i32) = (160, 120, 640, 56);
    pub const SEARCH: (i32, i32, i32, i32) = (820, 120, 160, 56);
    pub const SEND: (i32, i32, i32, i32) = (1040, 120, 140, 56);

    impl Default for Fake {
        fn default() -> Self {
            Self {
                w: 1280,
                h: 720,
                cursor: (640, 360),
                focused: false,
                text: String::new(),
                searched: None,
                sent: 0,
                scroll: 0,
                log: Vec::new(),
            }
        }
    }

    fn inside(p: (i32, i32), r: (i32, i32, i32, i32)) -> bool {
        p.0 >= r.0 && p.0 < r.0 + r.2 && p.1 >= r.1 && p.1 < r.1 + r.3
    }

    fn fill(img: &mut RgbaImage, r: (i32, i32, i32, i32), c: [u8; 3]) {
        for y in r.1.max(0)..(r.1 + r.3).min(img.height() as i32) {
            for x in r.0.max(0)..(r.0 + r.2).min(img.width() as i32) {
                img.put_pixel(x as u32, y as u32, Rgba([c[0], c[1], c[2], 255]));
            }
        }
    }

    impl Desktop for Fake {
        fn name(&self) -> &'static str {
            "fake"
        }
        fn window_title(&mut self) -> Option<String> {
            Some("SeaDive Test App".into())
        }
        fn capture(&mut self) -> Result<Capture> {
            let mut img = RgbaImage::from_pixel(self.w, self.h, Rgba([245, 246, 248, 255]));
            fill(&mut img, (0, 0, self.w as i32, 64), [32, 64, 96]);
            let fc = if self.focused { [210, 230, 255] } else { [255, 255, 255] };
            fill(&mut img, FIELD, fc);
            // One dark bar per typed character stands in for text.
            for (i, _) in self.text.chars().take(60).enumerate() {
                fill(&mut img, (FIELD.0 + 10 + i as i32 * 10, FIELD.1 + 18, 7, 20), [20, 20, 20]);
            }
            fill(&mut img, SEARCH, [40, 120, 220]);
            fill(&mut img, SEND, if self.sent > 0 { [40, 160, 80] } else { [200, 60, 60] });
            if self.searched.is_some() {
                for row in 0..5 {
                    fill(&mut img, (160, 240 + row * 70 - self.scroll * 10, 900, 50), [225, 228, 235]);
                }
            }
            Ok(Capture { img, origin: (0, 0) })
        }
        fn elements(&mut self, _limit: usize) -> Result<Vec<Element>> {
            let el = |id, role: &str, name: &str, r: (i32, i32, i32, i32)| Element {
                id,
                role: role.into(),
                name: name.into(),
                x: r.0,
                y: r.1,
                w: r.2,
                h: r.3,
                enabled: true,
            };
            Ok(vec![el(1, "edit", "Search", FIELD), el(2, "button", "Search", SEARCH), el(3, "button", "Send", SEND)])
        }
        fn move_to(&mut self, x: i32, y: i32) -> Result<()> {
            self.cursor = (x, y);
            self.log.push(format!("move {x} {y}"));
            Ok(())
        }
        fn button(&mut self, b: Btn, down: bool) -> Result<()> {
            if down {
                return Ok(());
            }
            self.log.push(format!("up {b:?} {} {}", self.cursor.0, self.cursor.1));
            if b != Btn::Left {
                return Ok(());
            }
            self.focused = inside(self.cursor, FIELD);
            if inside(self.cursor, SEARCH) {
                self.searched = Some(self.text.clone());
            }
            if inside(self.cursor, SEND) {
                self.sent += 1;
            }
            Ok(())
        }
        fn scroll(&mut self, _dx: i32, dy: i32) -> Result<()> {
            self.scroll += dy;
            self.log.push(format!("scroll {dy}"));
            Ok(())
        }
        fn chord(&mut self, keys: &[String]) -> Result<()> {
            self.log.push(format!("press {}", keys.join("+")));
            if keys == ["enter"] && self.focused {
                self.searched = Some(self.text.clone());
            }
            if keys == ["ctrl", "a"] || keys == ["cmd", "a"] {
                self.text.clear();
            }
            Ok(())
        }
        fn type_text(&mut self, text: &str) -> Result<()> {
            self.log.push(format!("type {text}"));
            if self.focused {
                self.text.push_str(text);
            }
            Ok(())
        }
        fn cursor(&mut self) -> Result<(i32, i32)> {
            Ok(self.cursor)
        }
        fn open(&mut self, target: &str) -> Result<()> {
            self.log.push(format!("open {target}"));
            Ok(())
        }
        fn state(&self) -> serde_json::Value {
            serde_json::json!({
                "text": self.text, "focused": self.focused, "searched": self.searched,
                "sent": self.sent, "scroll": self.scroll, "cursor": [self.cursor.0, self.cursor.1], "log": self.log,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chords_split_and_normalise() {
        assert_eq!(split_chord("Ctrl+Shift+T"), vec!["ctrl", "shift", "t"]);
        assert_eq!(split_chord("ctrl++"), vec!["ctrl", "+"]);
        assert_eq!(split_chord("win+r"), vec!["cmd", "r"]);
        assert_eq!(split_chord("Return"), vec!["enter"]);
        assert_eq!(split_chord("alt+f4"), vec!["alt", "f4"]);
    }

    #[tokio::test]
    async fn desk_thread_runs_jobs() {
        let desk = DeskHandle::spawn(|| Ok(Box::new(fake::Fake::default()) as Box<dyn Desktop>)).unwrap();
        assert_eq!(desk.backend, "fake");
        desk.input(|d| d.move_to(200, 140)).await.unwrap();
        assert_eq!(desk.run(|d| d.cursor()).await.unwrap(), (200, 140));
        assert_eq!(desk.inject.expect_x.load(Ordering::SeqCst), 200);
    }
}
