//! Draws the bar: the glass, the drop with its eyes, words and buttons.

use anyhow::{Context, Result};
use cosmic_text::{Attrs, Buffer, Color as Ink, Family, FontSystem, Metrics, Shaping, SwashCache, Weight, Wrap};
use tiny_skia::*;

use super::{Bar, Btn, Mode};

const FOAM: (u8, u8, u8) = (232, 255, 251);
const SOFT: (u8, u8, u8) = (150, 196, 208);
const GLOW: (u8, u8, u8) = (95, 242, 223);
const RED: (u8, u8, u8) = (255, 107, 122);
const AMBER: (u8, u8, u8) = (255, 201, 107);

/// Whether the eyes are closing or opening right now.
pub fn blinks(t: f32) -> bool {
    t % 4.7 < 0.26
}

pub struct Brush {
    fonts: FontSystem,
    ink: SwashCache,
    canvas: Pixmap,
    family: String,
}

fn font_files() -> Vec<std::path::PathBuf> {
    #[cfg(windows)]
    {
        let dir =
            std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into())).join("Fonts");
        ["segoeui.ttf", "seguisb.ttf", "arial.ttf", "arialbd.ttf", "tahoma.ttf"].iter().map(|f| dir.join(f)).collect()
    }
    #[cfg(not(windows))]
    {
        // Only the ones that are used are read, so it stays small.
        let find = |what: &str| {
            let o = std::process::Command::new("fc-match").args(["-f", "%{file}", what]).output().ok()?;
            Some(std::path::PathBuf::from(String::from_utf8_lossy(&o.stdout).trim().to_string()))
        };
        ["Inter:regular", "Inter:semibold", "sans-serif:lang=ur"].iter().filter_map(|w| find(w)).collect()
    }
}

fn rgba(c: (u8, u8, u8), a: f32) -> Color {
    Color::from_rgba8(c.0, c.1, c.2, (a.clamp(0.0, 1.0) * 255.0) as u8)
}

fn paint(c: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(c);
    p.anti_alias = true;
    p
}

fn round(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.1);
    let k = r * 0.448;
    let mut p = PathBuilder::new();
    p.move_to(x + r, y);
    p.line_to(x + w - r, y);
    p.cubic_to(x + w - k, y, x + w, y + k, x + w, y + r);
    p.line_to(x + w, y + h - r);
    p.cubic_to(x + w, y + h - k, x + w - k, y + h, x + w - r, y + h);
    p.line_to(x + r, y + h);
    p.cubic_to(x + k, y + h, x, y + h - k, x, y + h - r);
    p.line_to(x, y + r);
    p.cubic_to(x, y + k, x + k, y, x + r, y);
    p.close();
    p.finish()
}

/// A drop that is never quite round.
fn blob(cx: f32, cy: f32, r: f32, wob: f32, t: f32) -> Option<Path> {
    const N: usize = 10;
    let at = |i: usize| {
        let a = i as f32 / N as f32 * std::f32::consts::TAU;
        let k = 1.0 + wob * ((a * 2.0 + t * 2.3).sin() * 0.6 + (a * 3.0 - t * 1.7).sin() * 0.4);
        (cx + a.cos() * r * k, cy + a.sin() * r * k)
    };
    let mid = |a: (f32, f32), b: (f32, f32)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    let mut p = PathBuilder::new();
    let s = mid(at(N - 1), at(0));
    p.move_to(s.0, s.1);
    for i in 0..N {
        let (c, e) = (at(i), mid(at(i), at((i + 1) % N)));
        p.quad_to(c.0, c.1, e.0, e.1);
    }
    p.close();
    p.finish()
}

impl Brush {
    pub fn new() -> Result<Self> {
        let mut db = cosmic_text::fontdb::Database::new();
        for f in font_files() {
            let _ = db.load_font_file(f);
        }
        if db.is_empty() {
            db.load_system_fonts();
        }
        let family =
            db.faces().next().and_then(|f| f.families.first()).map(|f| f.0.clone()).context("no fonts found")?;
        let fonts = FontSystem::new_with_locale_and_db("en-US".into(), db);
        Ok(Brush { fonts, ink: SwashCache::new(), canvas: Pixmap::new(1, 1).unwrap(), family })
    }

