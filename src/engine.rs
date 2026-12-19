//! The engine every front end shares: the CLI, the MCP server and the HTTP API
//! all observe and act through here, so they all get the same safety gate.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use serde::Serialize;

use crate::browser::Browser;
use crate::command::{Btn, Cmd, ScrollDir, Target};
use crate::config::{Config, CoordSpace};
use crate::desk::{split_chord, DeskHandle, Element};
use crate::frame::{self, Signature};
use crate::guard::{Guard, Interrupt};
use crate::prompt::PromptHub;
use crate::safety::{self, Autonomy, Confirmer, Mode, Risk};
use crate::timing::Log;
use crate::tools;
use crate::voice::Speaker;

/// One look at the screen, as the model sees it.
#[derive(Serialize)]
pub struct Observation {
    pub id: u64,
    pub phys_w: u32,
    pub phys_h: u32,
    pub origin: (i32, i32),
    /// Physical pixels per model pixel.
    pub scale: f32,
    pub model_w: u32,
    pub model_h: u32,
    #[serde(skip)]
    pub jpeg: Vec<u8>,
    pub elements: Vec<Element>,
    #[serde(skip)]
    pub sig: Signature,
    pub change_from_prev: f32,
    pub capture_ms: u64,
    pub elements_ms: u64,
    pub encode_ms: u64,
}

#[derive(Debug, Clone, Copy)]
pub struct ObserveOpts {
    pub elements: bool,
    pub marks: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Done,
    Skipped,
    Pointed,
    Denied,
    Failed,
    Interrupted,
}

#[derive(Debug, Clone, Serialize)]
pub struct ActOutcome {
    pub line: String,
    pub status: Status,
    pub message: String,
    pub risk: Risk,
    /// Share of the screen that changed, 0 to 1.
    pub change: f32,
    pub exec_ms: u64,
    pub settle_ms: u64,
    /// What a shell, file or browser command returned, for the model to read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TaskRecord {
    pub id: String,
    pub task: String,
    pub state: String,
    pub result: String,
    pub steps: u32,
    pub log: Vec<String>,
    pub started_ms: u64,
    pub ended_ms: Option<u64>,
}

pub struct Engine {
    cfg: RwLock<Config>,
    pub desk: DeskHandle,
    pub guard: Arc<Guard>,
    pub speaker: Speaker,
    pub log: Log,
    pub prompts: Arc<PromptHub>,
    browser: tokio::sync::Mutex<Option<Browser>>,
    last: Mutex<Option<Arc<Observation>>>,
    pub tasks: Mutex<HashMap<String, TaskRecord>>,
    seq: AtomicU64,
}

impl Engine {
    pub fn new(cfg: Config, desk: DeskHandle, confirmer: Confirmer, log: Log) -> Arc<Self> {
        let guard = Guard::new();
        if desk.backend != "fake" {
            guard.watch(desk.inject.clone());
        }
        let speaker = Speaker::new(&cfg.tts);
        Arc::new(Self {
            cfg: RwLock::new(cfg),
            desk,
            guard,
            speaker,
            log,
            prompts: Arc::new(PromptHub::new(confirmer)),
            browser: tokio::sync::Mutex::new(None),
            last: Mutex::new(None),
            tasks: Mutex::new(HashMap::new()),
            seq: AtomicU64::new(0),
        })
    }

    pub fn cfg(&self) -> Config {
        self.cfg.read().unwrap().clone()
    }

    pub fn set_mode(&self, mode: Mode) {
        self.cfg.write().unwrap().mode = mode;
    }

    /// Changes settings while running, from the web app.
    pub fn update_cfg(&self, f: impl FnOnce(&mut Config)) {
        f(&mut self.cfg.write().unwrap());
    }

    pub fn set_autonomy(&self, a: Autonomy) {
        self.cfg.write().unwrap().autonomy = a;
    }

    pub fn last_observation(&self) -> Option<Arc<Observation>> {
        self.last.lock().unwrap().clone()
    }

