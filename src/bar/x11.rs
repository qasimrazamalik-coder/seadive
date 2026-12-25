//! The bar's window on Linux with X11.

use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use tiny_skia::Pixmap;
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::shape::{ConnectionExt as _, SK, SO};
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::CURRENT_TIME;

use super::{Bar, Ev, TOP};

pub struct Window {
    c: RustConnection,
    root: Xid,
    id: Xid,
    gc: Xid,
    screen: (f32, f32),
    size: (f32, f32),
    /// The middle of the top of the pill, in pixels.
    at: (f32, f32),
    k: f32,
    glass: bool,
    up: bool,
    drag: Option<(i32, i32, (f32, f32), bool)>,
    keys: GetKeyboardMappingReply,
    first_key: u8,
    shortcut: Option<(u16, u8)>,
    before: Xid,
}

type Xid = u32;

/// "Ctrl+Alt+Space" as the parts and the key.
fn chord(s: &str) -> Option<(u16, u32)> {
    let mut m = 0u16;
    let mut key = None;
    for p in s.split('+').map(|p| p.trim().to_lowercase()) {
        match p.as_str() {
            "ctrl" | "control" => m |= 4,
            "alt" => m |= 8,
            "shift" => m |= 1,
            "win" | "super" | "meta" => m |= 64,
            "space" => key = Some(0x20),
            k if k.len() == 1 => key = Some(k.as_bytes()[0] as u32),
            k => key = k.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()).map(|n| 0xffbd + n),
        }
    }
    key.filter(|_| m != 0).map(|k| (m, k))
}

fn letter(sym: u32) -> Option<char> {
    match sym {
        0x20..=0x7e | 0xa0..=0xff => char::from_u32(sym),
        0x5ac..=0x5f2 => char::from_u32(sym + 0x60),
        0xffaa..=0xffb9 => char::from_u32(sym - 0xff80),
        s if s & 0xff00_0000 == 0x0100_0000 => char::from_u32(s & 0xff_ffff),
        _ => None,
    }
}

impl Window {
    pub fn open(size: (u32, u32), at: Option<[f32; 2]>, keys: &str, _seen: bool) -> Result<Self> {
        let (c, n) = x11rb::connect(None)?;
        let s = c.setup().roots[n].clone();
        let root = s.root;
        let depth = s.allowed_depths.iter().find(|d| d.depth == 32).context("no see-through windows here")?;
        let visual = depth.visuals.iter().find(|v| v.class == VisualClass::TRUE_COLOR).context("no colours")?.visual_id;
        let map = c.generate_id()?;
        c.create_colormap(ColormapAlloc::NONE, map, root, visual)?;
        let owner = c.intern_atom(false, format!("_NET_WM_CM_S{n}").as_bytes())?.reply()?.atom;
        let glass = c.get_selection_owner(owner)?.reply()?.owner != 0;
        let dpi = std::env::var("GDK_SCALE").ok().and_then(|v| v.parse::<f32>().ok());
        let k = dpi.unwrap_or(1.0).clamp(1.0, 3.0);
        let id = c.generate_id()?;
        let mask = EventMask::BUTTON_PRESS
            | EventMask::BUTTON_RELEASE
            | EventMask::KEY_PRESS
            | EventMask::FOCUS_CHANGE
            | EventMask::BUTTON_MOTION
            | EventMask::EXPOSURE;
        let (w, h) = (size.0 as f32 * k, size.1 as f32 * k);
        c.create_window(
            32,
            id,
            root,
            0,
            0,
            w as u16,
            h as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            visual,
            &CreateWindowAux::new()
                .override_redirect(1)
                .background_pixel(0)
                .border_pixel(0)
                .colormap(map)
                .event_mask(mask),
        )?;
        c.change_property(PropMode::REPLACE, id, AtomEnum::WM_NAME, AtomEnum::STRING, 8, 11, b"SeaDive bar")?;
        let gc = c.generate_id()?;
        c.create_gc(gc, id, &CreateGCAux::new())?;
        let first_key = c.setup().min_keycode;
        let map = c.get_keyboard_mapping(first_key, c.setup().max_keycode - first_key + 1)?.reply()?;
        let (sw, sh) = (s.width_in_pixels as f32, s.height_in_pixels as f32);
        let at = at.unwrap_or([0.5, 0.0]);
        let mut me = Window {
            c,
            root,
            id,
            gc,
            screen: (sw, sh),
            size: (w, h),
            at: (at[0].clamp(0.05, 0.95) * sw, at[1].clamp(0.0, 0.9) * sh),
            k,
            glass,
            up: false,
            drag: None,
            keys: map,
            first_key,
            shortcut: None,
            before: 0,
        };
        // Another program may have taken the keys already.
        let more = ["Ctrl+Shift+Space", "Ctrl+Alt+D", "Ctrl+Alt+F9"];
        for keys in std::iter::once(keys).chain(more).filter(|_| !keys.is_empty()) {
            let Some((m, sym)) = chord(keys) else { continue };
            let per = me.keys.keysyms_per_keycode as usize;
            if let Some(i) = me.keys.keysyms.chunks(per).position(|k| k.contains(&sym)) {
                let code = me.first_key + i as u8;
                // Also with Num Lock and Caps Lock on.
                let mut mine = true;
                for extra in [0u16, 2, 16, 18] {
                    let g = me.c.grab_key(true, root, (m | extra).into(), code, GrabMode::ASYNC, GrabMode::ASYNC)?;
                    mine &= g.check().is_ok() || extra != 0;
                }
                if mine {
                    me.shortcut = Some((m, code));
                    super::keys_are(Some(keys));
                    break;
                }
            }
        }
        me.c.flush()?;
        Ok(me)
    }

