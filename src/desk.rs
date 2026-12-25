//! The desk: one OS thread that owns screen capture, the accessibility tree
//! and input. Platform handles (COM on Windows, CoreGraphics on macOS, X11
//! connections on Linux) never cross threads; the rest of the program talks to
//! the desk through [`DeskHandle`].

use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::sync::{mpsc, Arc};

use anyhow::{anyhow, bail, Result};
use image::RgbaImage;
use serde::Serialize;

use crate::command::{Btn, WinAction};

/// One accessible control, in physical screen pixels.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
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
    /// Program behind the focused window (`chrome`, `notepad`...), when the OS tells.
    fn window_app(&mut self) -> Option<String> {
        None
    }
    /// Whether the keyboard focus is in a password field. `None` when the OS does not tell.
    fn focus_is_password(&mut self) -> Option<bool> {
        None
    }
    /// Titles of the open windows, front one first where known.
    fn windows(&mut self) -> Result<Vec<String>> {
        bail!("listing windows is not supported here")
    }
    /// Acts on the first window whose title contains `title` (any case). Returns its full title.
    fn window(&mut self, _action: WinAction, _title: &str) -> Result<String> {
        bail!("window control is not supported here")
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
    /// SeaDive itself clicked or typed a moment ago.
    pub fn just_now(&self) -> bool {
        crate::now_ms().saturating_sub(self.last_inject_ms.load(Ordering::SeqCst)) < 600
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

/// Mac programs move the mouse in points; screenshots and controls are in pixels.
#[cfg(target_os = "macos")]
fn scale() -> f64 {
    static K: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    *K.get_or_init(|| {
        let l = xcap::Monitor::all().unwrap_or_default();
        let m = l.into_iter().find(|m| m.is_primary().unwrap_or(false));
        m.and_then(|m| m.scale_factor().ok()).map(|s| s as f64).filter(|s| *s > 0.0).unwrap_or(1.0)
    })
}

/// A mouse position of the system, in the pixels everything here uses.
pub fn pixels(p: (i32, i32)) -> (i32, i32) {
    #[cfg(target_os = "macos")]
    return ((p.0 as f64 * scale()).round() as i32, (p.1 as f64 * scale()).round() as i32);
    #[cfg(not(target_os = "macos"))]
    p
}

fn points(p: (i32, i32)) -> (i32, i32) {
    #[cfg(target_os = "macos")]
    return ((p.0 as f64 / scale()).round() as i32, (p.1 as f64 / scale()).round() as i32);
    #[cfg(not(target_os = "macos"))]
    p
}

pub mod native {
    use super::*;
    use enigo::{Axis, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings};

    pub struct Native {
        enigo: Enigo,
        cap: capture::Backend,
        /// Where we last put the pointer, for desktops that do not say (Wayland).
        last: Option<(i32, i32)>,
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
                last: None,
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
            self.cap.name()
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
                let (origin, wayland) = self.cap.control_origin();
                return t.foreground(limit, title.as_deref(), origin, wayland);
            }
            #[cfg(target_os = "macos")]
            return ax::foreground(limit);
            #[allow(unreachable_code)]
            {
                let _ = limit;
                Ok(Vec::new())
            }
        }
        fn focus_is_password(&mut self) -> Option<bool> {
            #[cfg(target_os = "windows")]
            return self.uia.as_ref()?.focus_is_password();
            #[cfg(target_os = "macos")]
            return ax::focus_is_password();
            #[cfg(not(any(target_os = "windows", target_os = "macos")))]
            None
        }
        fn window_title(&mut self) -> Option<String> {
            self.cap.active_title().filter(|t| !t.trim().is_empty())
        }
        fn window_app(&mut self) -> Option<String> {
            self.cap.active_app().filter(|t| !t.trim().is_empty())
        }
        fn windows(&mut self) -> Result<Vec<String>> {
            self.cap.windows()
        }
        fn window(&mut self, action: WinAction, title: &str) -> Result<String> {
            self.cap.window(action, title)
        }
        fn move_to(&mut self, x: i32, y: i32) -> Result<()> {
            let (px, py) = super::points((x, y));
            self.enigo.move_mouse(px, py, Coordinate::Abs).map_err(|e| anyhow!("move: {e}"))?;
            self.last = Some((x, y));
            Ok(())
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
            match (self.enigo.location(), self.last) {
                (Ok(p), _) => Ok(super::pixels(p)),
                (Err(_), Some(p)) => Ok(p),
                (Err(e), None) => Err(anyhow!("cursor: {e}")),
            }
        }
    }

    // ------------------------------------------------------------ capture ---

    #[cfg(target_os = "linux")]
    pub mod capture {
        use super::super::{Capture, WinAction};
        use anyhow::{anyhow, Result};
        use image::RgbaImage;
        use x11rb::connection::Connection;
        use x11rb::protocol::xproto::{AtomEnum, ClientMessageEvent, ConnectionExt, EventMask, ImageFormat};
        use x11rb::rust_connection::RustConnection;

        /// X11, or Wayland when that is the session.
        pub enum Backend {
            X11(Box<X11>),
            Wayland(super::wayland::Wayland),
        }

        impl Backend {
            pub fn new() -> Result<Self> {
                if super::wayland::is_session() {
                    return Ok(Backend::Wayland(super::wayland::Wayland::new()?));
                }
                Ok(Backend::X11(Box::new(X11::new()?)))
            }
            pub fn name(&self) -> &'static str {
                match self {
                    Backend::X11(_) => "x11",
                    Backend::Wayland(_) => "wayland",
                }
            }
            pub fn grab(&mut self) -> Result<Capture> {
                match self {
                    Backend::X11(b) => b.grab(),
                    Backend::Wayland(b) => b.grab(),
                }
            }
            pub fn active_title(&self) -> Option<String> {
                match self {
                    Backend::X11(b) => b.active_title(),
                    Backend::Wayland(b) => b.active().map(|w| w.title),
                }
            }
            pub fn active_app(&self) -> Option<String> {
                match self {
                    Backend::X11(b) => b.active_app(),
                    Backend::Wayland(b) => b.active().map(|w| w.app),
                }
            }
            pub fn windows(&self) -> Result<Vec<String>> {
                match self {
                    Backend::X11(b) => b.windows(),
                    Backend::Wayland(b) => b.windows(),
                }
            }
            pub fn window(&self, action: WinAction, title: &str) -> Result<String> {
                match self {
                    Backend::X11(b) => b.window(action, title),
                    Backend::Wayland(b) => b.window(action, title),
                }
            }
            /// Where the focused window starts on the screen, and whether its app is a
            /// Wayland one (those do not know where they are; the compositor does).
            pub fn control_origin(&self) -> ((i32, i32), bool) {
                match self {
                    Backend::X11(b) => (b.active_origin().unwrap_or((0, 0)), false),
                    Backend::Wayland(b) => b.active().map(|w| ((w.x, w.y), !w.xwayland)).unwrap_or(((0, 0), true)),
                }
            }
        }

        /// X11 root-window capture. Pure Rust, no C libraries.
        pub struct X11 {
            conn: RustConnection,
            root: u32,
            w: u16,
            h: u16,
            depth: u8,
        }

        impl X11 {
            pub fn new() -> Result<Self> {
                let (conn, screen_num) = x11rb::connect(None).map_err(|e| anyhow!("X11 display: {e}"))?;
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

            fn atom(&self, n: &str) -> Option<u32> {
                Some(self.conn.intern_atom(false, n.as_bytes()).ok()?.reply().ok()?.atom)
            }

            fn active(&self) -> Option<u32> {
                let a = self.atom("_NET_ACTIVE_WINDOW")?;
                let r = self.conn.get_property(false, self.root, a, AtomEnum::WINDOW, 0, 1).ok()?.reply().ok()?;
                let w = r.value32()?.next()?;
                (w != 0).then_some(w)
            }

            /// `_NET_WM_NAME`, or the older `WM_NAME`.
            fn title_of(&self, win: u32) -> Option<String> {
                let (utf8, name) = (self.atom("UTF8_STRING")?, self.atom("_NET_WM_NAME")?);
                let r = self.conn.get_property(false, win, name, utf8, 0, 1024).ok()?.reply().ok()?;
                if !r.value.is_empty() {
                    return Some(String::from_utf8_lossy(&r.value).into_owned());
                }
                let old = AtomEnum::WM_NAME;
                let r = self.conn.get_property(false, win, old, AtomEnum::STRING, 0, 1024).ok()?.reply().ok()?;
                Some(String::from_utf8_lossy(&r.value).into_owned())
            }

            pub fn active_title(&self) -> Option<String> {
                self.title_of(self.active()?)
            }

            fn active_origin(&self) -> Option<(i32, i32)> {
                let r = self.conn.translate_coordinates(self.active()?, self.root, 0, 0).ok()?.reply().ok()?;
                Some((r.dst_x as i32, r.dst_y as i32))
            }

            /// The window's class, e.g. `google-chrome`.
            pub fn active_app(&self) -> Option<String> {
                let (win, class) = (self.active()?, AtomEnum::WM_CLASS);
                let r = self.conn.get_property(false, win, class, AtomEnum::STRING, 0, 256).ok()?.reply().ok()?;
                let s = String::from_utf8_lossy(&r.value).into_owned();
                s.split('\0').rfind(|p| !p.is_empty()).map(String::from)
            }

            fn list(&self) -> Result<Vec<(u32, String)>> {
                let a = self.atom("_NET_CLIENT_LIST_STACKING").ok_or_else(|| anyhow!("no window list"))?;
                let r = self.conn.get_property(false, self.root, a, AtomEnum::WINDOW, 0, 1024)?.reply()?;
                let mut v: Vec<u32> = r.value32().map(|i| i.collect()).unwrap_or_default();
                if v.is_empty() {
                    let a = self.atom("_NET_CLIENT_LIST").ok_or_else(|| anyhow!("no window list"))?;
                    let r = self.conn.get_property(false, self.root, a, AtomEnum::WINDOW, 0, 1024)?.reply()?;
                    v = r.value32().map(|i| i.collect()).unwrap_or_default();
                }
                v.reverse(); // the front window first
                Ok(v.into_iter().filter_map(|w| Some((w, self.title_of(w)?))).filter(|(_, t)| !t.is_empty()).collect())
            }

            pub fn windows(&self) -> Result<Vec<String>> {
                Ok(self.list()?.into_iter().map(|(_, t)| t).collect())
            }

            pub fn window(&self, action: WinAction, title: &str) -> Result<String> {
                let want = title.to_lowercase();
                let (win, full) =
                    self.list()?.into_iter().find(|(_, t)| t.to_lowercase().contains(&want)).ok_or_else(|| {
                        anyhow!("no open window has {title:?} in its title; use windows for the list")
                    })?;
                let send = |name: &str, d: [u32; 5]| -> Result<()> {
                    let ty = self.atom(name).ok_or_else(|| anyhow!("no {name}"))?;
                    let ev = ClientMessageEvent::new(32, win, ty, d);
                    let mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
                    self.conn.send_event(false, self.root, mask, ev)?;
                    self.conn.flush()?;
                    Ok(())
                };
                let horz = self.atom("_NET_WM_STATE_MAXIMIZED_HORZ").unwrap_or(0);
                let vert = self.atom("_NET_WM_STATE_MAXIMIZED_VERT").unwrap_or(0);
                match action {
                    WinAction::Focus => send("_NET_ACTIVE_WINDOW", [2, 0, 0, 0, 0])?,
                    WinAction::Maximize => {
                        send("_NET_ACTIVE_WINDOW", [2, 0, 0, 0, 0])?;
                        send("_NET_WM_STATE", [1, horz, vert, 2, 0])?
                    }
                    WinAction::Restore => {
                        send("_NET_WM_STATE", [0, horz, vert, 2, 0])?;
                        send("_NET_ACTIVE_WINDOW", [2, 0, 0, 0, 0])?
                    }
                    WinAction::Minimize => send("WM_CHANGE_STATE", [3, 0, 0, 0, 0])?,
                    WinAction::Close => send("_NET_CLOSE_WINDOW", [0, 2, 0, 0, 0])?,
                }
                Ok(full)
            }
        }
    }

    #[cfg(any(target_os = "windows", target_os = "macos"))]
    pub mod capture {
        use super::super::{Capture, WinAction};
        use anyhow::{anyhow, Result};

        /// Capture through xcap: the primary monitor, one chosen monitor, or all
        /// of them stitched into one picture of the whole desktop.
        pub struct Backend {
            monitors: Vec<xcap::Monitor>,
            #[cfg(target_os = "windows")]
            quick: quick::Quick,
        }

        /// The same picture faster: the memory for it is made once and used again,
        /// which matters because the screen is looked at many times for every step.
        #[cfg(target_os = "windows")]
        mod quick {
            use super::super::super::Capture;
            use windows::core::Interface;
            use windows::Win32::Graphics::Direct3D::*;
            use windows::Win32::Graphics::Direct3D11::*;
            use windows::Win32::Graphics::Dxgi::Common::*;
            use windows::Win32::Graphics::Dxgi::*;
            use windows_sys::Win32::Graphics::Gdi::*;

            #[derive(Default)]
            pub struct Quick {
                dc: usize,
                bits: usize,
                bmp: usize,
                size: (i32, i32),
                card: Option<Card>,
                misses: u32,
            }

            impl Quick {
                /// From the graphics card when it can, otherwise the old way.
                pub fn grab(&mut self, x: i32, y: i32, w: i32, h: i32) -> Option<Capture> {
                    if std::env::var_os("SEADIVE_SLOW_CAPTURE").is_some() {
                        return None;
                    }
                    if self.misses < 3 {
                        if self.card.is_none() {
                            self.card = Card::open(x, y, w, h).ok();
                        }
                        match self.card.as_mut().map(|c| c.grab()) {
                            Some(Ok(b)) => {
                                self.misses = 0;
                                let img = image::RgbaImage::from_raw(w as u32, h as u32, b)?;
                                return Some(Capture { img, origin: (x, y) });
                            }
                            // Another resolution, a locked screen, a game: open it again next time.
                            _ => {
                                self.card = None;
                                self.misses += 1;
                            }
                        }
                    }
                    self.copy(x, y, w, h)
                }

                fn copy(&mut self, x: i32, y: i32, w: i32, h: i32) -> Option<Capture> {
                    if w <= 0 || h <= 0 {
                        return None;
                    }
                    unsafe {
                        if self.size != (w, h) {
                            self.free();
                            let dc = CreateCompatibleDC(std::ptr::null_mut());
                            let mut info: BITMAPINFO = std::mem::zeroed();
                            info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
                            (info.bmiHeader.biWidth, info.bmiHeader.biHeight) = (w, -h);
                            (info.bmiHeader.biPlanes, info.bmiHeader.biBitCount) = (1, 32);
                            let mut bits = std::ptr::null_mut();
                            let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
                            if bmp.is_null() || bits.is_null() {
                                DeleteDC(dc);
                                return None;
                            }
                            SelectObject(dc, bmp as _);
                            (self.dc, self.bmp, self.bits, self.size) =
                                (dc as usize, bmp as usize, bits as usize, (w, h));
                        }
                        let screen = GetDC(std::ptr::null_mut());
                        let ok = BitBlt(self.dc as HDC, 0, 0, w, h, screen, x, y, SRCCOPY);
                        ReleaseDC(std::ptr::null_mut(), screen);
                        GdiFlush();
                        if ok == 0 {
                            return None;
                        }
                        let n = (w * h) as usize;
                        let from = std::slice::from_raw_parts(self.bits as *const u32, n);
                        let mut bytes = vec![0u8; n * 4];
                        // Blue, green, red, nothing becomes red, green, blue, solid.
                        for (d, p) in bytes.chunks_exact_mut(4).zip(from) {
                            let q = 0xff00_0000 | (p & 0xff00) | (p & 0xff) << 16 | (p >> 16 & 0xff);
                            d.copy_from_slice(&q.to_le_bytes());
                        }
                        let img = image::RgbaImage::from_raw(w as u32, h as u32, bytes)?;
                        Some(Capture { img, origin: (x, y) })
                    }
                }

                fn free(&mut self) {
                    unsafe {
                        if self.dc != 0 {
                            DeleteDC(self.dc as HDC);
                            DeleteObject(self.bmp as HBITMAP as _);
                        }
                    }
                    // Not a new one in its place: dropping the old one would come back here for ever.
                    (self.dc, self.bits, self.bmp, self.size) = (0, 0, 0, (0, 0));
                }
            }

            /// The picture the graphics card already has of one screen. When nothing
            /// changed it says so at once and the last picture is still right.
            struct Card {
                context: ID3D11DeviceContext,
                copy: IDXGIOutputDuplication,
                stage: ID3D11Texture2D,
                size: (usize, usize),
                last: Vec<u8>,
            }

            impl Card {
                fn open(x: i32, y: i32, w: i32, h: i32) -> windows::core::Result<Self> {
                    let no = || windows::core::Error::from(windows::Win32::Foundation::E_FAIL);
                    unsafe {
                        let f: IDXGIFactory1 = CreateDXGIFactory1()?;
                        let mut found = None;
                        // Laptops with two graphics cards: the one this screen hangs on.
                        'all: for a in 0.. {
                            let Ok(card) = f.EnumAdapters1(a) else { break };
                            for o in 0.. {
                                let Ok(out) = card.EnumOutputs(o) else { break };
                                let r = out.GetDesc()?.DesktopCoordinates;
                                if (r.left, r.top, r.right - r.left, r.bottom - r.top) == (x, y, w, h) {
                                    found = Some((card, out));
                                    break 'all;
                                }
                            }
                        }
                        let (card, out) = found.ok_or_else(no)?;
                        let (mut device, mut context) = (None, None);
                        D3D11CreateDevice(
                            &card,
                            D3D_DRIVER_TYPE_UNKNOWN,
                            Default::default(),
                            D3D11_CREATE_DEVICE_FLAG(0),
                            None,
                            D3D11_SDK_VERSION,
                            Some(&mut device),
                            None,
                            Some(&mut context),
                        )?;
                        let device: ID3D11Device = device.ok_or_else(no)?;
                        let copy = out.cast::<IDXGIOutput1>()?.DuplicateOutput(&device)?;
                        let d = copy.GetDesc();
                        let straight = d.Rotation == DXGI_MODE_ROTATION_IDENTITY || d.Rotation.0 == 0;
                        if !straight || d.ModeDesc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
                            return Err(no());
                        }
                        let t = D3D11_TEXTURE2D_DESC {
                            Width: w as u32,
                            Height: h as u32,
                            MipLevels: 1,
                            ArraySize: 1,
                            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                            Usage: D3D11_USAGE_STAGING,
                            BindFlags: 0,
                            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                            MiscFlags: 0,
                        };
                        let mut stage = None;
                        device.CreateTexture2D(&t, None, Some(&mut stage))?;
                        Ok(Card {
                            context: context.ok_or_else(no)?,
                            copy,
                            stage: stage.ok_or_else(no)?,
                            size: (w as usize, h as usize),
                            last: vec![],
                        })
                    }
                }

                fn grab(&mut self) -> windows::core::Result<Vec<u8>> {
                    let no = || windows::core::Error::from(windows::Win32::Foundation::E_FAIL);
                    unsafe {
                        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
                        let mut r = None;
                        let wait = if self.last.is_empty() { 250 } else { 0 };
                        match self.copy.AcquireNextFrame(wait, &mut info, &mut r) {
                            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT && !self.last.is_empty() => {
                                return Ok(self.last.clone())
                            }
                            Err(e) => return Err(e),
                            Ok(()) => {}
                        }
                        // Only the pointer moved.
                        if info.LastPresentTime == 0 && !self.last.is_empty() {
                            self.copy.ReleaseFrame()?;
                            return Ok(self.last.clone());
                        }
                        let taken: windows::core::Result<()> = (|| {
                            let t: ID3D11Texture2D = r.ok_or_else(no)?.cast()?;
                            self.context.CopyResource(&self.stage, &t);
                            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
                            self.context.Map(&self.stage, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
                            let (w, h) = self.size;
                            self.last.resize(w * h * 4, 0);
                            for (y, row) in self.last.chunks_exact_mut(w * 4).enumerate() {
                                let from = (m.pData as *const u8).add(y * m.RowPitch as usize) as *const u32;
                                for (d, p) in row.chunks_exact_mut(4).zip(std::slice::from_raw_parts(from, w)) {
                                    let q = 0xff00_0000 | (p & 0xff00) | (p & 0xff) << 16 | (p >> 16 & 0xff);
                                    d.copy_from_slice(&q.to_le_bytes());
                                }
                            }
                            self.context.Unmap(&self.stage, 0);
                            Ok(())
                        })();
                        self.copy.ReleaseFrame()?;
                        taken?;
                        // An all black first picture is one that is not ready yet.
                        if self.last.chunks_exact(4).step_by(97).all(|p| p[..3] == [0, 0, 0]) {
                            self.last.clear();
                            return Err(no());
                        }
                        Ok(self.last.clone())
                    }
                }
            }

            impl Drop for Quick {
                fn drop(&mut self) {
                    self.free();
                }
            }
        }

        impl Backend {
            #[cfg(target_os = "windows")]
            const NAME: &'static str = "windows";
            #[cfg(target_os = "macos")]
            const NAME: &'static str = "macos";
            pub fn name(&self) -> &'static str {
                Self::NAME
            }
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
                Ok(Self {
                    monitors,
                    #[cfg(target_os = "windows")]
                    quick: Default::default(),
                })
            }
            pub fn grab(&mut self) -> Result<Capture> {
                if self.monitors.len() == 1 {
                    let m = &self.monitors[0];
                    #[cfg(target_os = "windows")]
                    if let Some(c) = m
                        .x()
                        .ok()
                        .zip(m.y().ok())
                        .zip(m.width().ok().zip(m.height().ok()))
                        .and_then(|((x, y), (w, h))| self.quick.grab(x, y, w as i32, h as i32))
                    {
                        return Ok(c);
                    }
                    let img = m.capture_image().map_err(|e| anyhow!("capture: {e}"))?;
                    return Ok(Capture { img, origin: crate::desk::pixels((m.x().unwrap_or(0), m.y().unwrap_or(0))) });
                }
                // Several monitors: place each picture where it sits on the desktop.
                let mut shots = Vec::with_capacity(self.monitors.len());
                for m in &self.monitors {
                    let img = m.capture_image().map_err(|e| anyhow!("capture: {e}"))?;
                    let (x, y) = crate::desk::pixels((m.x().unwrap_or(0), m.y().unwrap_or(0)));
                    shots.push((x, y, img));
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

            /// Program name of the focused window, e.g. `chrome.exe`.
            #[cfg(target_os = "windows")]
            pub fn active_app(&self) -> Option<String> {
                use windows_sys::Win32::Foundation::CloseHandle;
                use windows_sys::Win32::System::Threading::{
                    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
                };
                use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
                let mut buf = [0u16; 1024];
                let mut len = buf.len() as u32;
                unsafe {
                    let hwnd = GetForegroundWindow();
                    if hwnd.is_null() {
                        return None;
                    }
                    let mut pid = 0;
                    GetWindowThreadProcessId(hwnd, &mut pid);
                    let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                    if p.is_null() {
                        return None;
                    }
                    let ok = QueryFullProcessImageNameW(p, 0, buf.as_mut_ptr(), &mut len);
                    CloseHandle(p);
                    if ok == 0 {
                        return None;
                    }
                }
                String::from_utf16_lossy(&buf[..len as usize]).rsplit('\\').next().map(String::from)
            }

            #[cfg(target_os = "windows")]
            fn list() -> Vec<(isize, String)> {
                use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
                use windows_sys::Win32::UI::WindowsAndMessaging::{
                    EnumWindows, GetWindowLongW, GetWindowTextW, IsWindowVisible, GWL_EXSTYLE, WS_EX_TOOLWINDOW,
                };
                unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
                    let out = &mut *(l as *mut Vec<(isize, String)>);
                    if IsWindowVisible(h) != 0 && GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW == 0 {
                        let mut buf = [0u16; 512];
                        let n = GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32);
                        if n > 0 {
                            out.push((h as isize, String::from_utf16_lossy(&buf[..n as usize])));
                        }
                    }
                    1
                }
                let mut v: Vec<(isize, String)> = Vec::new();
                unsafe { EnumWindows(Some(each), &mut v as *mut _ as LPARAM) };
                v.retain(|(_, t)| t != "Program Manager");
                v
            }

            #[cfg(target_os = "windows")]
            pub fn windows(&self) -> Result<Vec<String>> {
                Ok(Self::list().into_iter().map(|(_, t)| t).collect())
            }

            #[cfg(target_os = "windows")]
            pub fn window(&self, action: WinAction, title: &str) -> Result<String> {
                use windows_sys::Win32::Foundation::HWND;
                use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
                use windows_sys::Win32::UI::WindowsAndMessaging::{
                    BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, IsIconic, PostMessageW,
                    SetForegroundWindow, ShowWindow, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, WM_CLOSE,
                };
                let want = title.to_lowercase();
                let (h, full) = Self::list()
                    .into_iter()
                    .find(|(_, t)| t.to_lowercase().contains(&want))
                    .ok_or_else(|| anyhow!("no open window has {title:?} in its title; use windows for the list"))?;
                let h = h as HWND;
                unsafe {
                    let front = || {
                        // Windows only lets the foreground thread hand the focus on.
                        let fg = GetWindowThreadProcessId(GetForegroundWindow(), std::ptr::null_mut());
                        let me = GetCurrentThreadId();
                        let joined = fg != 0 && fg != me && AttachThreadInput(me, fg, 1) != 0;
                        BringWindowToTop(h);
                        SetForegroundWindow(h);
                        if joined {
                            AttachThreadInput(me, fg, 0);
                        }
                    };
                    match action {
                        WinAction::Focus => {
                            if IsIconic(h) != 0 {
                                ShowWindow(h, SW_RESTORE);
                            }
                            front();
                        }
                        WinAction::Maximize => {
                            ShowWindow(h, SW_MAXIMIZE);
                            front();
                        }
                        WinAction::Restore => {
                            ShowWindow(h, SW_RESTORE);
                            front();
                        }
                        WinAction::Minimize => {
                            ShowWindow(h, SW_MINIMIZE);
                        }
                        WinAction::Close => {
                            PostMessageW(h, WM_CLOSE, 0, 0);
                        }
                    }
                }
                Ok(full)
            }

            #[cfg(target_os = "macos")]
            pub fn active_title(&self) -> Option<String> {
                let out = std::process::Command::new("osascript")
                    .args(["-e", "tell application \"System Events\" to get name of first application process whose frontmost is true"])
                    .output()
                    .ok()?;
                out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
            }

            /// On macOS the title already is the program's name.
            #[cfg(target_os = "macos")]
            pub fn active_app(&self) -> Option<String> {
                self.active_title()
            }

            #[cfg(target_os = "macos")]
            pub fn windows(&self) -> Result<Vec<String>> {
                let out = std::process::Command::new("osascript")
                    .args(["-e", "tell application \"System Events\" to get name of every application process whose visible is true"])
                    .output()?;
                Ok(String::from_utf8_lossy(&out.stdout).trim().split(", ").map(String::from).collect())
            }

            #[cfg(target_os = "macos")]
            pub fn window(&self, action: WinAction, title: &str) -> Result<String> {
                let want = title.to_lowercase();
                let app = self
                    .windows()?
                    .into_iter()
                    .find(|t| t.to_lowercase().contains(&want))
                    .ok_or_else(|| anyhow!("no open app matches {title:?}; use windows for the list"))?;
                let verb = match action {
                    WinAction::Focus | WinAction::Restore => "tell application (system attribute \"SEADIVE_APP\") to activate",
                    WinAction::Minimize => "tell application \"System Events\" to set visible of process (system attribute \"SEADIVE_APP\") to false",
                    WinAction::Close => "tell application (system attribute \"SEADIVE_APP\") to quit",
                    WinAction::Maximize => "tell application \"System Events\" to tell process (system attribute \"SEADIVE_APP\") to set value of attribute \"AXFullScreen\" of window 1 to true",
                };
                let st =
                    std::process::Command::new("osascript").args(["-e", verb]).env("SEADIVE_APP", &app).status()?;
                if !st.success() {
                    return Err(anyhow!("macOS refused to {} {app}", action.name()));
                }
                Ok(app)
            }
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    pub mod capture {
        use super::super::Capture;
        use anyhow::{bail, Result};
        pub struct Backend;
        impl Backend {
            pub fn name(&self) -> &'static str {
                "unsupported"
            }
            pub fn new() -> Result<Self> {
                bail!("screen capture is not supported on this OS")
            }
            pub fn grab(&mut self) -> Result<Capture> {
                bail!("screen capture is not supported on this OS")
            }
            pub fn active_title(&self) -> Option<String> {
                None
            }
            pub fn active_app(&self) -> Option<String> {
                None
            }
            pub fn windows(&self) -> Result<Vec<String>> {
                bail!("not supported on this OS")
            }
            pub fn window(&self, _: super::super::WinAction, _: &str) -> Result<String> {
                bail!("not supported on this OS")
            }
        }
    }

    // ----------------------------------------------------------- Wayland ---

    /// Wayland on wlroots compositors (Sway, Hyprland, river...): pictures come
    /// from `grim`, input goes through the virtual pointer and keyboard
    /// protocols, and Sway also tells about its windows. GNOME and KDE do not
    /// offer these protocols; there an X11 session is needed.
    #[cfg(target_os = "linux")]
    pub mod wayland {
        use super::super::{Capture, WinAction};
        use anyhow::{anyhow, bail, Context, Result};
        use serde_json::Value;
        use std::process::Command;

        pub fn is_session() -> bool {
            let set = |k: &str| std::env::var_os(k).is_some_and(|v| !v.is_empty());
            let forced = std::env::var("SEADIVE_BACKEND").unwrap_or_default();
            forced == "wayland" || (forced != "x11" && set("WAYLAND_DISPLAY"))
        }

        pub struct Wayland {
            sway: bool,
        }

        #[derive(Debug, Clone)]
        pub struct Win {
            pub id: i64,
            pub title: String,
            pub app: String,
            pub x: i32,
            pub y: i32,
            pub focused: bool,
            pub xwayland: bool,
        }

        fn collect(n: &Value, out: &mut Vec<Win>) {
            if n["pid"].is_i64() && n["name"].is_string() && n["type"] != "output" {
                let (r, w) = (&n["rect"], &n["window_rect"]);
                let g = |v: &Value, k: &str| v[k].as_i64().unwrap_or(0) as i32;
                let xwayland = n["shell"] == "xwayland";
                let app = n["app_id"].as_str().or(n["window_properties"]["class"].as_str()).unwrap_or("").to_string();
                out.push(Win {
                    id: n["id"].as_i64().unwrap_or(0),
                    title: n["name"].as_str().unwrap_or("").to_string(),
                    app,
                    x: g(r, "x") + g(w, "x"),
                    y: g(r, "y") + g(w, "y"),
                    focused: n["focused"] == true,
                    xwayland,
                });
            }
            for k in ["nodes", "floating_nodes"] {
                for c in n[k].as_array().into_iter().flatten() {
                    collect(c, out);
                }
            }
        }

        impl Wayland {
            pub fn new() -> Result<Self> {
                let mut me = Self { sway: std::env::var_os("SWAYSOCK").is_some() };
                me.grab().context(
                    "Wayland capture needs `grim` and a wlroots compositor such as Sway or Hyprland; on GNOME or KDE choose an X11 session",
                )?;
                Ok(me)
            }

            pub fn grab(&mut self) -> Result<Capture> {
                let out = Command::new("grim").args(["-t", "ppm", "-"]).output().context("starting grim")?;
                if !out.status.success() {
                    bail!("grim: {}", String::from_utf8_lossy(&out.stderr).trim());
                }
                Ok(Capture { img: ppm(&out.stdout)?, origin: (0, 0) })
            }

            fn list(&self) -> Result<Vec<Win>> {
                if !self.sway {
                    bail!("window control on Wayland works on Sway only");
                }
                let out =
                    Command::new("swaymsg").args(["-r", "-t", "get_tree"]).output().context("starting swaymsg")?;
                let mut v = vec![];
                collect(&serde_json::from_slice(&out.stdout).context("swaymsg get_tree")?, &mut v);
                v.sort_by_key(|w| !w.focused);
                Ok(v)
            }

            pub fn active(&self) -> Option<Win> {
                self.list().ok()?.into_iter().find(|w| w.focused)
            }

            pub fn windows(&self) -> Result<Vec<String>> {
                Ok(self.list()?.into_iter().map(|w| w.title).collect())
            }

            pub fn window(&self, action: WinAction, title: &str) -> Result<String> {
                let want = title.to_lowercase();
                let w = self
                    .list()?
                    .into_iter()
                    .find(|w| w.title.to_lowercase().contains(&want) || w.app.to_lowercase().contains(&want))
                    .ok_or_else(|| anyhow!("no open window has {title:?} in its title; use windows for the list"))?;
                let what = match action {
                    WinAction::Focus => "focus",
                    WinAction::Maximize => "focus, fullscreen enable",
                    WinAction::Restore => "fullscreen disable, scratchpad show",
                    WinAction::Minimize => "move scratchpad",
                    WinAction::Close => "kill",
                };
                let out = Command::new("swaymsg").arg(format!("[con_id={}] {what}", w.id)).output()?;
                if !out.status.success() && action != WinAction::Restore {
                    bail!("sway: {}", String::from_utf8_lossy(&out.stdout).trim());
                }
                Ok(w.title)
            }
        }

        /// A binary PPM (P6, 8 bit) picture.
        pub fn ppm(b: &[u8]) -> Result<image::RgbaImage> {
            let mut nums = [0usize; 3];
            let mut i = 2;
            if b.get(..2) != Some(b"P6".as_slice()) {
                bail!("not a PPM picture");
            }
            for n in nums.iter_mut() {
                while b.get(i).is_some_and(|c| c.is_ascii_whitespace()) {
                    i += 1;
                }
                while let Some(d) = b.get(i).filter(|c| c.is_ascii_digit()) {
                    *n = *n * 10 + (d - b'0') as usize;
                    i += 1;
                }
            }
            let (w, h) = (nums[0], nums[1]);
            let px = b.get(i + 1..i + 1 + w * h * 3).ok_or_else(|| anyhow!("the picture is cut off"))?;
            let mut rgba = Vec::with_capacity(w * h * 4);
            for p in px.chunks_exact(3) {
                rgba.extend_from_slice(&[p[0], p[1], p[2], 255]);
            }
            image::RgbaImage::from_raw(w as u32, h as u32, rgba).ok_or_else(|| anyhow!("bad picture size"))
        }

        #[cfg(test)]
        mod tests {
            #[test]
            fn reads_ppm() {
                let i = super::ppm(b"P6\n2 1\n255\n\x01\x02\x03\x0a\x0b\x0c").unwrap();
                assert_eq!((i.width(), i.height(), i.get_pixel(1, 0).0), (2, 1, [10, 11, 12, 255]));
                assert!(super::ppm(b"P6 9 9 255 xx").is_err());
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
                Role::PasswordText => "password",
                Role::Entry | Role::Text | Role::Terminal | Role::Autocomplete => "edit",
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
            /// `origin` is where that window starts on the screen: Wayland apps and GTK 4
            /// only know positions inside their own window.
            pub fn foreground(
                &self,
                limit: usize,
                title: Option<&str>,
                origin: (i32, i32),
                wayland: bool,
            ) -> Result<Vec<Element>> {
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
                    // The focused window by title, else the active one. The newest is a guess
                    // for when the desktop does not say; with a title that matches nothing
                    // the focused app just has no controls to offer.
                    let pick = frames
                        .iter()
                        .position(|f| f.1 && f.2)
                        .or_else(|| frames.iter().position(|f| f.2))
                        .or_else(|| frames.iter().position(|f| f.1))
                        .or_else(|| if title.is_none() { frames.len().checked_sub(1) } else { None });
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
                                    let screen = match wayland {
                                        false => comp.get_extents(CoordType::Screen).await.ok(),
                                        true => None,
                                    };
                                    let place = match screen {
                                        Some(p) if (p.0, p.1) != (0, 0) => Some(p),
                                        _ => comp
                                            .get_extents(CoordType::Window)
                                            .await
                                            .ok()
                                            .map(|(x, y, w, h)| (x + origin.0, y + origin.1, w, h)),
                                    };
                                    if let Some((x, y, w, h)) = place {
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

    // ------------------------------------------------------- macOS accessibility ---

    /// The controls of the front window through Apple's Accessibility API. Needs the
    /// same "Accessibility" permission that clicking needs.
    #[cfg(target_os = "macos")]
    pub mod ax {
        use super::super::Element;
        use anyhow::{bail, Result};
        use std::ffi::{c_char, c_void, CString};

        type Ref = *const c_void;
        type Index = isize;

        #[link(name = "ApplicationServices", kind = "framework")]
        extern "C" {
            fn AXIsProcessTrusted() -> u8;
            fn AXUIElementCreateSystemWide() -> Ref;
            fn AXUIElementCopyAttributeValue(el: Ref, name: Ref, out: *mut Ref) -> i32;
            fn AXUIElementSetMessagingTimeout(el: Ref, seconds: f32) -> i32;
            fn AXValueGetValue(v: Ref, kind: u32, out: *mut c_void) -> u8;
        }
        #[link(name = "CoreFoundation", kind = "framework")]
        extern "C" {
            fn CFRelease(r: Ref);
            fn CFRetain(r: Ref) -> Ref;
            fn CFGetTypeID(r: Ref) -> usize;
            fn CFStringGetTypeID() -> usize;
            fn CFArrayGetTypeID() -> usize;
            fn CFBooleanGetTypeID() -> usize;
            fn CFBooleanGetValue(r: Ref) -> u8;
            fn CFArrayGetCount(a: Ref) -> Index;
            fn CFArrayGetValueAtIndex(a: Ref, i: Index) -> Ref;
            fn CFStringCreateWithCString(alloc: Ref, s: *const c_char, enc: u32) -> Ref;
            fn CFStringGetLength(s: Ref) -> Index;
            fn CFStringGetCString(s: Ref, buf: *mut c_char, size: Index, enc: u32) -> u8;
        }
        const UTF8: u32 = 0x0800_0100;
        const POINT: u32 = 1;
        const SIZE: u32 = 2;

        /// An object that is released when it goes out of use.
        struct Own(Ref);
        impl Drop for Own {
            fn drop(&mut self) {
                if !self.0.is_null() {
                    unsafe { CFRelease(self.0) }
                }
            }
        }

        fn attr(el: &Own, name: &str) -> Option<Own> {
            let c = CString::new(name).ok()?;
            let key = Own(unsafe { CFStringCreateWithCString(std::ptr::null(), c.as_ptr(), UTF8) });
            let mut out: Ref = std::ptr::null();
            let e = unsafe { AXUIElementCopyAttributeValue(el.0, key.0, &mut out) };
            (e == 0 && !out.is_null()).then_some(Own(out))
        }

        fn text(v: &Own) -> Option<String> {
            unsafe {
                if CFGetTypeID(v.0) != CFStringGetTypeID() {
                    return None;
                }
                let mut buf = vec![0u8; (CFStringGetLength(v.0) as usize).min(4000) * 4 + 1];
                if CFStringGetCString(v.0, buf.as_mut_ptr() as *mut c_char, buf.len() as Index, UTF8) == 0 {
                    return None;
                }
                let n = buf.iter().position(|b| *b == 0).unwrap_or(0);
                Some(String::from_utf8_lossy(&buf[..n]).split_whitespace().collect::<Vec<_>>().join(" "))
            }
        }

        fn string(el: &Own, name: &str) -> Option<String> {
            attr(el, name).and_then(|v| text(&v)).filter(|s| !s.is_empty())
        }

        /// A point or a size: two numbers.
        fn pair(el: &Own, name: &str, kind: u32) -> Option<(f64, f64)> {
            let v = attr(el, name)?;
            let mut p = [0f64; 2];
            (unsafe { AXValueGetValue(v.0, kind, p.as_mut_ptr() as *mut c_void) } != 0).then_some((p[0], p[1]))
        }

        fn children(el: &Own) -> Vec<Own> {
            let Some(a) = attr(el, "AXVisibleChildren").or_else(|| attr(el, "AXChildren")) else { return Vec::new() };
            unsafe {
                if CFGetTypeID(a.0) != CFArrayGetTypeID() {
                    return Vec::new();
                }
                (0..CFArrayGetCount(a.0).min(400)).map(|i| Own(CFRetain(CFArrayGetValueAtIndex(a.0, i)))).collect()
            }
        }

        fn front() -> Option<Own> {
            let all = Own(unsafe { AXUIElementCreateSystemWide() });
            unsafe { AXUIElementSetMessagingTimeout(all.0, 1.0) };
            attr(&all, "AXFocusedApplication")
        }

        pub fn focus_is_password() -> Option<bool> {
            let e = attr(&front()?, "AXFocusedUIElement")?;
            Some(string(&e, "AXSubrole").as_deref() == Some("AXSecureTextField"))
        }

        fn role_of(role: &str, sub: &str) -> Option<&'static str> {
            Some(match (role, sub) {
                (_, "AXSecureTextField") => "password",
                ("AXButton" | "AXMenuButton" | "AXToolbarButton", _) => "button",
                ("AXPopUpButton" | "AXComboBox", _) => "combobox",
                ("AXCheckBox", _) => "checkbox",
                ("AXRadioButton", _) => "radio",
                ("AXTextField" | "AXTextArea" | "AXSearchField", _) => "edit",
                ("AXLink", _) => "link",
                ("AXMenuItem" | "AXMenuBarItem", _) => "menuitem",
                ("AXTab" | "AXTabButton", _) => "tab",
                ("AXSlider" | "AXIncrementor", _) => "slider",
                ("AXRow" | "AXCell", _) => "item",
                ("AXStaticText", _) => "text",
                _ => return None,
            })
        }

        pub fn foreground(limit: usize) -> Result<Vec<Element>> {
            if unsafe { AXIsProcessTrusted() } == 0 {
                bail!("allow Accessibility for this program in System Settings > Privacy & Security");
            }
            let Some(app) = front() else { return Ok(Vec::new()) };
            let Some(win) = attr(&app, "AXFocusedWindow").or_else(|| attr(&app, "AXMainWindow")) else {
                return Ok(Vec::new());
            };
            // Points to pixels: everything outside this function uses the picture's pixels.
            let k = super::super::scale();
            let start = std::time::Instant::now();
            let mut queue = std::collections::VecDeque::from([(win, 0)]);
            let mut out: Vec<Element> = Vec::new();
            let mut seen = 0;
            while let Some((el, depth)) = queue.pop_front() {
                seen += 1;
                if out.len() >= limit || seen > limit * 12 || start.elapsed().as_millis() > 900 {
                    break;
                }
                let (role, sub) =
                    (string(&el, "AXRole").unwrap_or_default(), string(&el, "AXSubrole").unwrap_or_default());
                if let Some(kind) = role_of(&role, &sub) {
                    let name = string(&el, "AXTitle")
                        .or_else(|| string(&el, "AXDescription"))
                        .or_else(|| string(&el, "AXPlaceholderValue"))
                        .or_else(|| (kind == "text").then(|| string(&el, "AXValue")).flatten())
                        .unwrap_or_default();
                    let on = attr(&el, "AXEnabled").is_none_or(|v| unsafe {
                        CFGetTypeID(v.0) != CFBooleanGetTypeID() || CFBooleanGetValue(v.0) != 0
                    });
                    let name: String = name.chars().take(60).collect();
                    let empty = name.is_empty() && matches!(kind, "text" | "item");
                    if let (Some(p), Some(s), false) =
                        (pair(&el, "AXPosition", POINT), pair(&el, "AXSize", SIZE), empty)
                    {
                        if s.0 >= 3.0 && s.1 >= 3.0 {
                            let n = |v: f64| (v * k).round() as i32;
                            let (x, y, w, h) = (n(p.0), n(p.1), n(s.0), n(s.1));
                            out.push(Element { id: out.len() + 1, role: kind.into(), name, x, y, w, h, enabled: on });
                        }
                    }
                }
                if depth < 24 {
                    queue.extend(children(&el).into_iter().map(|c| (c, depth + 1)));
                }
            }
            Ok(out)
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

            pub fn focus_is_password(&self) -> Option<bool> {
                self.auto.get_focused_element().ok()?.is_password().ok()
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
                let role = match ct {
                    ControlType::Edit if el.is_password().unwrap_or(false) => "password".to_string(),
                    _ => format!("{ct:?}").to_lowercase(),
                };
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