    pub async fn observe(&self, opts: ObserveOpts) -> Result<Arc<Observation>> {
        let cfg = self.cfg();
        let max_el = cfg.max_elements;
        let want_el = opts.elements;
        let (cap, elements, capture_ms, elements_ms) = self
            .desk
            .run(move |d| {
                let t = Instant::now();
                let cap = d.capture()?;
                let capture_ms = t.elapsed().as_millis() as u64;
                let t = Instant::now();
                let els = if want_el { d.elements(max_el).unwrap_or_default() } else { Vec::new() };
                Ok((cap, els, capture_ms, t.elapsed().as_millis() as u64))
            })
            .await?;
        let id = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        let prev_sig = self.last_observation().map(|o| o.sig.clone());
        let (max_w, q, marks) = (cfg.max_width, cfg.jpeg_quality, opts.marks && cfg.marks);
        let obs = tokio::task::spawn_blocking(move || -> Result<Observation> {
            let t = Instant::now();
            let sig = Signature::of(&cap.img);
            let (mut small, scale) = frame::downscale(&cap.img, max_w);
            if marks && !elements.is_empty() {
                crate::marks::draw(&mut small, &elements, cap.origin, scale);
            }
            let jpeg = frame::to_jpeg(&small, q)?;
            let change_from_prev = prev_sig.map(|p| p.change(&sig)).unwrap_or(1.0);
            Ok(Observation {
                id,
                phys_w: cap.img.width(),
                phys_h: cap.img.height(),
                origin: cap.origin,
                scale,
                model_w: small.width(),
                model_h: small.height(),
                jpeg,
                elements,
                sig,
                change_from_prev,
                capture_ms,
                elements_ms,
                encode_ms: t.elapsed().as_millis() as u64,
            })
        })
        .await??;
        let obs = Arc::new(obs);
        *self.last.lock().unwrap() = Some(obs.clone());
        Ok(obs)
    }

    async fn signature(&self) -> Result<Signature> {
        let cap = self.desk.run(|d| d.capture()).await?;
        tokio::task::spawn_blocking(move || Signature::of(&cap.img)).await.map_err(|e| anyhow!("{e}"))
    }

    /// Waits until the screen changed and stopped changing, or the timeout.
    /// Returns the share of the screen that changed.
    async fn settle(&self, before: &Signature, timeout_ms: u64, expect_change: bool) -> (f32, u64) {
        let t0 = Instant::now();
        let mut last: Option<Signature> = None;
        let mut changed = 0.0f32;
        loop {
            tokio::time::sleep(Duration::from_millis(35)).await;
            let Ok(sig) = self.signature().await else { break };
            changed = before.change(&sig);
            let stable = last.as_ref().map(|l| l == &sig).unwrap_or(false);
            let elapsed = t0.elapsed().as_millis() as u64;
            // Changed and steady: go on. Nothing changed after a short grace: go on too;
            // the next screenshot shows any late change and `wait` covers slow apps.
            if stable && (changed > 0.0 || !expect_change || elapsed > (timeout_ms / 3).min(180)) {
                break;
            }
            if elapsed > timeout_ms {
                break;
            }
            last = Some(sig);
        }
        (changed, t0.elapsed().as_millis() as u64)
    }

    /// Maps a target to physical screen pixels.
    pub fn resolve(&self, obs: &Observation, t: &Target, cursor: (i32, i32)) -> Result<(i32, i32)> {
        match t {
            Target::Here => Ok(cursor),
            Target::Element { id } => obs
                .elements
                .iter()
                .find(|e| e.id == *id)
                .map(|e| e.center())
                .ok_or_else(|| anyhow!("no control #{id} on the last screenshot")),
            Target::Point { x, y } => {
                let (mx, my) = match self.cfg().coords {
                    CoordSpace::Pixels => (*x, *y),
                    CoordSpace::Norm1000 => (x / 1000.0 * obs.model_w as f32, y / 1000.0 * obs.model_h as f32),
                };
                if mx < 0.0 || my < 0.0 || mx > obs.model_w as f32 + 1.0 || my > obs.model_h as f32 + 1.0 {
                    bail!("point {x},{y} is outside the {}x{} screenshot", obs.model_w, obs.model_h);
                }
                Ok((obs.origin.0 + (mx * obs.scale).round() as i32, obs.origin.1 + (my * obs.scale).round() as i32))
            }
        }
    }