    fn corner(&self) -> (i32, i32) {
        let x = (self.at.0 - self.size.0 / 2.0).round() as i32;
        (x, self.at.1.round() as i32)
    }

    fn ev(&mut self, e: Event, out: &mut Vec<Ev>) -> Result<()> {
        let k = self.k;
        match e {
            Event::ButtonPress(b) if b.detail == 1 => {
                self.drag = Some((b.root_x as i32, b.root_y as i32, self.at, false));
                out.push(Ev::Down { x: b.event_x as f32 / k, y: b.event_y as f32 / k, real: true });
            }
            Event::MotionNotify(m) => {
                if let Some((x, y, from, moved)) = &mut self.drag {
                    let (dx, dy) = (m.root_x as i32 - *x, m.root_y as i32 - *y);
                    if *moved || dx.abs() + dy.abs() > 8 {
                        *moved = true;
                        let half = 80.0 * k;
                        self.at = (
                            (from.0 + dx as f32).clamp(half, self.screen.0 - half),
                            (from.1 + dy as f32).clamp(0.0, self.screen.1 - 60.0 * k),
                        );
                        let (x, y) = self.corner();
                        self.c.configure_window(self.id, &ConfigureWindowAux::new().x(x).y(y))?;
                    }
                }
            }
            Event::ButtonRelease(b) if b.detail == 1 => match self.drag.take() {
                Some((.., true)) => out.push(Ev::Moved([self.at.0 / self.screen.0, self.at.1 / self.screen.1])),
                _ => out.push(Ev::Up { x: b.event_x as f32 / k, y: b.event_y as f32 / k, real: true }),
            },
            Event::KeyPress(p) => {
                let s = u16::from(p.state);
                if self.shortcut.is_some_and(|(m, c)| c == p.detail && s & 0x4d == m) {
                    out.push(Ev::Shortcut);
                    return Ok(());
                }
                let per = self.keys.keysyms_per_keycode as usize;
                let row = (p.detail - self.first_key) as usize * per;
                let group = (s >> 13 & 1) as usize * 2;
                let get = |i: usize| self.keys.keysyms.get(row + i).copied().unwrap_or(0);
                let (low, high) = (get(group), get(group + 1));
                let upper = s & 1 != 0;
                let letter_key = letter(low).is_some_and(|c| c.is_alphabetic());
                let upper = if letter_key && s & 2 != 0 { !upper } else { upper };
                let sym = if upper && high != 0 { high } else { low };
                match sym {
                    0xff08 => out.push(Ev::Back),
                    0xff0d | 0xff8d => out.push(Ev::Enter),
                    0xff1b => out.push(Ev::Esc),
                    _ if s & 4 != 0 => {
                        if low == 'v' as u32 {
                            if let Ok(t) = arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
                                out.push(Ev::Text(t));
                            }
                        }
                    }
                    s => out.extend(letter(s).map(|c| Ev::Text(c.to_string()))),
                }
            }
            Event::FocusOut(f) if f.mode == NotifyMode::NORMAL => out.push(Ev::Unfocused),
            _ => {}
        }
        Ok(())
    }

    pub fn poll(&mut self, wait: Duration) -> Result<Vec<Ev>> {
        let end = Instant::now() + wait;
        let mut out = vec![];
        loop {
            while let Some(e) = self.c.poll_for_event()? {
                self.ev(e, &mut out)?;
            }
            let left = end.saturating_duration_since(Instant::now());
            if !out.is_empty() || left.is_zero() {
                return Ok(out);
            }
            use std::os::fd::AsRawFd;
            let mut fd = libc::pollfd { fd: self.c.stream().as_raw_fd(), events: libc::POLLIN, revents: 0 };
            if unsafe { libc::poll(&mut fd, 1, left.as_millis().max(1) as i32) } > 0 && fd.revents & libc::POLLHUP != 0
            {
                bail!("the screen is gone");
            }
        }
    }

    /// Where the pointer is, in points of the window.
    pub fn mouse(&self) -> (f32, f32) {
        let p = self.c.query_pointer(self.root).ok().and_then(|c| c.reply().ok());
        let (cx, cy) = self.corner();
        p.map_or((9e3, 9e3), |p| ((p.root_x as i32 - cx) as f32 / self.k, (p.root_y as i32 - cy) as f32 / self.k))
    }

    pub fn drop(&self) -> f32 {
        self.at.1 / self.k
    }

    pub fn scale(&self) -> f32 {
        self.k
    }

    /// Whether SeaDive's own pictures leave the bar out. X11 has no way to do that.
    pub fn unseen(&self) -> bool {
        false
    }

    /// Whether another window fills the screen.
    pub fn filled(&self) -> bool {
        let get = || -> Result<bool> {
            let atom = |n: &str| -> Result<u32> { Ok(self.c.intern_atom(false, n.as_bytes())?.reply()?.atom) };
            let (active, state, full) =
                (atom("_NET_ACTIVE_WINDOW")?, atom("_NET_WM_STATE")?, atom("_NET_WM_STATE_FULLSCREEN")?);
            let w = self.c.get_property(false, self.root, active, AtomEnum::WINDOW, 0, 1)?.reply()?;
            let Some(w) = w.value32().and_then(|mut v| v.next()).filter(|w| *w != 0) else { return Ok(false) };
            let s = self.c.get_property(false, w, state, AtomEnum::ATOM, 0, 32)?.reply()?;
            let r = s.value32().is_some_and(|mut v| v.any(|a| a == full));
            Ok(r)
        };
        get().unwrap_or(false)
    }

    pub fn keyboard(&mut self, on: bool) {
        let now = self.c.get_input_focus().ok().and_then(|c| c.reply().ok()).map_or(0, |r| r.focus);
        if on {
            self.before = now;
        } else if now != self.id {
            // You went to another window yourself.
            return;
        }
        let to = if on { self.id } else { self.before.max(1) };
        let _ = self.c.set_input_focus(InputFocus::PARENT, to, CURRENT_TIME);
        let _ = self.c.flush();
    }

    pub fn hide(&mut self) {
        if self.up {
            let _ = self.c.unmap_window(self.id);
            let _ = self.c.flush();
            self.up = false;
        }
    }

    pub fn show(&mut self, p: &Pixmap, bar: &Bar) -> Result<()> {
        let k = self.k;
        let (x, y, w, h) = bar.pill();
        // Clicks beside the pill go to what is under it. Without a compositor the
        // window itself is cut to that shape.
        let cut = |o: f32| {
            let r = 19.0f32.min(h / 2.0);
            (0..(h * k + 2.0 * o) as i32)
                .step_by(1)
                .map(|i| {
                    let v = i as f32 / k - o / k;
                    let d = if v < r {
                        r - v
                    } else if v > h - r {
                        v - (h - r)
                    } else {
                        0.0
                    };
                    let inset = r - (r * r - d * d).max(0.0).sqrt();
                    Rectangle {
                        x: ((x + inset) * k - o) as i16,
                        y: ((y * k) - o) as i16 + i as i16,
                        width: ((w - inset * 2.0) * k + o * 2.0).max(1.0) as u16,
                        height: 1,
                    }
                })
                .collect::<Vec<_>>()
        };
        let area = cut(0.0);
        self.c.shape_rectangles(SO::SET, SK::INPUT, ClipOrdering::UNSORTED, self.id, 0, 0, &area)?;
        if !self.glass {
            self.c.shape_rectangles(SO::SET, SK::BOUNDING, ClipOrdering::UNSORTED, self.id, 0, 0, &area)?;
        }
        let (px, py) = self.corner();
        if !self.up {
            self.c.configure_window(self.id, &ConfigureWindowAux::new().x(px).y(py).stack_mode(StackMode::ABOVE))?;
            self.c.map_window(self.id)?;
            self.up = true;
        }
        let mut d = p.data().to_vec();
        for c in d.chunks_exact_mut(4) {
            c.swap(0, 2);
        }
        // In strips: one message to the screen has a largest size.
        let row = p.width() as usize * 4;
        let most = (self.c.maximum_request_bytes().min(200_000) - 64) / row;
        for (i, part) in d.chunks(row * most.max(1)).enumerate() {
            let rows = (part.len() / row) as u16;
            let at = (i * most.max(1)) as i16;
            self.c.put_image(ImageFormat::Z_PIXMAP, self.id, self.gc, p.width() as u16, rows, 0, at, 0, 32, part)?;
        }
        self.c.flush()?;
        let _ = TOP;
        Ok(())
    }
}

#[test]
fn chords() {
    assert_eq!(chord("Ctrl+Alt+Space"), Some((12, 0x20)));
    assert_eq!(chord("ctrl+shift+F9"), Some((5, 0xffc6)));
    assert_eq!((chord("Space"), chord("")), (None, None));
    assert_eq!((letter(0x61), letter(0x5c7), letter(0x1000679)), (Some('a'), Some('ا'), Some('ٹ')));
}
