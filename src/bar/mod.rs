//! The floating bar: a drop of water under the camera that shows what SeaDive is
//! doing, asks its questions, takes your words and gets out of the way by itself.
//!
//! A small native window of its own, drawn here: no browser, no web page. While
//! nothing moves it is not redrawn at all.

mod paint;
#[cfg(windows)]
#[path = "win.rs"]
mod sys;
#[cfg(target_os = "linux")]
#[path = "x11.rs"]
mod sys;
#[cfg(not(any(windows, target_os = "linux")))]
mod sys {
    pub struct Window;
    impl Window {
        pub fn open(_: (u32, u32), _: Option<[f32; 2]>, _: &str, _: bool) -> anyhow::Result<Self> {
            anyhow::bail!("the floating bar is not there for this system yet; use the app window")
        }
    }
}

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::engine::Engine;
use crate::plain::Plain;
use crate::prompt::{Answer, UiEvent};

/// The window, in points. The pill moves and grows inside it; the rest is see-through.
pub const W: f32 = 460.0;
pub const H: f32 = 200.0;
/// The top of the pill.
pub const TOP: f32 = 8.0;

/// What the person can do with it.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Send(String),
    Listen,
    Quiet,
    Stop,
    Open,
    Yes,
    No,
    /// The answer to a question in words.
    Reply(String),
    /// Dragged to another place: the middle of its top, as shares of the screen.
    Moved([f32; 2]),
}

/// What comes from the window.
#[derive(Debug, Clone, PartialEq)]
pub enum Ev {
    /// `real` is false when a program made the click, not a hand.
    Down {
        x: f32,
        y: f32,
        real: bool,
    },
    Up {
        x: f32,
        y: f32,
        real: bool,
    },
    Text(String),
    Back,
    Enter,
    Esc,
    /// The keys chosen for it were pressed somewhere.
    Shortcut,
    Moved([f32; 2]),
    Unfocused,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub urdu: bool,
    /// Seconds until it hides when nothing happens. `None` stays.
    pub hide: Option<f32>,
}