    /// The name of what a command targets: the accessible name, or the model's label.
    pub fn label_of(&self, obs: Option<&Observation>, cmd: &Cmd) -> Option<String> {
        let by_target = |t: &Target| match (t, obs) {
            (Target::Element { id }, Some(o)) => o.elements.iter().find(|e| e.id == *id).map(|e| e.name.clone()),
            (Target::Point { .. }, Some(o)) => {
                // A point inside a listed control borrows its name.
                let (px, py) = self.resolve(o, t, (0, 0)).ok()?;
                o.elements
                    .iter()
                    .filter(|e| px >= e.x && px < e.x + e.w && py >= e.y && py < e.y + e.h)
                    .min_by_key(|e| e.w * e.h)
                    .map(|e| e.name.clone())
            }
            _ => None,
        };
        match cmd {
            Cmd::Click { target, label, .. } => {
                let a = by_target(target);
                match (a, label) {
                    (Some(a), Some(l)) => Some(format!("{a} {l}")),
                    (a, l) => a.or_else(|| l.clone()),
                }
            }
            Cmd::Drag { from, .. } => by_target(from),
            Cmd::Type { .. } => {
                // Typing goes to the focused control; the last clicked one is the best guess.
                None
            }
            _ => None,
        }
    }

    fn interrupted(&self) -> Option<ActOutcome> {
        self.guard.check().map(|i| {
            let msg = match i {
                Interrupt::Stop => "stopped by the user",
                Interrupt::Takeover => "paused: the user moved the mouse or typed",
            };
            ActOutcome {
                line: String::new(),
                status: Status::Interrupted,
                message: msg.into(),
                risk: Risk::Safe,
                change: 0.0,
                exec_ms: 0,
                settle_ms: 0,
                output: None,
            }
        })
    }