    fn text(&mut self, s: &str, size: f32, bold: bool, width: f32, lines: usize) -> (Buffer, f32, f32) {
        let mut b = Buffer::new(&mut self.fonts, Metrics::new(size, size * 1.42));
        b.set_wrap(&mut self.fonts, if lines > 1 { Wrap::WordOrGlyph } else { Wrap::None });
        b.set_size(&mut self.fonts, if lines > 1 { Some(width) } else { None }, None);
        let a = Attrs::new().family(Family::Name(&self.family)).weight(if bold {
            Weight::SEMIBOLD
        } else {
            Weight::NORMAL
        });
        b.set_text(&mut self.fonts, s, a, Shaping::Advanced);
        b.shape_until_scroll(&mut self.fonts, false);
        let runs: Vec<f32> = b.layout_runs().take(lines).map(|r| r.line_w).collect();
        let w = runs.iter().cloned().fold(0.0, f32::max);
        (b, w, runs.len() as f32 * size * 1.42)
    }

    /// The words of now: the first line, what stands under it and how many lines that may have.
    fn words(bar: &Bar) -> (String, String, usize) {
        let n = &bar.now;
        let ask = n.ask.as_ref().map(|a| a.2.trim().to_string()).unwrap_or_default();
        match bar.mode {
            Mode::Rest if bar.tiny() => (String::new(), String::new(), 0),
            Mode::Rest => ("SeaDive".into(), String::new(), 0),
            Mode::Type => (bar.input.clone(), String::new(), 0),
            Mode::Listen => (bar.tr("Listening", "سن رہا ہوں").into(), String::new(), 0),
            Mode::Work => {
                let p = n.work.as_ref().map(|w| w.1.clone()).unwrap_or_default();
                // The mark keeps a line that starts with an English name in Urdu order.
                (if bar.look.urdu { format!("\u{200f}{}", p.ur) } else { p.en }, String::new(), 0)
            }
            Mode::Ask => (bar.tr("Are you sure?", "کیا آپ کو یقین ہے؟").into(), ask, 3),
            Mode::Reply => (bar.tr("A question", "ایک سوال").into(), ask, 3),
            Mode::Look if n.ask.as_ref().is_some_and(|a| a.1 == "plan") => {
                (bar.tr("My plan is ready", "منصوبہ تیار ہے").into(), String::new(), 0)
            }
            Mode::Look => (bar.tr("I need you for a moment", "ذرا آپ کی ضرورت ہے").into(), ask, 1),
            Mode::Ended => {
                let (ok, s, said) = n.ended.as_ref().map(|e| (e.0, e.1, e.2.clone())).unwrap_or_default();
                let time = match (s, bar.look.urdu) {
                    (0..60, false) => format!("{s} s"),
                    (0..60, true) => format!("{s} سیکنڈ"),
                    (_, false) => format!("{} min", (s + 30) / 60),
                    (_, true) => format!("{} منٹ", (s + 30) / 60),
                };
                let t = match (ok, bar.look.urdu) {
                    (true, false) => format!("Done in {time}"),
                    (true, true) => format!("{time} میں مکمل"),
                    (false, false) => "Not finished".into(),
                    (false, true) => "مکمل نہیں ہوا".into(),
                };
                (t, said, 3)
            }
            Mode::Note => {
                (bar.tr("One thing", "ایک بات").into(), n.note.as_ref().map(|x| x.0.clone()).unwrap_or_default(), 3)
            }
        }
    }

    /// Whether a yes-or-no question can be read as a whole.
    pub fn fits(&mut self, bar: &Bar) -> bool {
        let Some((_, "confirm" | "confirm_here", q)) = &bar.now.ask else { return true };
        let q = q.trim().to_string();
        let (b, ..) = self.text(&q, 13.0, false, 316.0, 3);
        let n = b.layout_runs().count();
        n <= 3
    }