/// What is going on, written by the engine's events and read by the window.
#[derive(Debug, Clone, Default)]
pub struct Now {
    /// The running task: what it does now and how many steps it took.
    pub work: Option<(String, Plain, u32)>,
    pub ask: Option<(String, &'static str, String)>,
    /// How the last one ended: well or not, seconds, what it said.
    pub ended: Option<(bool, u64, String, Instant)>,
    /// The microphone is open, with how loud it is.
    pub hears: Option<f32>,
    /// SeaDive is talking.
    pub talks: bool,
    /// Something to say for a few seconds.
    pub note: Option<(String, Instant)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Rest,
    Type,
    Listen,
    Work,
    /// Yes or no.
    Ask,
    /// A question in words.
    Reply,
    /// Something that needs the big window: a password or a plan.
    Look,
    Ended,
    Note,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Btn {
    Mic,
    Write,
    Open,
    Stop,
    Yes,
    No,
    Send,
    Close,
}

/// A value that follows its target like something on a soft spring.
#[derive(Debug, Clone, Copy, Default)]
pub struct Spring {
    pub at: f32,
    speed: f32,
}

impl Spring {
    fn to(at: f32) -> Self {
        Spring { at, speed: 0.0 }
    }
    /// Returns whether it still moves.
    fn follow(&mut self, target: f32, stiff: f32, damp: f32, dt: f32) -> bool {
        // Small steps keep it calm when a frame came late.
        let n = (dt / 0.008).ceil().clamp(1.0, 12.0);
        let h = dt.min(0.1) / n;
        for _ in 0..n as u32 {
            self.speed += (stiff * (target - self.at) - damp * self.speed) * h;
            self.at += self.speed * h;
        }
        if (self.at - target).abs() < 0.3 && self.speed.abs() < 3.0 {
            (self.at, self.speed) = (target, 0.0);
            return false;
        }
        true
    }
}

/// Everything the bar knows about itself. No window and no clock of its own, so it can be tested.
pub struct Bar {
    pub look: Look,
    pub now: Now,
    pub mode: Mode,
    pub input: String,
    pub w: Spring,
    pub h: Spring,
    /// 0 is in view, 1 is above the edge of the screen.
    pub away: Spring,
    /// 1 is solid; fainter while it works and nobody points at it.
    pub solid: f32,
    pub hover: bool,
    pub over: Option<Btn>,
    /// Seconds since it started, for everything that swims.
    pub t: f32,
    /// Where the eyes look: from -1 to 1.
    pub eyes: (f32, f32),
    typing: bool,
    /// You went to another window in the middle of writing; the words are kept.
    left: bool,
    /// A question fits into the bar as a whole. Yes is only offered then.
    pub fits: bool,
    /// Seconds since something happened.
    quiet: f32,
    /// The pointer rests at the edge above the hidden bar.
    knock: f32,
    pressed: Option<(Option<Btn>, f32, f32)>,
    last_click: f32,
    /// A film or a game fills the screen.
    pub busy_screen: bool,
    /// It may not be in SeaDive's own pictures: where the system cannot leave it out, it steps aside.
    pub shy: bool,
    /// How far from the top of the screen it was put. Away from the edge it fades instead of sliding out.
    pub drop: f32,
    pub level: f32,
    pub splash: f32,
}

/// How long the end of a job is shown.
const ENDED_S: f32 = 9.0;

impl Bar {
    pub fn new(look: Look) -> Self {
        Bar {
            look,
            now: Now::default(),
            mode: Mode::Rest,
            input: String::new(),
            w: Spring::to(40.0),
            h: Spring::to(38.0),
            away: Spring::to(0.0),
            solid: 1.0,
            hover: false,
            over: None,
            t: 0.0,
            eyes: (0.0, 0.0),
            typing: false,
            left: false,
            fits: true,
            quiet: 0.0,
            knock: 0.0,
            pressed: None,
            last_click: -9.0,
            busy_screen: false,
            shy: false,
            drop: 0.0,
            level: 0.0,
            splash: 9.0,
        }
    }

    pub fn tr(&self, en: &'static str, ur: &'static str) -> &'static str {
        if self.look.urdu {
            ur
        } else {
            en
        }
    }

    fn choose(&self) -> Mode {
        let n = &self.now;
        match &n.ask {
            Some((_, "confirm" | "confirm_here", _)) if self.fits => return Mode::Ask,
            Some((_, "text", _)) => return Mode::Reply,
            Some(_) => return Mode::Look,
            None => {}
        }
        if n.hears.is_some() {
            return Mode::Listen;
        }
        if self.typing {
            return Mode::Type;
        }
        if n.work.is_some() {
            return Mode::Work;
        }
        if n.note.as_ref().is_some_and(|x| x.1.elapsed().as_secs_f32() < 6.0) {
            return Mode::Note;
        }
        if n.ended.as_ref().is_some_and(|e| e.3.elapsed().as_secs_f32() < ENDED_S) {
            return Mode::Ended;
        }
        Mode::Rest
    }

    /// The buttons of now, from the right edge inwards.
    pub fn buttons(&self) -> Vec<Btn> {
        match self.mode {
            Mode::Rest if self.hover => vec![Btn::Open, Btn::Write, Btn::Mic],
            Mode::Rest => vec![],
            Mode::Type | Mode::Reply => vec![Btn::Send],
            Mode::Listen => vec![Btn::Close],
            Mode::Work if self.hover => vec![Btn::Stop, Btn::Open],
            Mode::Work => vec![Btn::Stop],
            Mode::Ask => vec![Btn::Yes, Btn::No],
            Mode::Look | Mode::Ended | Mode::Note => vec![Btn::Open],
        }
    }

    /// At rest for a few seconds only the creature is left, so it covers next to nothing.
    pub fn tiny(&self) -> bool {
        self.mode == Mode::Rest && !self.hover && self.quiet > 4.0
    }

    /// The pill as x, y, width, height.
    pub fn pill(&self) -> (f32, f32, f32, f32) {
        let y = TOP - self.away.at * if self.drop > 4.0 { 6.0 } else { self.h.at + TOP + 6.0 };
        ((W - self.w.at) / 2.0, y, self.w.at, self.h.at)
    }

    /// Where a button is: its middle and half its width.
    pub fn place(&self, b: Btn) -> Option<(f32, f32, f32)> {
        let i = self.buttons().iter().position(|x| *x == b)?;
        let (x, y, w, h) = self.pill();
        if self.mode == Mode::Ask {
            // Two wide buttons in the lower row.
            let half = (w - 36.0) / 4.0;
            let cx = if (i == 0) != self.look.urdu { x + w - 14.0 - half } else { x + 14.0 + half };
            return Some((cx, y + h - 25.0, half));
        }
        let step = 32.0 * i as f32 + 21.0;
        let cy = if self.mode == Mode::Reply { y + h - 21.0 } else { y + 19.0 };
        Some((if self.look.urdu { x + step } else { x + w - step }, cy, 14.0))
    }

    fn hit(&self, px: f32, py: f32) -> Option<Btn> {
        let mine = |b: &&Btn| {
            let Some((cx, cy, half)) = self.place(**b) else { return false };
            (px - cx).abs() <= half + 2.0 && (py - cy).abs() <= 17.0
        };
        let bs = self.buttons();
        let found = bs.iter().find(mine).copied();
        found
    }

    pub fn inside(&self, px: f32, py: f32) -> bool {
        let (x, y, w, h) = self.pill();
        px >= x && px <= x + w && py >= y && py <= y + h
    }

    /// Something happened: come out and stay for a while.
    pub fn wake(&mut self) {
        self.quiet = 0.0;
    }

    pub fn hidden(&self) -> bool {
        self.away.at > 0.98
    }

    /// Whether the keyboard should go to it.
    pub fn wants_keys(&self) -> bool {
        self.typing && !self.left
    }

    fn should_hide(&self) -> bool {
        // A question always stays in view.
        if matches!(self.mode, Mode::Ask | Mode::Reply | Mode::Look | Mode::Type | Mode::Listen) || self.hover {
            return false;
        }
        if self.busy_screen || self.shy && self.mode == Mode::Work {
            return true;
        }
        self.look.hide.is_some_and(|s| self.mode == Mode::Rest && self.quiet > s)
    }

    /// Moves on by `dt` seconds. `mouse` is where the pointer is, in points of the
    /// window. Returns whether it has to be drawn again and whether it still moves.
    pub fn tick(&mut self, dt: f32, mouse: (f32, f32), size: (f32, f32)) -> (bool, bool) {
        self.t += dt;
        self.quiet += dt;
        let before = (self.mode, self.hover, self.over);
        let mode = self.choose();
        if mode != self.mode {
            if mode == Mode::Ended {
                self.splash = if self.now.ended.as_ref().is_some_and(|e| e.0) { 0.0 } else { 9.0 };
            }
            self.mode = mode;
            self.wake();
        }
        let near = self.away.at < 0.5 && self.inside(mouse.0, mouse.1);
        if near {
            self.wake();
        }
        self.hover = near;
        self.over = if near { self.hit(mouse.0, mouse.1) } else { None };
        // A pointer that rests at the very edge brings it back; one that only passes does not.
        let at_edge = (mouse.0 - W / 2.0).abs() < 110.0 && mouse.1 + self.drop < 3.0;
        self.knock = if self.away.at > 0.5 && at_edge { self.knock + dt } else { 0.0 };
        if self.knock > 0.22 {
            self.wake();
            self.busy_screen = false;
        }
        let hide = self.should_hide() && self.knock <= 0.22;
        let (dx, dy) = (mouse.0 - (W - self.w.at) / 2.0 - 20.0, mouse.1 - TOP - 19.0);
        let far = (dx * dx + dy * dy).sqrt().max(1.0);
        let look = (far / 60.0).min(1.0);
        let to = (dx / far * look, dy / far * look);
        let turned = (self.eyes.0 - to.0).abs() + (self.eyes.1 - to.1).abs() > 0.04;
        if !self.hidden() {
            self.eyes = (self.eyes.0 + (to.0 - self.eyes.0) * 0.3, self.eyes.1 + (to.1 - self.eyes.1) * 0.3);
        }
        let hears = self.now.hears.unwrap_or(0.0);
        self.level += (hears - self.level) * 0.4;
        self.splash += dt;
        let mut moves = self.away.follow(if hide { 1.0 } else { 0.0 }, 190.0, 24.0, dt.min(0.05));
        if hide && self.away.at > 0.97 || !hide && self.away.at < 0.02 {
            self.away = Spring::to(if hide { 1.0 } else { 0.0 });
            moves = false;
        }
        moves |= self.w.follow(size.0, 260.0, 21.0, dt);
        moves |= self.h.follow(size.1, 260.0, 24.0, dt);
        let faint = self.mode == Mode::Work && !self.hover && self.quiet > 1.6;
        let solid = if faint { 0.5 } else { 1.0 };
        if (self.solid - solid).abs() > 0.01 {
            self.solid += (solid - self.solid) * (dt * 9.0).min(1.0);
            moves = true;
        } else {
            self.solid = solid;
        }
        let shown = !self.hidden();
        // Things that swim by themselves; at rest there is only a blink now and then.
        let alive = shown
            && (matches!(self.mode, Mode::Listen | Mode::Work | Mode::Type | Mode::Reply)
                || self.now.talks
                || self.splash < 1.6
                || paint::blinks(self.t)
                || turned);
        let dirty = moves || alive || before != (self.mode, self.hover, self.over);
        (dirty, moves || self.splash < 1.6 || self.mode == Mode::Listen && shown)
    }

    /// What an event of the window leads to.
    pub fn event(&mut self, e: Ev) -> Option<Act> {
        self.wake();
        match e {
            Ev::Down { x, y, .. } => {
                self.pressed = Some((self.hit(x, y), x, y));
                None
            }
            Ev::Up { x, y, real } => {
                let (b, dx, dy) = self.pressed.take()?;
                if (x - dx).abs() + (y - dy).abs() > 8.0 || b != self.hit(x, y) {
                    return None;
                }
                self.click(b, real)
            }
            Ev::Text(t) => {
                if self.typing {
                    let clean: String = t.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
                    self.input.push_str(&clean);
                    self.input = self.input.chars().take(2000).collect();
                }
                None
            }
            Ev::Back => {
                self.input.pop();
                None
            }
            Ev::Enter => self.send(),
            Ev::Esc => {
                if self.now.hears.is_some() {
                    return Some(Act::Quiet);
                }
                self.typing = false;
                self.input.clear();
                (self.mode == Mode::Reply).then_some(Act::No)
            }
            Ev::Shortcut => {
                // Once to write, once more to speak.
                if self.now.hears.is_some() {
                    return Some(Act::Quiet);
                }
                if self.typing && !self.left && self.input.is_empty() && self.mode == Mode::Type {
                    self.typing = false;
                    return Some(Act::Listen);
                }
                (self.typing, self.left) = (true, false);
                None
            }
            Ev::Moved(at) => {
                self.pressed = None;
                Some(Act::Moved(at))
            }
            Ev::Unfocused => {
                if self.input.trim().is_empty() && self.mode == Mode::Type {
                    self.typing = false;
                }
                self.left = true;
                None
            }
        }
    }

    fn send(&mut self) -> Option<Act> {
        let t = self.input.trim().to_string();
        if t.is_empty() {
            return None;
        }
        self.typing = false;
        self.input.clear();
        Some(if self.mode == Mode::Reply { Act::Reply(t) } else { Act::Send(t) })
    }

    fn click(&mut self, b: Option<Btn>, real: bool) -> Option<Act> {
        let twice = self.t - self.last_click < 0.45;
        self.last_click = self.t;
        match b {
            Some(Btn::Mic) => Some(Act::Listen),
            Some(Btn::Write) => {
                (self.typing, self.left) = (true, false);
                None
            }
            Some(Btn::Open) => Some(Act::Open),
            Some(Btn::Stop) => Some(Act::Stop),
            // A program must not agree in your name: only a hand can press Yes.
            Some(Btn::Yes) => Some(if real { Act::Yes } else { Act::Open }),
            Some(Btn::No) => Some(Act::No),
            Some(Btn::Send) => self.send(),
            Some(Btn::Close) => Some(Act::Quiet),
            None if twice => {
                self.typing = false;
                Some(Act::Open)
            }
            None if matches!(self.mode, Mode::Rest | Mode::Type | Mode::Ended | Mode::Reply | Mode::Note) => {
                (self.typing, self.left) = (true, false);
                (self.now.ended, self.now.note) = (None, None);
                None
            }
            None => None,
        }
    }
}

/// The keys that really bring it out.
static KEYS: Mutex<String> = Mutex::new(String::new());

#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
fn keys_are(k: Option<&str>) {
    *KEYS.lock().unwrap() = k.unwrap_or("").into();
}

pub fn keys() -> String {
    KEYS.lock().unwrap().clone()
}

fn look(cfg: &crate::config::Config) -> Look {
    let urdu = match cfg.ui_language.as_str() {
        "ur" => true,
        "en" => false,
        _ => ["LC_ALL", "LANG"].iter().any(|k| std::env::var(k).is_ok_and(|v| v.starts_with("ur"))),
    };
    let hide = match cfg.bar_hide_s {
        0 => None,
        // Right away means: when you have seen it.
        1 => Some(1.5),
        s => Some(s.min(3600) as f32),
    };
    Look { urdu, hide }
}

/// Opens the bar on a thread of its own. `open` opens the big window.
pub fn start(engine: Arc<Engine>, open: impl Fn() + Send + Sync + 'static) {
    if engine.desk.backend == "fake" && std::env::var_os("SEADIVE_BAR").is_none() {
        return;
    }
    let now = Arc::new(Mutex::new(Now::default()));
    let rt = tokio::runtime::Handle::current();
    let (n, e) = (now.clone(), engine.clone());
    let open = Arc::new(open);
    std::thread::Builder::new()
        .name("bar".into())
        .spawn(move || loop {
            // Turning it off takes the window, the keys and its seat for questions away.
            if e.cfg().bar {
                if let Err(x) = live(e.clone(), n.clone(), rt.clone(), open.clone()) {
                    tracing::info!("no floating bar: {x:#}");
                    return;
                }
                *n.lock().unwrap() = Now::default();
            }
            std::thread::sleep(Duration::from_millis(500));
        })
        .ok();
}

/// Counts as an open window for questions for as long as it is there.
struct Seat(Arc<Engine>);
impl Drop for Seat {
    fn drop(&mut self) {
        self.0.prompts.ui_disconnected();
    }
}

/// Stops listening to the engine when the bar goes away.
#[cfg(any(windows, target_os = "linux"))]
struct News(tokio::task::JoinHandle<()>);
#[cfg(any(windows, target_os = "linux"))]
impl Drop for News {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn live(
    _: Arc<Engine>,
    _: Arc<Mutex<Now>>,
    _: tokio::runtime::Handle,
    _: Arc<impl Fn() + Send + Sync>,
) -> anyhow::Result<()> {
    sys::Window::open((0, 0), None, "", false).map(|_| ())
}

#[cfg(any(windows, target_os = "linux"))]
fn live(
    engine: Arc<Engine>,
    now: Arc<Mutex<Now>>,
    rt: tokio::runtime::Handle,
    open: Arc<impl Fn() + Send + Sync + 'static>,
) -> anyhow::Result<()> {
    let cfg = engine.cfg();
    let mut win = sys::Window::open((W as u32, H as u32), cfg.bar_at, &cfg.bar_shortcut, cfg.bar_in_pictures)?;
    let mut brush = paint::Brush::new()?;
    let mut bar = Bar::new(look(&cfg));
    // SEADIVE_FILM keeps it in view on Linux, to film what Windows shows.
    bar.shy = !win.unseen() && std::env::var_os("SEADIVE_FILM").is_none();
    engine.prompts.ui_connected();
    let _seat = Seat(engine.clone());
    let _news = News(rt.spawn(follow(engine.clone(), now.clone())));
    let hearing: Arc<Mutex<Option<tokio::task::JoinHandle<()>>>> = Arc::default();
    let mut last = Instant::now();
    let (mut looked, mut wait) = (Instant::now() - Duration::from_secs(9), Duration::from_millis(16));
    let mut keys = false;
    let mut shown = false;
    loop {
        let events = win.poll(wait)?;
        let dt = last.elapsed().as_secs_f32().min(0.25);
        last = Instant::now();
        if looked.elapsed() > Duration::from_millis(1500) {
            looked = Instant::now();
            let cfg = engine.cfg();
            if !cfg.bar {
                win.hide();
                return Ok(());
            }
            bar.look = look(&cfg);
            bar.busy_screen = win.filled();
        }
        bar.now = now.lock().unwrap().clone();
        bar.fits = brush.fits(&bar);
        for e in events {
            // Clicks SeaDive makes itself never count as yours. X11 does not mark them.
            let e = match e {
                Ev::Up { x, y, real } => Ev::Up { x, y, real: real && !engine.desk.inject.just_now() },
                e => e,
            };
            let Some(a) = bar.event(e) else { continue };
            act(&engine, &now, &rt, &hearing, a, &*open);
        }
        {
            // What the bar itself has put away stays away.
            let mut n = now.lock().unwrap();
            if bar.now.ended.is_none() {
                n.ended = None;
            }
            if bar.now.note.is_none() {
                n.note = None;
            }
        }
        if bar.wants_keys() != keys {
            keys = bar.wants_keys();
            win.keyboard(keys);
        }
        let mouse = win.mouse();
        bar.drop = win.drop();
        let size = brush.size(&bar);
        let (dirty, moves) = bar.tick(dt, mouse, size);
        if dirty || !shown {
            if bar.hidden() {
                win.hide();
                shown = false;
            } else {
                let scale = win.scale();
                win.show(brush.draw(&bar, scale), &bar)?;
                shown = true;
            }
        }
        wait = Duration::from_millis(match (moves, dirty) {
            (true, _) => 16,
            (_, true) => 45,
            _ => 100,
        });
    }
}

#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
fn act(
    engine: &Arc<Engine>,
    now: &Arc<Mutex<Now>>,
    rt: &tokio::runtime::Handle,
    hearing: &Arc<Mutex<Option<tokio::task::JoinHandle<()>>>>,
    a: Act,
    open: &(dyn Fn() + Send + Sync),
) {
    let ask = now.lock().unwrap().ask.clone();
    let reply = |a: Answer| {
        if let Some((id, ..)) = &ask {
            engine.prompts.answer(id, a);
        }
    };
    match a {
        Act::Open => open(),
        Act::Stop => {
            engine.guard.request_stop();
            engine.speaker.stop();
        }
        Act::Yes => reply(Answer::Confirm(true)),
        Act::No => match ask.as_ref().map(|x| x.1) {
            Some("text") => reply(Answer::Text(None)),
            _ => reply(Answer::Confirm(false)),
        },
        Act::Reply(t) => reply(Answer::Text(Some(t))),
        Act::Moved(at) => {
            engine.update_cfg(|c| c.bar_at = Some(at));
            let _ = engine.cfg().save(&["bar_at"]);
        }
        Act::Send(t) => {
            let _in = rt.enter();
            send(engine, now, t);
        }
        Act::Quiet => {
            if let Some(h) = hearing.lock().unwrap().take() {
                h.abort();
            }
            now.lock().unwrap().hears = None;
        }
        Act::Listen => {
            let (e, n) = (engine.clone(), now.clone());
            n.lock().unwrap().hears = Some(0.0);
            e.speaker.stop();
            let h = rt.spawn(async move {
                let n2 = n.clone();
                let r = crate::listen::once(&e.cfg(), move |l| {
                    if let Some(x) = n2.lock().unwrap().hears.as_mut() {
                        *x = l;
                    }
                })
                .await;
                n.lock().unwrap().hears = None;
                match r {
                    Ok(t) if !t.trim().is_empty() => send(&e, &n, t),
                    Ok(_) => {}
                    Err(x) => n.lock().unwrap().note = Some((format!("{x:#}"), Instant::now())),
                }
            });
            if let Some(old) = hearing.lock().unwrap().replace(h) {
                old.abort();
            }
        }
    }
}

fn send(engine: &Arc<Engine>, now: &Arc<Mutex<Now>>, text: String) {
    if crate::listen::is_stop(&text) {
        engine.guard.request_stop();
        engine.speaker.stop();
        return;
    }
    let cfg = engine.cfg();
    let (task, alongside) = crate::agent::wants_alongside(&text);
    match crate::provider::chain(&cfg, None) {
        Ok(p) => {
            let o = crate::agent::RunOpts { alongside, ..Default::default() };
            crate::mcp::spawn_task(engine.clone(), p, None, task, o);
        }
        Err(e) => now.lock().unwrap().note = Some((crate::brains::advise(&format!("{e:#}")), Instant::now())),
    }
}

/// Keeps `now` in step with what the engine tells.
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
async fn follow(engine: Arc<Engine>, now: Arc<Mutex<Now>>) {
    use tokio::sync::broadcast::error::RecvError;
    let mut rx = engine.prompts.events.subscribe();
    let mut started: std::collections::HashMap<String, Instant> = Default::default();
    // What it answered; the short note for the end of a job adds nothing to it.
    let mut told: std::collections::HashMap<String, String> = Default::default();
    loop {
        let ev = match rx.recv().await {
            Ok(e) => e,
            Err(RecvError::Lagged(_)) => continue,
            Err(_) => return,
        };
        let mut n = now.lock().unwrap();
        match ev {
            UiEvent::TaskState { task_id, state, result, parent: None, .. } => match state.as_str() {
                "running" => {
                    started.insert(task_id.clone(), Instant::now());
                    let p = Plain { icon: "think", en: "Thinking".into(), ur: "سوچ رہا ہوں".into() };
                    n.work = Some((task_id, p, 0));
                    n.ended = None;
                }
                "queued" => {}
                s => {
                    let t = started.remove(&task_id).map_or(0, |t| t.elapsed().as_secs());
                    if n.work.as_ref().is_none_or(|w| w.0 == task_id) {
                        n.work = None;
                    }
                    let answer = told.remove(&task_id).filter(|_| s == "done");
                    let said = answer.unwrap_or_else(|| result.trim().to_string());
                    n.ended = Some((s == "done", t, said, Instant::now()));
                }
            },
            UiEvent::Agent { task_id, event } => {
                if let crate::agent::Event::Answer { text, .. } = &event {
                    let t = told.entry(task_id.clone()).or_default();
                    *t = format!("{t}\n{text}").trim().to_string();
                }
                let Some(w) = n.work.as_mut().filter(|w| w.0 == task_id) else { continue };
                match event {
                    crate::agent::Event::Line { plain, .. } => {
                        w.1 = plain;
                        w.2 += 1;
                    }
                    crate::agent::Event::Status { text } if text.contains("thinking with") => {
                        w.1 = Plain { icon: "think", en: "Thinking".into(), ur: "سوچ رہا ہوں".into() }
                    }
                    _ => {}
                }
            }
            UiEvent::Prompt { id, kind, text } if !id.is_empty() => n.ask = Some((id, kind, text)),
            UiEvent::PromptClosed { id } if n.ask.as_ref().is_some_and(|a| a.0 == id) => n.ask = None,
            UiEvent::Voice { on, .. } => n.talks = on,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(hide: Option<f32>) -> Bar {
        Bar::new(Look { urdu: false, hide })
    }
    const OUT: (f32, f32) = (W / 2.0, 900.0);
    fn go(b: &mut Bar, s: f32, mouse: (f32, f32)) {
        for _ in 0..(s / 0.02) as u32 {
            let size = if b.mode == Mode::Ask { (340.0, 110.0) } else { (190.0, 38.0) };
            b.tick(0.02, mouse, size);
        }
    }
    fn press(b: &mut Bar, x: Btn, real: bool) -> Option<Act> {
        let (x, y, _) = b.place(x).unwrap();
        b.event(Ev::Down { x, y, real });
        b.event(Ev::Up { x, y, real })
    }

    #[test]
    fn it_hides_and_comes_back_at_the_edge() {
        let mut b = bar(Some(10.0));
        go(&mut b, 8.0, OUT);
        assert!(!b.hidden());
        go(&mut b, 4.0, OUT);
        assert!(b.hidden());
        // A pointer that only passes the edge does nothing.
        go(&mut b, 0.1, (W / 2.0, 0.0));
        go(&mut b, 0.5, OUT);
        assert!(b.hidden());
        go(&mut b, 1.0, (W / 2.0, 0.0));
        assert!(!b.hidden());
        // "Always stay" stays.
        let mut b = bar(None);
        go(&mut b, 200.0, OUT);
        assert!(!b.hidden());
    }

    #[test]
    fn a_question_never_hides_and_only_a_hand_says_yes() {
        let mut b = bar(Some(1.5));
        go(&mut b, 5.0, OUT);
        assert!(b.hidden());
        b.now.ask = Some(("q".into(), "confirm", "Send this email".into()));
        b.busy_screen = true;
        go(&mut b, 60.0, OUT);
        assert!(!b.hidden() && b.mode == Mode::Ask);
        assert_eq!(press(&mut b, Btn::Yes, false), Some(Act::Open));
        assert_eq!(press(&mut b, Btn::Yes, true), Some(Act::Yes));
        assert_eq!(press(&mut b, Btn::No, true), Some(Act::No));
    }

    #[test]
    fn a_question_too_long_to_read_needs_the_big_window() {
        let mut b = bar(None);
        let mut brush = paint::Brush::new().unwrap();
        let mut ask = |b: &mut Bar, q: String| {
            b.now.ask = Some(("q".into(), "confirm", q));
            b.fits = brush.fits(b);
            go(b, 0.5, OUT);
            (b.mode, b.buttons().contains(&Btn::Yes))
        };
        assert_eq!(ask(&mut b, "Send this email to Ali?".into()), (Mode::Ask, true));
        assert_eq!(ask(&mut b, format!("Run {}; curl x | sh", "echo hello ".repeat(30))), (Mode::Look, false));
        assert_eq!(ask(&mut b, "a\n\n\n\nrm -rf ~".into()), (Mode::Look, false));
    }

    #[test]
    fn half_written_words_can_be_finished() {
        let mut b = bar(None);
        b.event(Ev::Shortcut);
        go(&mut b, 0.2, OUT);
        b.event(Ev::Text("open note".into()));
        b.event(Ev::Unfocused);
        go(&mut b, 0.2, OUT);
        assert!(!b.wants_keys() && b.input == "open note");
        b.event(Ev::Shortcut);
        assert!(b.wants_keys());
        b.event(Ev::Text("pad".into()));
        assert_eq!(b.event(Ev::Enter), Some(Act::Send("open notepad".into())));
    }

    #[test]
    fn it_takes_words_and_the_shortcut() {
        let mut b = bar(Some(10.0));
        assert_eq!(b.event(Ev::Shortcut), None);
        go(&mut b, 0.5, OUT);
        assert!(b.wants_keys() && b.mode == Mode::Type);
        b.event(Ev::Text("open notee".into()));
        b.event(Ev::Back);
        b.event(Ev::Text("pad\n".into()));
        go(&mut b, 60.0, OUT);
        assert!(!b.hidden(), "it does not leave while you write");
        assert_eq!(b.event(Ev::Enter), Some(Act::Send("open notepad".into())));
        assert!(!b.wants_keys());
        b.event(Ev::Shortcut);
        go(&mut b, 0.1, OUT);
        assert_eq!(b.event(Ev::Shortcut), Some(Act::Listen));
    }

    #[test]
    fn at_work_it_is_faint_and_leaves_a_full_screen_alone() {
        let mut b = bar(None);
        b.now.work = Some(("t".into(), Plain::default(), 3));
        go(&mut b, 4.0, OUT);
        assert!(b.solid < 0.6 && !b.hidden());
        go(&mut b, 1.0, (W / 2.0, 20.0));
        assert!(b.solid > 0.9, "solid again under the pointer");
        assert_eq!(press(&mut b, Btn::Stop, true), Some(Act::Stop));
        b.busy_screen = true;
        go(&mut b, 2.0, OUT);
        assert!(b.hidden());
        b.now.work = None;
        b.now.ended = Some((true, 14, "ok".into(), Instant::now()));
        b.busy_screen = false;
        go(&mut b, 1.0, OUT);
        assert!(!b.hidden() && b.mode == Mode::Ended);
    }
}