    /// Runs one command through mode, safety and confirmation.
    /// `focused_label` names the control typing will go to, when known.
    pub async fn execute(&self, cmd: &Cmd, focused_label: Option<&str>, speak: bool) -> ActOutcome {
        let line = cmd.to_string();
        let out = |status, message: String, risk: Risk| ActOutcome {
            line: line.clone(),
            status,
            message,
            risk,
            change: 0.0,
            exec_ms: 0,
            settle_ms: 0,
            output: None,
        };
        if let Some(mut o) = self.interrupted() {
            o.line = line;
            return o;
        }
        let cfg = self.cfg();
        match cmd {
            Cmd::Say { text } | Cmd::Answer { text } => {
                if speak || cfg.speak {
                    if let Err(e) = self.speaker.say(text).await {
                        return out(Status::Failed, format!("could not speak: {e}"), Risk::Safe);
                    }
                }
                return out(Status::Done, text.clone(), Risk::Safe);
            }
            Cmd::Wait { ms } => {
                let t = Instant::now();
                while t.elapsed() < Duration::from_millis(*ms) {
                    if let Some(mut o) = self.interrupted() {
                        o.line = line;
                        return o;
                    }
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
                return out(Status::Done, format!("waited {ms} ms"), Risk::Safe);
            }
            Cmd::Done { summary } => return out(Status::Done, summary.clone(), Risk::Safe),
            Cmd::Ask { question } => return out(Status::Done, question.clone(), Risk::Safe),
            _ => {}
        }
        if cmd.is_tool() {
            return self.execute_tool(cmd, &cfg).await;
        }

        let obs = match self.last_observation() {
            Some(o) => o,
            None => match self.observe(ObserveOpts { elements: true, marks: false }).await {
                Ok(o) => o,
                Err(e) => return out(Status::Failed, format!("could not see the screen: {e}"), Risk::Safe),
            },
        };
        let mut label = self.label_of(Some(&obs), cmd);
        if label.is_none() {
            if let Cmd::Type { .. } = cmd {
                label = focused_label.map(String::from);
            }
        }
        let risk = safety::assess(cmd, label.as_deref());

        let cursor = self.desk.run(|d| d.cursor()).await.unwrap_or((0, 0));
        let resolve = |t: &Target| self.resolve(&obs, t, cursor);
        let point_of = |c: &Cmd| -> Result<Option<(i32, i32)>> {
            Ok(match c {
                Cmd::Click { target, .. } | Cmd::Move { target } => Some(resolve(target)?),
                Cmd::Drag { from, .. } => Some(resolve(from)?),
                Cmd::Scroll { at: Some(t), .. } => Some(resolve(t)?),
                _ => None,
            })
        };
        let point = match point_of(cmd) {
            Ok(p) => p,
            Err(e) => return out(Status::Failed, e.to_string(), risk),
        };

        match cfg.mode {
            Mode::DryRun => {
                return out(
                    Status::Skipped,
                    format!(
                        "dry run: would {line}{}",
                        point.map(|(x, y)| format!(" at screen {x},{y}")).unwrap_or_default()
                    ),
                    risk,
                )
            }
            Mode::Guide => {
                if let Some((x, y)) = point {
                    let r = self.desk.input(move |d| d.move_to(x, y)).await;
                    return match r {
                        Ok(()) => out(Status::Pointed, format!("pointed at {x},{y}"), risk),
                        Err(e) => out(Status::Failed, e.to_string(), risk),
                    };
                }
                return out(Status::Skipped, format!("guide mode: would {line}"), risk);
            }
            Mode::Drive => {}
        }

        if safety::needs_confirm(cmd, &risk, cfg.autonomy) {
            let reason = match &risk {
                Risk::Risky(r) | Risk::Critical(r) => format!(" ({r})"),
                Risk::Safe => String::new(),
            };
            let summary = format!("{line}{reason}");
            let _pause = self.guard.suspend();
            let ok = self.prompts.confirm(&summary).await;
            if !ok {
                return out(Status::Denied, "the user did not allow this action".into(), risk);
            }
        }

        let before = obs.sig.clone();
        let t = Instant::now();
        let c = cmd.clone();
        let res: Result<()> = match c {
            Cmd::Click { button, count, .. } => {
                let (x, y) = point.unwrap_or(cursor);
                self.desk
                    .input(move |d| {
                        d.move_to(x, y)?;
                        std::thread::sleep(Duration::from_millis(18));
                        d.click(button, count)
                    })
                    .await
            }
            Cmd::Move { .. } => {
                let (x, y) = point.unwrap_or(cursor);
                self.desk.input(move |d| d.move_to(x, y)).await
            }
            Cmd::Drag { to, .. } => {
                let (x0, y0) = point.unwrap_or(cursor);
                match resolve(&to) {
                    Err(e) => Err(e),
                    Ok((x1, y1)) => {
                        self.desk
                            .input(move |d| {
                                d.move_to(x0, y0)?;
                                d.button(Btn::Left, true)?;
                                for i in 1..=12 {
                                    let f = i as f32 / 12.0;
                                    d.move_to(x0 + ((x1 - x0) as f32 * f) as i32, y0 + ((y1 - y0) as f32 * f) as i32)?;
                                    std::thread::sleep(Duration::from_millis(12));
                                }
                                d.button(Btn::Left, false)
                            })
                            .await
                    }
                }
            }
            Cmd::Type { text, enter } => {
                self.desk
                    .input(move |d| {
                        d.type_text(&text)?;
                        if enter {
                            d.chord(&["enter".to_string()])?;
                        }
                        Ok(())
                    })
                    .await
            }
            Cmd::Press { chord } => {
                let keys = split_chord(&chord.replace("mod", crate::command::platform_mod()));
                self.desk.input(move |d| d.chord(&keys)).await
            }
            Cmd::Scroll { dir, amount, .. } => {
                let p = point;
                let (dx, dy) = match dir {
                    ScrollDir::Up => (0, -amount),
                    ScrollDir::Down => (0, amount),
                    ScrollDir::Left => (-amount, 0),
                    ScrollDir::Right => (amount, 0),
                };
                self.desk
                    .input(move |d| {
                        if let Some((x, y)) = p {
                            d.move_to(x, y)?;
                        }
                        d.scroll(dx, dy)
                    })
                    .await
            }
            Cmd::Open { target } => self.desk.input(move |d| d.open(&target)).await,
            Cmd::TypeSecret { label, enter } => {
                let field = focused_label.map(|f| format!(" into {f:?}")).unwrap_or_default();
                let secret = {
                    let _pause = self.guard.suspend();
                    self.prompts.secret(&format!("{label}{field}")).await
                };
                match secret {
                    None => return out(Status::Denied, format!("the user did not give the {label}"), risk),
                    Some(sec) => {
                        let mut text = sec.expose().to_string();
                        let r = self
                            .desk
                            .input(move |d| {
                                let r = d.type_text(&text);
                                // Wipe our copy before it is freed.
                                unsafe { text.as_bytes_mut().iter_mut().for_each(|b| *b = 0) };
                                r?;
                                if enter {
                                    d.chord(&["enter".to_string()])?;
                                }
                                Ok(())
                            })
                            .await;
                        r.map(|_| ())
                    }
                }
            }
            _ => Ok(()),
        };
        let exec_ms = t.elapsed().as_millis() as u64;
        if let Err(e) = res {
            return ActOutcome {
                line,
                status: Status::Failed,
                message: e.to_string(),
                risk,
                change: 0.0,
                exec_ms,
                settle_ms: 0,
                output: None,
            };
        }
        let expect = !matches!(cmd, Cmd::Move { .. });
        let timeout = if matches!(cmd, Cmd::Open { .. }) { cfg.settle_timeout_ms * 3 } else { cfg.settle_timeout_ms };
        let (change, settle_ms) = if expect { self.settle(&before, timeout, true).await } else { (0.0, 0) };
        let message = if !expect {
            "pointer moved".to_string()
        } else if change == 0.0 {
            "the screen did not change".to_string()
        } else {
            format!("{:.0}% of the screen changed", (change * 100.0).max(1.0))
        };
        ActOutcome { line, status: Status::Done, message, risk, change, exec_ms, settle_ms, output: None }
    }

    async fn with_browser<R>(&self, cfg: &Config, f: impl AsyncFnOnce(&mut Browser) -> Result<R>) -> Result<R> {
        let mut guard = self.browser.lock().await;
        if guard.is_none() {
            // Headless runs get their own profile so they never lock the visible one.
            let profile = Config::data_dir().join(if cfg.browser_headless {
                "browser-profile-headless"
            } else {
                "browser-profile"
            });
            *guard = Some(Browser::new(cfg.browser_port, cfg.browser_headless, cfg.browser_path.clone(), profile));
        }
        f(guard.as_mut().unwrap()).await
    }

    /// Shell, files and browser: their output goes back to the model.
    async fn execute_tool(&self, cmd: &Cmd, cfg: &Config) -> ActOutcome {
        let line = cmd.to_string();
        let t0 = Instant::now();
        let base = cfg.workdir();
        let path = |p: &str| tools::resolve(&base, p);
        let mk = |status, message: String, risk: Risk, output: Option<String>, t0: Instant| ActOutcome {
            line: line.clone(),
            status,
            message,
            risk,
            change: 0.0,
            exec_ms: t0.elapsed().as_millis() as u64,
            settle_ms: 0,
            output,
        };
        let read_only = matches!(cmd, Cmd::ReadFile { .. } | Cmd::ListDir { .. } | Cmd::BrowserRead);

        // Browser targets are located first, so the safety check sees what will be clicked.
        let mut located = None;
        let mut label: Option<String> = None;
        if let Cmd::BrowserClick { target } | Cmd::BrowserType { target, .. } = cmd {
            let t = target.clone();
            match self.with_browser(cfg, async move |b| b.locate(&t).await).await {
                Ok(l) => {
                    label = Some(l.desc.clone());
                    located = Some(l);
                }
                Err(e) => return mk(Status::Failed, e.to_string(), Risk::Safe, None, t0),
            }
        }
        if let Cmd::WriteFile { path: p, .. } = cmd {
            if path(p).exists() {
                label = Some("exists".into());
            }
        }
        let risk = safety::assess(cmd, label.as_deref());
        if !read_only {
            match cfg.mode {
                Mode::DryRun => return mk(Status::Skipped, format!("dry run: would {line}"), risk, None, t0),
                Mode::Guide => return mk(Status::Skipped, format!("guide mode: would {line}"), risk, None, t0),
                Mode::Drive => {}
            }
            if safety::needs_confirm(cmd, &risk, cfg.autonomy) {
                let reason = match &risk {
                    Risk::Risky(r) | Risk::Critical(r) => r.clone(),
                    Risk::Safe => line.clone(),
                };
                let _pause = self.guard.suspend();
                if !self.prompts.confirm(&reason).await {
                    return mk(Status::Denied, "the user did not allow this action".into(), risk, None, t0);
                }
            }
        }
        let res: Result<String> = match cmd.clone() {
            Cmd::Shell { command } => tools::shell(&command, &base, cfg.shell_timeout_s).await,
            Cmd::WriteFile { path: p, content } => tools::write_file(&path(&p), &content),
            Cmd::ReadFile { path: p } => tools::read_file(&path(&p)),
            Cmd::ListDir { path: p } => tools::list_dir(&path(&p)),
            Cmd::MakeDir { path: p } => tools::make_dir(&path(&p)),
            Cmd::Delete { path: p } => tools::trash(&path(&p)),
            Cmd::MoveFile { from, to } => tools::move_path(&path(&from), &path(&to)),
            Cmd::BrowserOpen { url } => self.with_browser(cfg, async move |b| b.open(&url).await).await,
            Cmd::BrowserRead => self.with_browser(cfg, async move |b| b.read(5000).await).await,
            Cmd::BrowserBack => self.with_browser(cfg, async move |b| b.back().await).await,
            Cmd::BrowserClick { .. } => {
                let at = located.clone().unwrap();
                self.with_browser(cfg, async move |b| b.click(&at).await).await
            }
            Cmd::BrowserType { text, enter, .. } => {
                let at = located.clone().unwrap();
                self.with_browser(cfg, async move |b| b.type_into(&at, &text, enter).await).await
            }
            _ => Err(anyhow!("not a tool command")),
        };
        match res {
            Ok(text) => {
                // Long results go to the model as output; the timeline shows the first line.
                let first = text.lines().next().unwrap_or("").to_string();
                let multi = text.contains('\n');
                mk(Status::Done, first, risk, multi.then_some(text), t0)
            }
            Err(e) => mk(Status::Failed, format!("{e:#}"), risk, None, t0),
        }
    }

    pub fn record_task(&self, rec: TaskRecord) {
        self.tasks.lock().unwrap().insert(rec.id.clone(), rec);
    }

    pub fn update_task(&self, id: &str, f: impl FnOnce(&mut TaskRecord)) {
        if let Some(r) = self.tasks.lock().unwrap().get_mut(id) {
            f(r);
        }
    }

    pub fn task(&self, id: &str) -> Option<TaskRecord> {
        self.tasks.lock().unwrap().get(id).cloned()
    }
}