    /// How big the pill wants to be.
    pub fn size(&mut self, bar: &Bar) -> (f32, f32) {
        let (a, b, lines) = Self::words(bar);
        if bar.tiny() {
            return (40.0, 38.0);
        }
        let buttons = bar.buttons().len() as f32 * 32.0;
        let (_, aw, _) = self.text(&a, 13.5, true, 900.0, 1);
        let first = 40.0 + aw + 14.0 + if bar.mode == Mode::Ask { 0.0 } else { buttons };
        let (mut w, mut h) = match bar.mode {
            Mode::Type => (400.0, 38.0),
            Mode::Listen => (first + 74.0, 38.0),
            _ => (first.min(380.0), 38.0),
        };
        if lines > 0 && !b.is_empty() {
            let (_, bw, bh) = self.text(&b, 13.0, false, 316.0, lines);
            w = w.max(bw + 32.0).clamp(220.0, 348.0);
            h += bh + 8.0;
        }
        match bar.mode {
            Mode::Ask => (w, h) = (w.max(300.0), h + 42.0),
            Mode::Reply => (w, h) = (348.0, h + 40.0),
            _ => {}
        }
        (w, h.min(super::H - super::TOP - 6.0))
    }

    #[allow(clippy::too_many_arguments)]
    fn put(
        &mut self,
        s: &str,
        size: f32,
        bold: bool,
        c: (u8, u8, u8),
        at: (f32, f32),
        room: (f32, usize),
        k: f32,
        right: bool,
    ) -> f32 {
        let (b, w, _) = self.text(s, size * k, bold, room.0 * k, room.1);
        let (cw, ch) = (self.canvas.width() as i32, self.canvas.height() as i32);
        let limit = ((at.0 + if right { 0.0 } else { room.0 }) * k) as i32;
        let left = if right && room.1 <= 1 { (at.0 * k - w).max((at.0 - room.0) * k) } else { at.0 * k };
        let floor = if right { ((at.0 - room.0) * k) as i32 } else { 0 };
        let max_y = ((at.1 + room.1 as f32 * size * 1.42) * k) as i32 + 1;
        let left = if right && room.1 > 1 { (at.0 - room.0) * k } else { left };
        let limit = if right { (at.0 * k) as i32 } else { limit };
        let px = self.canvas.pixels_mut();
        b.draw(&mut self.fonts, &mut self.ink, Ink::rgb(c.0, c.1, c.2), |x, y, _, _, col| {
            let (x, y) = (left as i32 + x, (at.1 * k) as i32 + y);
            if x < floor || y < 0 || x >= cw.min(limit) || y >= ch.min(max_y) {
                return;
            }
            let mut a = col.a() as f32 / 255.0;
            // The end of a long line fades out.
            let end = if right { x - floor } else { limit - x } as f32;
            if room.1 <= 1 && w > room.0 * k && end < 16.0 * k {
                a *= end / (16.0 * k);
            }
            let i = (y * cw + x) as usize;
            let d = px[i];
            let mix = |s: u8, d: u8| ((s as f32 * a) + d as f32 * (1.0 - a)).round().min(255.0) as u8;
            let al = mix(255, d.alpha());
            let f = |s: u8, d: u8| mix(s, d).min(al);
            if let Some(p) =
                PremultipliedColorU8::from_rgba(f(col.r(), d.red()), f(col.g(), d.green()), f(col.b(), d.blue()), al)
            {
                px[i] = p;
            }
        });
        w / k
    }

    fn icon(&mut self, b: Btn, cx: f32, cy: f32, c: Color, k: f32, flip: f32) {
        let t = Transform::from_scale(k, k);
        let s = Stroke { width: 1.7, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
        let mut p = PathBuilder::new();
        let mut line = |pts: &[(f32, f32)]| {
            for (i, (x, y)) in pts.iter().enumerate() {
                if i == 0 {
                    p.move_to(cx + x, cy + y)
                } else {
                    p.line_to(cx + x, cy + y)
                }
            }
        };
        match b {
            Btn::Mic => {
                line(&[(0.0, 5.0), (0.0, 7.5)]);
                p.move_to(cx - 5.0, cy);
                p.cubic_to(cx - 5.0, cy + 6.6, cx + 5.0, cy + 6.6, cx + 5.0, cy);
                if let Some(r) = round(cx - 2.6, cy - 7.5, 5.2, 9.6, 2.6) {
                    self.canvas.fill_path(&r, &paint(c), FillRule::Winding, t, None);
                }
            }
            Btn::Write => {
                line(&[(-6.0, 6.0), (-5.0, 2.4), (3.6, -6.2), (6.2, -3.6), (-2.4, 5.0), (-6.0, 6.0)]);
            }
            Btn::Open => {
                line(&[(1.4, -6.0), (6.0, -6.0), (6.0, -1.4)]);
                line(&[(6.0, -6.0), (0.6, -0.6)]);
                line(&[(-1.4, 6.0), (-6.0, 6.0), (-6.0, 1.4)]);
                line(&[(-6.0, 6.0), (-0.6, 0.6)]);
            }
            Btn::Stop => {
                if let Some(r) = round(cx - 4.6, cy - 4.6, 9.2, 9.2, 2.4) {
                    self.canvas.fill_path(&r, &paint(c), FillRule::Winding, t, None);
                }
            }
            Btn::Send => {
                line(&[(-6.0 * flip, 0.0), (6.0 * flip, 0.0)]);
                line(&[(1.4 * flip, -4.8), (6.0 * flip, 0.0), (1.4 * flip, 4.8)]);
            }
            Btn::Close => {
                line(&[(-4.4, -4.4), (4.4, 4.4)]);
                line(&[(4.4, -4.4), (-4.4, 4.4)]);
            }
            Btn::Yes | Btn::No => {}
        }
        if let Some(path) = p.finish() {
            self.canvas.stroke_path(&path, &paint(c), &s, t, None);
        }
    }

    /// The little sea creature: a drop with fins, eyes that follow you, and moods.
    fn creature(&mut self, bar: &Bar, cx: f32, cy: f32, k: f32) {
        let t = bar.t;
        let tr = Transform::from_scale(k, k);
        let (wob, spin, r) = match bar.mode {
            Mode::Work => (0.09, 2.4, 11.0),
            Mode::Listen => (0.05 + bar.level * 0.22, 3.0, 10.5 + bar.level * 2.5),
            _ if bar.now.talks => (0.11, 4.0, 11.5),
            _ => (0.045, 0.0, 11.0),
        };
        let hop = if bar.splash < 1.2 { -(bar.splash * 8.0).sin().abs() * 5.0 * (1.2 - bar.splash) } else { 0.0 };
        let cy = cy + hop + if spin > 0.0 { (t * spin).sin() * 0.9 } else { 0.0 };
        let (hi, lo) = match bar.mode {
            Mode::Ask | Mode::Reply | Mode::Look | Mode::Note => ((255, 226, 160), (222, 138, 40)),
            Mode::Ended if !bar.now.ended.as_ref().is_some_and(|e| e.0) => ((255, 176, 184), (206, 62, 84)),
            _ => ((150, 255, 238), (14, 132, 176)),
        };
        // A soft light around it.
        if let Some(sh) = RadialGradient::new(
            Point::from_xy(cx, cy),
            Point::from_xy(cx, cy),
            r * 1.75,
            vec![GradientStop::new(0.35, rgba(hi, 0.34)), GradientStop::new(1.0, rgba(hi, 0.0))],
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            let p = Paint { shader: sh, anti_alias: true, ..Default::default() };
            if let Some(c) = PathBuilder::from_circle(cx, cy, r * 1.75) {
                self.canvas.fill_path(&c, &p, FillRule::Winding, tr, None);
            }
        }
        // Fins that paddle while it works.
        let flap = if spin > 0.0 { (t * 7.0).sin() * 1.6 } else { 0.0 };
        for s in [-1.0f32, 1.0] {
            let mut p = PathBuilder::new();
            p.move_to(cx + s * r * 0.72, cy + 1.0);
            p.quad_to(cx + s * (r + 5.0), cy - 2.0 + flap * s, cx + s * (r + 3.6), cy + 5.0 + flap * s);
            p.quad_to(cx + s * (r + 0.5), cy + 6.0, cx + s * r * 0.7, cy + 4.6);
            p.close();
            if let Some(p) = p.finish() {
                self.canvas.fill_path(&p, &paint(rgba(lo, 0.95)), FillRule::Winding, tr, None);
            }
        }
        if let Some(b) = blob(cx, cy, r, wob, t) {
            let sh = RadialGradient::new(
                Point::from_xy(cx - r * 0.35, cy - r * 0.45),
                Point::from_xy(cx, cy),
                r * 1.25,
                vec![GradientStop::new(0.0, rgba(hi, 1.0)), GradientStop::new(1.0, rgba(lo, 1.0))],
                SpreadMode::Pad,
                Transform::identity(),
            );
            if let Some(shader) = sh {
                let p = Paint { shader, anti_alias: true, ..Default::default() };
                self.canvas.fill_path(&b, &p, FillRule::Winding, tr, None);
            }
        }
        // Eyes.
        let dark = rgba((3, 28, 46), 1.0);
        let shut =
            if blinks(t) && bar.mode != Mode::Listen { (t % 4.7 / 0.26 * std::f32::consts::PI).sin() } else { 0.0 };
        let happy = bar.mode == Mode::Ended && bar.now.ended.as_ref().is_some_and(|e| e.0);
        let (ex, ey) = if bar.mode == Mode::Work { ((t * 1.3).sin() * 0.7, 0.35) } else { bar.eyes };
        for s in [-1.0f32, 1.0] {
            let (x, y) = (cx + s * 3.9 + ex * 1.7, cy - 1.0 + ey * 1.5);
            if happy {
                let mut p = PathBuilder::new();
                p.move_to(x - 2.0, y + 0.8);
                p.quad_to(x, y - 2.6, x + 2.0, y + 0.8);
                if let Some(p) = p.finish() {
                    let st = Stroke { width: 1.5, line_cap: LineCap::Round, ..Default::default() };
                    self.canvas.stroke_path(&p, &paint(dark), &st, tr, None);
                }
                continue;
            }
            let h = (2.5 * (1.0 - shut)).max(0.4);
            if let Some(o) = Rect::from_xywh(x - 1.75, y - h, 3.5, h * 2.0).and_then(PathBuilder::from_oval) {
                self.canvas.fill_path(&o, &paint(dark), FillRule::Winding, tr, None);
            }
            if shut < 0.3 {
                if let Some(o) = PathBuilder::from_circle(x + 0.6, y - 0.9, 0.75) {
                    self.canvas.fill_path(&o, &paint(rgba((255, 255, 255), 0.95)), FillRule::Winding, tr, None);
                }
            }
        }
        // Mouth: open while it talks.
        let mut p = PathBuilder::new();
        let open = if bar.now.talks { 1.0 + (t * 14.0).sin().abs() * 1.6 } else { 0.0 };
        let sad = bar.mode == Mode::Ended && !happy;
        p.move_to(cx - 2.0, cy + 4.0 + if sad { 1.2 } else { 0.0 });
        p.quad_to(cx, cy + if sad { 3.0 } else { 6.2 + open }, cx + 2.0, cy + 4.0 + if sad { 1.2 } else { 0.0 });
        if open > 0.0 {
            p.close();
        }
        if let Some(p) = p.finish() {
            let st = Stroke { width: 1.2, line_cap: LineCap::Round, ..Default::default() };
            if open > 0.0 {
                self.canvas.fill_path(&p, &paint(dark), FillRule::Winding, tr, None);
            }
            self.canvas.stroke_path(&p, &paint(dark), &st, tr, None);
        }
        // Drops that fly when a job is done.
        if bar.splash < 1.1 {
            for i in 0..9 {
                let a = i as f32 / 9.0 * std::f32::consts::TAU + 0.3;
                let d = 13.0 + bar.splash * (26.0 + (i % 3) as f32 * 9.0);
                let (x, y) = (cx + a.cos() * d, cy + a.sin() * d + bar.splash * bar.splash * 26.0);
                if let Some(o) = PathBuilder::from_circle(x, y, 2.3 * (1.1 - bar.splash) + 0.2) {
                    self.canvas.fill_path(&o, &paint(rgba(GLOW, 1.1 - bar.splash)), FillRule::Winding, tr, None);
                }
            }
        }
    }

    /// The whole window as it is now, `k` pixels for each point.
    pub fn draw(&mut self, bar: &Bar, k: f32) -> &Pixmap {
        let size = ((super::W * k).round() as u32, (super::H * k).round() as u32);
        if (self.canvas.width(), self.canvas.height()) != size {
            self.canvas = Pixmap::new(size.0, size.1).expect("a small picture");
        }
        self.canvas.fill(Color::TRANSPARENT);
        let tr = Transform::from_scale(k, k);
        let (x, y, w, h) = bar.pill();
        let r = 19.0f32.min(h / 2.0);
        // A thin shadow, the glass, and light on its edge.
        for (i, a) in [(3.0, 0.07), (1.8, 0.12), (0.8, 0.2)] {
            if let Some(p) = round(x - i, y - i + 1.0, w + i * 2.0, h + i * 2.0, r + i) {
                self.canvas.fill_path(&p, &paint(rgba((0, 8, 18), a)), FillRule::Winding, tr, None);
            }
        }
        let Some(glass) = round(x, y, w, h, r) else { return &self.canvas };
        let sh = LinearGradient::new(
            Point::from_xy(x, y),
            Point::from_xy(x + w * 0.4, y + h),
            vec![GradientStop::new(0.0, rgba((9, 48, 74), 0.985)), GradientStop::new(1.0, rgba((3, 20, 38), 0.985))],
            SpreadMode::Pad,
            Transform::identity(),
        );
        if let Some(shader) = sh {
            let p = Paint { shader, anti_alias: true, ..Default::default() };
            self.canvas.fill_path(&glass, &p, FillRule::Winding, tr, None);
        }
        // While it works the glass fills with water.
        if let (Mode::Work, Some((_, _, steps))) = (bar.mode, &bar.now.work) {
            let full = 1.0 - (-(*steps as f32 + 1.0) / 7.0).exp();
            let mut p = PathBuilder::new();
            let edge = if bar.look.urdu { x + w - w * full } else { x + w * full };
            let back = if bar.look.urdu { x + w } else { x };
            p.move_to(back, y);
            p.line_to(edge, y);
            for i in 1..=8 {
                let yy = y + h * i as f32 / 8.0;
                p.line_to(edge + (bar.t * 3.0 + i as f32 * 0.9).sin() * 3.0, yy);
            }
            p.line_to(back, y + h);
            p.close();
            if let (Some(p), Some(mut m)) = (p.finish(), Mask::new(size.0, size.1)) {
                m.fill_path(&glass, FillRule::Winding, true, tr);
                self.canvas.fill_path(&p, &paint(rgba((28, 158, 176), 0.34)), FillRule::Winding, tr, Some(&m));
            }
        }
        let rim = LinearGradient::new(
            Point::from_xy(x, y),
            Point::from_xy(x + w, y + h),
            vec![
                GradientStop::new(0.0, rgba(GLOW, 0.75)),
                GradientStop::new(0.45, rgba(GLOW, 0.14)),
                GradientStop::new(1.0, rgba((92, 150, 255), 0.5)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        );
        if let Some(shader) = rim {
            let p = Paint { shader, anti_alias: true, ..Default::default() };
            self.canvas.stroke_path(&glass, &p, &Stroke { width: 1.1, ..Default::default() }, tr, None);
        }
        let ur = bar.look.urdu;
        self.creature(bar, if ur { x + w - 20.0 } else { x + 20.0 }, y + 19.0, k);
        let (a, b, lines) = Self::words(bar);
        let buttons =
            if bar.mode == Mode::Ask || bar.mode == Mode::Reply { 0.0 } else { bar.buttons().len() as f32 * 32.0 };
        let tx = if ur { x + w - 40.0 } else { x + 40.0 };
        let room = (w - 48.0 - buttons - if bar.mode == Mode::Listen { 66.0 } else { 0.0 }).max(4.0);
        if bar.mode == Mode::Type {
            self.field(bar, tx, y + 9.0, room, k);
        } else {
            self.put(&a, 13.5, true, FOAM, (tx, y + 9.4), (room, 1), k, ur);
        }
        if lines > 0 && !b.is_empty() && h > 52.0 {
            let tx = if ur { x + w - 16.0 } else { x + 16.0 };
            self.put(&b, 13.0, false, SOFT, (tx, y + 40.0), (w - 32.0, lines), k, ur);
        }
        if bar.mode == Mode::Reply && h > 70.0 {
            if let Some(p) = round(x + 10.0, y + h - 38.0, w - 20.0, 32.0, 14.0) {
                self.canvas.fill_path(&p, &paint(rgba((1, 12, 24), 0.75)), FillRule::Winding, tr, None);
            }
            self.field(bar, if ur { x + w - 22.0 } else { x + 22.0 }, y + h - 32.0, w - 74.0, k);
        }
        if bar.mode == Mode::Listen {
            // Water moves with the voice.
            let from = if ur { x + 40.0 } else { x + w - 40.0 - 62.0 };
            for i in 0..11 {
                let s = (bar.t * 9.0 + i as f32 * 0.85).sin().abs();
                let hh = 3.0 + (bar.level * 19.0) * s * (1.0 - (i as f32 - 5.0).abs() / 8.0);
                if let Some(p) = round(from + i as f32 * 5.6, y + 19.0 - hh / 2.0, 3.0, hh, 1.5) {
                    self.canvas.fill_path(&p, &paint(rgba(GLOW, 0.9)), FillRule::Winding, tr, None);
                }
            }
        }
        for b in bar.buttons() {
            let Some((cx, cy, half)) = bar.place(b) else { continue };
            let over = bar.over == Some(b);
            if matches!(b, Btn::Yes | Btn::No) {
                if h < 80.0 {
                    continue;
                }
                let yes = b == Btn::Yes;
                if let Some(p) = round(cx - half, cy - 16.0, half * 2.0, 32.0, 13.0) {
                    let c = if yes {
                        rgba(AMBER, if over { 1.0 } else { 0.92 })
                    } else {
                        rgba(SOFT, if over { 0.34 } else { 0.18 })
                    };
                    self.canvas.fill_path(&p, &paint(c), FillRule::Winding, tr, None);
                }
                let s = if yes { bar.tr("Yes, do it", "ہاں، کریں") } else { bar.tr("No", "نہیں") };
                let (_, tw, _) = self.text(s, 13.0, true, 300.0, 1);
                let c = if yes { (58, 34, 0) } else { FOAM };
                self.put(s, 13.0, true, c, (cx - tw / 2.0, cy - 9.4), (tw + 20.0, 1), k, false);
                continue;
            }
            let c = if b == Btn::Stop { RED } else { FOAM };
            if over || matches!(b, Btn::Send | Btn::Stop) {
                if let Some(p) = PathBuilder::from_circle(cx, cy, half) {
                    let a = if over { 0.3 } else { 0.15 };
                    self.canvas.fill_path(
                        &p,
                        &paint(rgba(if b == Btn::Stop { RED } else { GLOW }, a)),
                        FillRule::Winding,
                        tr,
                        None,
                    );
                }
            }
            self.icon(b, cx, cy, rgba(c, if over { 1.0 } else { 0.85 }), k, if ur { -1.0 } else { 1.0 });
        }
        let s = bar.solid * if bar.drop > 4.0 { (1.0 - bar.away.at).clamp(0.0, 1.0) } else { 1.0 };
        if s < 0.995 {
            for p in self.canvas.data_mut() {
                *p = (*p as f32 * s) as u8;
            }
        }
        &self.canvas
    }

    /// What is being written, always showing its end, and the caret.
    fn field(&mut self, bar: &Bar, x: f32, y: f32, room: f32, k: f32) {
        let ur = bar.look.urdu;
        if bar.input.is_empty() {
            let hint = if bar.mode == Mode::Reply {
                bar.tr("Your answer…", "آپ کا جواب…")
            } else {
                bar.tr("Tell me what to do…", "بتائیں کیا کرنا ہے…")
            };
            self.put(hint, 13.5, false, SOFT, (if ur { x - 5.0 } else { x + 5.0 }, y), (room, 1), k, ur);
        }
        let mut show = bar.input.clone();
        while show.chars().count() > 4 && self.text(&show, 13.5, false, 0.0, 1).1 > room - 12.0 {
            show = show.chars().skip(4).collect();
        }
        let w = if show.is_empty() { 0.0 } else { self.put(&show, 13.5, false, FOAM, (x, y), (room + 14.0, 1), k, ur) };
        if bar.t % 1.1 < 0.62 && bar.wants_keys() {
            let cx = if ur { x - w - 2.0 } else { x + w + 1.0 };
            if let Some(p) = round(cx, y + 2.0, 1.7, 16.0, 0.8) {
                let c = paint(rgba(GLOW, 1.0));
                self.canvas.fill_path(&p, &c, FillRule::Winding, Transform::from_scale(k, k), None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use crate::plain::Plain;

    /// Every state fits in its window. With SEADIVE_BAR_PICTURES the pictures are kept.
    #[test]
    fn every_state_is_drawn() {
        let keep = std::env::var_os("SEADIVE_BAR_PICTURES").map(std::path::PathBuf::from);
        let Ok(mut brush) = super::Brush::new() else { return };
        let ago = Instant::now();
        let long = "Send this email to Ali: “The invoice for December is attached, please pay it before Friday.”";
        for urdu in [false, true] {
            let mut sheet = vec![];
            for (name, now, input, hover) in [
                ("rest", Now::default(), "", false),
                ("hover", Now::default(), "", true),
                ("type", Now::default(), "open notepad and write hello", false),
                ("listen", Now { hears: Some(0.7), ..Default::default() }, "", false),
                (
                    "work",
                    Now {
                        work: Some((
                            "t".into(),
                            Plain {
                                icon: "web", en: "Opening daraz.pk".into(), ur: "daraz.pk کھول رہا ہوں".into()
                            },
                            4,
                        )),
                        ..Default::default()
                    },
                    "",
                    false,
                ),
                ("ask", Now { ask: Some(("q".into(), "confirm", long.into())), ..Default::default() }, "", false),
                (
                    "reply",
                    Now {
                        ask: Some(("q".into(), "text", "Which folder should I put it in?".into())),
                        ..Default::default()
                    },
                    "",
                    false,
                ),
                (
                    "done",
                    Now {
                        ended: Some((
                            true,
                            14,
                            "Found 3 kettles. The cheapest is Rs 2,450 with free delivery.".into(),
                            ago,
                        )),
                        ..Default::default()
                    },
                    "",
                    false,
                ),
                (
                    "failed",
                    Now { ended: Some((false, 80, "the page did not open".into(), ago)), ..Default::default() },
                    "",
                    false,
                ),
            ] {
                let mut b = Bar::new(Look { urdu, hide: None });
                b.now = now;
                if !input.is_empty() {
                    b.event(Ev::Shortcut);
                    b.event(Ev::Text(input.into()));
                }
                for _ in 0..90 {
                    let s = brush.size(&b);
                    assert!(s.0 <= W - 12.0 && s.1 <= H - TOP, "{name}: {s:?}");
                    b.tick(0.02, if hover { (W / 2.0, 20.0) } else { (900.0, 500.0) }, s);
                    if name == "done" {
                        b.splash = 0.35;
                    }
                }
                let p = brush.draw(&b, 2.0);
                assert!(p.pixel(W as u32, 40).unwrap().alpha() > 60, "{name} is empty");
                assert_eq!(p.pixel(2, H as u32 * 2 - 3).unwrap().alpha(), 0, "{name} covers its corner");
                sheet.push(p.clone());
            }
            if let Some(d) = &keep {
                let mut all = tiny_skia::Pixmap::new(W as u32 * 2 * 3, H as u32 * 2 * 3).unwrap();
                all.fill(tiny_skia::Color::from_rgba8(214, 222, 228, 255));
                for (i, p) in sheet.iter().enumerate() {
                    let (x, y) = (i as i32 % 3 * W as i32 * 2, i as i32 / 3 * H as i32 * 2);
                    all.draw_pixmap(x, y, p.as_ref(), &Default::default(), Default::default(), None);
                }
                let (w, h) = (all.width(), all.height());
                let img = image::RgbaImage::from_raw(w, h, all.take()).unwrap();
                img.save(d.join(if urdu { "bar-ur.png" } else { "bar-en.png" })).unwrap();
            }
        }
    }
}
