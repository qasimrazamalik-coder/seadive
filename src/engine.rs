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
use crate::unlock::{self, Verdict};
use crate::vault::{self, Binding, Entry, Kind, Vault};
use crate::voice::Speaker;
use zeroize::Zeroizing;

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
    /// Where on the screen it clicked, as shares of its width and height, for the app's live picture.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<(f32, f32)>,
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
    /// Runs in its own hidden browser, next to the task on the screen.
    pub alongside: bool,
    /// The split job this is a part of.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// A job split between workers; it uses no lane itself.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub job: bool,
}

tokio::task_local! {
    /// How the model that wrote the running command gives positions. Without one
    /// (MCP and API clients) they are pixels of the screenshot.
    pub static COORDS: CoordSpace;
}

/// Hidden browsers for tasks that run side by side.
struct Lanes {
    free: Mutex<Vec<usize>>,
    freed: tokio::sync::Notify,
    engines: Mutex<HashMap<usize, Arc<Engine>>>,
}

pub const MAX_LANES: usize = 4;
pub const HIDDEN_PROFILE: &str = "browser-profile-headless";

/// A lane in use; it is free again when this is dropped.
pub struct Lane {
    pub engine: Arc<Engine>,
    slot: usize,
    lanes: Arc<Lanes>,
}

impl Drop for Lane {
    fn drop(&mut self) {
        self.lanes.free.lock().unwrap().push(self.slot);
        self.lanes.freed.notify_waiters();
    }
}

pub struct Engine {
    cfg: RwLock<Config>,
    pub desk: DeskHandle,
    pub guard: Arc<Guard>,
    pub speaker: Arc<Speaker>,
    pub log: Arc<Log>,
    pub prompts: Arc<PromptHub>,
    browser: tokio::sync::Mutex<Option<Browser>>,
    vault: Arc<tokio::sync::Mutex<Option<Vault>>>,
    pub audit: Arc<crate::audit::Audit>,
    memory: Arc<tokio::sync::Mutex<Option<crate::memory::Memory>>>,
    /// Frames of the task being recorded, when `record_tasks` is on.
    pub filming: Mutex<Option<Vec<Vec<u8>>>>,
    last: Mutex<Option<Arc<Observation>>>,
    pub tasks: Arc<Mutex<HashMap<String, TaskRecord>>>,
    /// Which engine runs which task, for stopping one and for its picture in the app.
    running: Arc<Mutex<HashMap<String, Arc<Engine>>>>,
    lanes: Arc<Lanes>,
    pub teacher: Arc<crate::teach::Teacher>,
    pub new_version: Mutex<Option<String>>,
    seq: AtomicU64,
    /// One task at a time has the mouse; the others wait here in order.
    pub turn: tokio::sync::Mutex<()>,
}

impl Engine {
    pub fn new(cfg: Config, desk: DeskHandle, confirmer: Confirmer, log: Log) -> Arc<Self> {
        let guard = Guard::new();
        if desk.backend != "fake" {
            guard.watch(desk.inject.clone());
            guard.watch_file(Guard::stop_file());
        }
        let speaker = Arc::new(Speaker::new(crate::voice::Style::of(&cfg)));
        // The simulated app keeps no log unless a folder is given (tests, demos).
        let audit = match (&cfg.audit_dir, cfg.audit && desk.backend != "fake") {
            (Some(d), _) if cfg.audit => crate::audit::Audit::open(d.clone()),
            (None, true) => crate::audit::Audit::open(crate::audit::Audit::default_dir()),
            _ => crate::audit::Audit::none(),
        };
        let prompts = Arc::new(PromptHub::new(confirmer).with_guard(guard.clone()));
        let events = prompts.events.clone();
        speaker.on_levels(Arc::new(move |on, levels| {
            let _ = events.send(crate::prompt::UiEvent::Voice { on, levels });
        }));
        Arc::new(Self {
            audit: Arc::new(audit),
            memory: Default::default(),
            filming: Mutex::new(None),
            cfg: RwLock::new(cfg),
            desk,
            guard,
            speaker,
            log: Arc::new(log),
            prompts,
            browser: tokio::sync::Mutex::new(None),
            vault: Default::default(),
            last: Mutex::new(None),
            tasks: Default::default(),
            running: Default::default(),
            lanes: Arc::new(Lanes {
                free: Mutex::new((1..=MAX_LANES).rev().collect()),
                freed: tokio::sync::Notify::new(),
                engines: Default::default(),
            }),
            teacher: Default::default(),
            new_version: Mutex::new(None),
            seq: AtomicU64::new(0),
            turn: tokio::sync::Mutex::new(()),
        })
    }

    pub fn cfg(&self) -> Config {
        self.cfg.read().unwrap().clone()
    }

    /// Waits for a free lane and gives its engine: the same vault, memory, questions
    /// and voice, but a hidden browser of its own and never your mouse or screen.
    pub async fn lane(self: &Arc<Self>) -> Lane {
        loop {
            let freed = self.lanes.freed.notified();
            if self.lane_free() {
                if let Some(slot) = self.lanes.free.lock().unwrap().pop() {
                    return Lane { engine: self.lane_engine(slot), slot, lanes: self.lanes.clone() };
                }
            }
            tokio::select! {
                _ = freed => {}
                _ = tokio::time::sleep(Duration::from_millis(300)) => {}
            }
        }
    }

    /// Whether a task that starts now has to wait for a hidden browser.
    pub fn lanes_full(&self) -> bool {
        let t = self.tasks.lock().unwrap();
        let n =
            t.values().filter(|r| r.alongside && !r.job && matches!(r.state.as_str(), "running" | "queued")).count();
        n >= self.cfg().parallel.clamp(1, MAX_LANES)
    }

    fn lane_free(&self) -> bool {
        let used = MAX_LANES - self.lanes.free.lock().unwrap().len();
        used < self.cfg().parallel.clamp(1, MAX_LANES)
    }

    fn lane_engine(self: &Arc<Self>, slot: usize) -> Arc<Self> {
        let mut cfg = self.cfg();
        cfg.background = true;
        cfg.record_tasks = false;
        let mut all = self.lanes.engines.lock().unwrap();
        if let Some(e) = all.get(&slot) {
            *e.cfg.write().unwrap() = cfg;
            return e.clone();
        }
        let e = Arc::new(Self {
            cfg: RwLock::new(cfg),
            desk: self.desk.clone(),
            guard: Guard::child(self.guard.clone()),
            speaker: self.speaker.clone(),
            log: self.log.clone(),
            prompts: self.prompts.clone(),
            browser: tokio::sync::Mutex::new(None),
            vault: self.vault.clone(),
            audit: self.audit.clone(),
            memory: self.memory.clone(),
            filming: Mutex::new(None),
            last: Mutex::new(None),
            tasks: self.tasks.clone(),
            running: self.running.clone(),
            lanes: self.lanes.clone(),
            teacher: self.teacher.clone(),
            new_version: Mutex::new(None),
            seq: AtomicU64::new(0),
            turn: tokio::sync::Mutex::new(()),
        });
        all.insert(slot, e.clone());
        e
    }

    /// Opens a window for signing in to a site, for all background tasks at once.
    pub async fn sign_in(&self, url: &str) -> Result<()> {
        let cfg = self.cfg();
        let url = url.trim();
        let full = if url.contains("://") { url.to_string() } else { format!("https://{url}") };
        if url.is_empty() || !(full.starts_with("https://") || full.starts_with("http://")) {
            bail!("write the website's address, such as mail.google.com");
        }
        let profile = Config::data_dir().join(HIDDEN_PROFILE);
        crate::browser::sign_in(
            cfg.browser_port + u16::from((1..u16::MAX).contains(&cfg.browser_port)),
            cfg.browser_path,
            profile,
            &full,
        )
        .await
    }

    /// Closes the hidden browser, if this engine opened one. A visible one stays for the person.
    pub async fn close(&self) {
        let mut b = self.browser.lock().await;
        if b.as_ref().is_some_and(|b| b.is_headless()) {
            if let Some(mut b) = b.take() {
                b.leave().await;
            }
        }
    }

    pub fn set_running(self: &Arc<Self>, id: &str, on: bool) {
        let mut r = self.running.lock().unwrap();
        if on {
            r.insert(id.into(), self.clone());
        } else {
            r.remove(id);
        }
    }

    /// The engine that runs this task.
    pub fn runs(&self, id: &str) -> Option<Arc<Self>> {
        self.running.lock().unwrap().get(id).cloned()
    }

    /// Stops one task; the others carry on.
    pub fn stop_task(&self, id: &str) -> bool {
        if let Some(e) = self.runs(id) {
            e.guard.halt();
            return true;
        }
        let mut found = false;
        self.update_task(id, |r| {
            if r.job && r.state == "running" {
                r.state = "stopping".into();
                found = true;
            } else if r.ended_ms.is_none() && !r.job {
                // Not in the list of running ones: it still waits for its turn or a free browser.
                r.state = "stopped".into();
                found = true;
            }
        });
        found
    }

    /// Whether a task on the screen runs or waits for its turn.
    pub fn busy(&self) -> bool {
        self.tasks.lock().unwrap().values().any(|r| !r.alongside && matches!(r.state.as_str(), "running" | "queued"))
    }

    pub fn set_mode(&self, mode: Mode) {
        self.cfg.write().unwrap().mode = mode;
    }

    /// Changes settings while running, from the web app.
    pub fn update_cfg(&self, f: impl FnOnce(&mut Config)) {
        f(&mut self.cfg.write().unwrap());
        self.speaker.set_style(crate::voice::Style::of(&self.cfg()));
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
        let (cap, elements, capture_ms, elements_ms) = if cfg.background {
            // Background mode sees SeaDive's hidden browser, not your screen.
            let t = Instant::now();
            let bytes = self.with_browser(&cfg, async move |b| b.screenshot().await).await?;
            let img = image::load_from_memory(&bytes)?.to_rgba8();
            (crate::desk::Capture { img, origin: (0, 0) }, Vec::new(), t.elapsed().as_millis() as u64, 0)
        } else {
            self.desk
                .run(move |d| {
                    let t = Instant::now();
                    let cap = d.capture()?;
                    let capture_ms = t.elapsed().as_millis() as u64;
                    let t = Instant::now();
                    let els = if want_el { d.elements(max_el).unwrap_or_default() } else { Vec::new() };
                    Ok((cap, els, capture_ms, t.elapsed().as_millis() as u64))
                })
                .await?
        };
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
        if let Some(frames) = self.filming.lock().unwrap().as_mut() {
            if frames.len() < 600 {
                frames.push(obs.jpeg.clone());
            }
        }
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
                let space = match self.cfg().coords {
                    CoordSpace::Auto => COORDS.try_with(|c| *c).unwrap_or(CoordSpace::Pixels),
                    c => c,
                };
                let (mx, my) = match space {
                    CoordSpace::Pixels | CoordSpace::Auto => (*x, *y),
                    CoordSpace::Norm1000 => (x / 1000.0 * obs.model_w as f32, y / 1000.0 * obs.model_h as f32),
                };
                if mx < 0.0 || my < 0.0 || mx > obs.model_w as f32 + 1.0 || my > obs.model_h as f32 + 1.0 {
                    bail!("point {x},{y} is outside the {}x{} screenshot", obs.model_w, obs.model_h);
                }
                Ok((obs.origin.0 + (mx * obs.scale).round() as i32, obs.origin.1 + (my * obs.scale).round() as i32))
            }
        }
    }

    /// A click by position that carries a label: when exactly one control on the
    /// screen has that name and the point misses it, the control is meant.
    fn snap(&self, obs: &Observation, cmd: &Cmd) -> Option<Cmd> {
        let Cmd::Click { target: t @ Target::Point { .. }, label: Some(l), button, count } = cmd else { return None };
        let norm = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
        let want = norm(l);
        if want.is_empty() {
            return None;
        }
        let mut same = obs.elements.iter().filter(|e| e.enabled && norm(&e.name) == want);
        let (hit, other) = (same.next()?, same.next());
        if other.is_some() {
            return None;
        }
        if let Ok((x, y)) = self.resolve(obs, t, (0, 0)) {
            if x >= hit.x && x < hit.x + hit.w && y >= hit.y && y < hit.y + hit.h {
                return None;
            }
        }
        Some(Cmd::Click {
            target: Target::Element { id: hit.id },
            label: Some(l.clone()),
            button: *button,
            count: *count,
        })
    }

    /// A sharp close-up around a spot, `w` x `h` physical pixels at twice the size,
    /// with the screen position of its corner.
    pub async fn closeup(&self, at: (i32, i32), w: u32, h: u32) -> Result<(Vec<u8>, (i32, i32))> {
        let cap = self.desk.run(|d| d.capture()).await?;
        let q = self.cfg().jpeg_quality;
        tokio::task::spawn_blocking(move || {
            let (iw, ih) = cap.img.dimensions();
            let (w, h) = (w.min(iw), h.min(ih));
            let x = (at.0 - cap.origin.0 - w as i32 / 2).clamp(0, (iw - w) as i32) as u32;
            let y = (at.1 - cap.origin.1 - h as i32 / 2).clamp(0, (ih - h) as i32) as u32;
            let cut = image::imageops::crop_imm(&cap.img, x, y, w, h).to_image();
            let big = image::imageops::resize(&cut, w * 2, h * 2, image::imageops::FilterType::Triangle);
            Ok((frame::to_jpeg(&big, q)?, (cap.origin.0 + x as i32, cap.origin.1 + y as i32)))
        })
        .await?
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
                at: None,
            }
        })
    }

    /// Runs one command through mode, safety and confirmation.
    /// `focused_label` names the control typing will go to, when known.
    pub async fn execute(&self, cmd: &Cmd, focused_label: Option<&str>, speak: bool) -> ActOutcome {
        let o = self.execute_inner(cmd, focused_label, speak).await;
        if !matches!(cmd, Cmd::Wait { .. }) {
            self.audit.record(
                "action",
                serde_json::json!({
                    "line": crate::privacy::redact(&o.line),
                    "status": format!("{:?}", o.status).to_lowercase(),
                    "risk": o.risk,
                    "message": crate::privacy::redact(&o.message.chars().take(400).collect::<String>()),
                    "autonomy": format!("{:?}", self.cfg().autonomy).to_lowercase(),
                }),
            );
        }
        o
    }

    async fn execute_inner(&self, cmd: &Cmd, focused_label: Option<&str>, speak: bool) -> ActOutcome {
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
            at: None,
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
            Cmd::Note { text } => return out(Status::Done, format!("noted: {text}"), Risk::Safe),
            Cmd::Ask { question } => return out(Status::Done, question.clone(), Risk::Safe),
            _ => {}
        }
        if cmd.is_tool() {
            return self.execute_tool(cmd, &cfg).await;
        }
        if cmd.is_vault() {
            return self.execute_vault(cmd, &cfg, focused_label).await;
        }
        if cfg.background && cmd.is_input() {
            return out(
                Status::Denied,
                "background mode: the mouse and keyboard belong to the user; use browser_, file, shell and sign-in commands".into(),
                Risk::Safe,
            );
        }

        let obs = match self.last_observation() {
            Some(o) => o,
            None => match self.observe(ObserveOpts { elements: true, marks: false }).await {
                Ok(o) => o,
                Err(e) => return out(Status::Failed, format!("could not see the screen: {e}"), Risk::Safe),
            },
        };
        let snapped = self.snap(&obs, cmd);
        let cmd = snapped.as_ref().unwrap_or(cmd);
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
            let ok = match risk {
                Risk::Critical(_) => self.prompts.confirm_here(&summary).await,
                _ => self.prompts.confirm(&summary).await,
            };
            if !ok {
                return out(Status::Denied, "the user did not allow this action".into(), risk);
            }
        }

        // Show where it is about to act; gone before the action itself.
        if cfg.overlay && matches!(self.desk.backend, "x11" | "windows") {
            if let (Some((x, y)), Cmd::Click { .. } | Cmd::Drag { .. }) = (point, cmd) {
                let what = label
                    .clone()
                    .map(|l| format!("{} {l}", line.split_whitespace().next().unwrap_or("")))
                    .unwrap_or_else(|| line.clone());
                let overlay_ms = cfg.overlay_ms;
                let _ = tokio::task::spawn_blocking(move || crate::overlay::flash(x, y, &what, overlay_ms)).await;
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
                at: None,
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
        let at = point.map(|(x, y)| {
            ((x - obs.origin.0) as f32 / obs.phys_w as f32, (y - obs.origin.1) as f32 / obs.phys_h as f32)
        });
        ActOutcome { line, status: Status::Done, message, risk, change, exec_ms, settle_ms, output: None, at }
    }

    async fn with_browser<R>(&self, cfg: &Config, f: impl AsyncFnOnce(&mut Browser) -> Result<R>) -> Result<R> {
        let mut guard = self.browser.lock().await;
        if guard.is_none() {
            // Headless runs get their own profile so they never lock the visible one.
            // All hidden work shares one browser, so signing in once is enough for every
            // background task. Each engine keeps to its own tabs there.
            let hidden = cfg.browser_headless || cfg.background;
            let profile = Config::data_dir().join(if hidden { HIDDEN_PROFILE } else { "browser-profile" });
            *guard = Some(Browser::new(
                cfg.browser_port + u16::from(hidden && (1..u16::MAX).contains(&cfg.browser_port)),
                hidden,
                cfg.browser_path.clone(),
                profile,
            ));
        }
        let b = guard.as_mut().unwrap();
        // A pop-up question is judged like a button with the same words.
        let autonomy = cfg.autonomy;
        b.set_dialog_rule(Arc::new(move |text: &str| {
            let click = Cmd::BrowserClick { target: text.to_string() };
            !safety::needs_confirm(&click, &safety::assess(&click, Some(text)), autonomy)
        }));
        f(b).await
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
            at: None,
        };
        let read_only = matches!(
            cmd,
            Cmd::ReadFile { .. }
                | Cmd::ListDir { .. }
                | Cmd::BrowserRead { .. }
                | Cmd::BrowserFind { .. }
                | Cmd::BrowserTabs
                | Cmd::BrowserWait { .. }
                | Cmd::ReadText { .. }
                | Cmd::ClipboardGet
                | Cmd::Windows
        ) || matches!(cmd, Cmd::Google { what, .. } if !matches!(what.as_str(), "gmail_draft" | "calendar_add"));
        // SeaDive's own vault, keys and settings are not the model's business.
        let own = match cmd {
            Cmd::Shell { command } => crate::privacy::command_touches_own(command, cfg),
            Cmd::ReadFile { path: p } | Cmd::ListDir { path: p } | Cmd::MakeDir { path: p } => {
                crate::privacy::is_own(&path(p), cfg, false)
            }
            Cmd::BrowserUpload { path: p, .. } => crate::privacy::is_own(&path(p), cfg, false),
            Cmd::WriteFile { path: p, .. } => crate::privacy::is_own(&path(p), cfg, false),
            Cmd::Delete { path: p } => crate::privacy::is_own(&path(p), cfg, true),
            Cmd::MoveFile { from, to } => {
                crate::privacy::is_own(&path(from), cfg, true) || crate::privacy::is_own(&path(to), cfg, false)
            }
            Cmd::BrowserOpen { url } => {
                crate::privacy::url_file(url).is_some_and(|p| crate::privacy::is_own(&p, cfg, false))
            }
            _ => false,
        };
        if own {
            return mk(
                Status::Denied,
                "SeaDive's own vault, keys, settings and logs are off limits to the model; use type_secret, type_otp and seadive schedule / memory"
                    .into(),
                Risk::Safe,
                None,
                t0,
            );
        }
        if cfg.background && matches!(cmd, Cmd::Window { .. }) {
            return mk(Status::Denied, "background mode leaves the user's windows alone".into(), Risk::Safe, None, t0);
        }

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
                let ok = match risk {
                    Risk::Critical(_) => self.prompts.confirm_here(&reason).await,
                    _ => self.prompts.confirm(&reason).await,
                };
                if !ok {
                    return mk(Status::Denied, "the user did not allow this action".into(), risk, None, t0);
                }
            }
        }
        // Keep what is there now, so the change can be undone.
        let task = crate::undo::TASK.try_with(|t| t.clone()).unwrap_or_else(|_| "direct".into());
        let keep = match cmd {
            Cmd::WriteFile { path: p, .. } => {
                let p = path(p);
                let mut v = p.parent().map(crate::undo::new_folders).unwrap_or_default();
                v.push(crate::undo::before_write(&task, &p));
                v
            }
            Cmd::Delete { path: p } if path(p).symlink_metadata().is_ok() => {
                vec![crate::undo::before_delete(&task, &path(p))]
            }
            Cmd::MoveFile { from, to } => {
                let to = path(to);
                let mut v = to.parent().map(crate::undo::new_folders).unwrap_or_default();
                v.push(crate::undo::Change::Move { from: path(from), to });
                v
            }
            Cmd::MakeDir { path: p } => crate::undo::new_folders(&path(p)),
            Cmd::Shell { .. } => vec![crate::undo::Change::Lost { what: "what the shell commands changed".into() }],
            _ => Vec::new(),
        };
        let res: Result<String> =
            match cmd.clone() {
                Cmd::Shell { command } => {
                    // The folder with the vault, the keys and the settings is not there for it.
                    let own = if cfg.locked_space { crate::privacy::hidden_paths(cfg) } else { Vec::new() };
                    tools::shell(&command, &base, &own, cfg.shell_timeout_s).await
                }
                Cmd::WriteFile { path: p, content } => tools::write_file(&path(&p), &content),
                Cmd::ReadFile { path: p } => tools::read_file(&path(&p)),
                Cmd::ListDir { path: p } => tools::list_dir(&path(&p)),
                Cmd::MakeDir { path: p } => tools::make_dir(&path(&p)),
                Cmd::Delete { path: p } => tools::trash(&path(&p)),
                Cmd::MoveFile { from, to } => tools::move_path(&path(&from), &path(&to)),
                Cmd::Google { what, args } => crate::google::run(&what, &args).await,
                Cmd::BrowserOpen { url } => self.with_browser(cfg, async move |b| b.open(&url).await).await,
                Cmd::BrowserRead { part } => self.with_browser(cfg, async move |b| b.read(part, 5000).await).await,
                Cmd::BrowserFind { text } => self.with_browser(cfg, async move |b| b.search(&text).await).await,
                Cmd::BrowserBack => self.with_browser(cfg, async move |b| b.back().await).await,
                Cmd::BrowserSelect { target, option } => {
                    self.with_browser(cfg, async move |b| b.select(&target, &option).await).await
                }
                Cmd::BrowserUpload { target, path: p } => {
                    let p = path(&p);
                    self.with_browser(cfg, async move |b| b.upload(&target, &p).await).await
                }
                Cmd::BrowserScroll { dir, amount } => {
                    let (dx, dy) = match dir {
                        ScrollDir::Up => (0, -amount),
                        ScrollDir::Down => (0, amount),
                        ScrollDir::Left => (-amount, 0),
                        ScrollDir::Right => (amount, 0),
                    };
                    self.with_browser(cfg, async move |b| b.scroll(dx, dy).await).await
                }
                Cmd::BrowserPress { key } => self.with_browser(cfg, async move |b| b.press(&key).await).await,
                Cmd::BrowserWait { text } => self.with_browser(cfg, async move |b| b.wait_for(&text, 20).await).await,
                Cmd::BrowserTabs => self.with_browser(cfg, async move |b| b.tabs().await).await,
                Cmd::BrowserTab { which } => self.with_browser(cfg, async move |b| b.tab(&which).await).await,
                Cmd::Windows => self.desk.run(|d| d.windows()).await.map(|w| {
                    if w.is_empty() {
                        "no open windows".to_string()
                    } else {
                        format!("{} open windows, front first:\n{}", w.len(), w.join("\n"))
                    }
                }),
                Cmd::Window { action, title } => {
                    let r = self.desk.input(move |d| d.window(action, &title)).await;
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    r.map(|t| format!("{} {t:?}", action.name()))
                }
                Cmd::BrowserClick { .. } => {
                    let at = located.clone().unwrap();
                    self.with_browser(cfg, async move |b| b.click(&at).await).await
                }
                Cmd::BrowserType { target, text, enter } => {
                    let at = located.clone().unwrap();
                    if at.desc.starts_with("select ") {
                        // Models often type into a drop-down; choosing the option is what they mean.
                        self.with_browser(cfg, async move |b| b.select(&target, &text).await).await
                    } else {
                        self.with_browser(cfg, async move |b| b.type_into(&at, &text, enter).await).await
                    }
                }
                Cmd::ReadText { region } => self.read_text(cfg, region).await,
                Cmd::ClipboardGet => tokio::task::spawn_blocking(|| {
                    arboard::Clipboard::new()
                        .and_then(|mut c| c.get_text())
                        .map(|t| {
                            if t.is_empty() {
                                "(the clipboard is empty)".to_string()
                            } else {
                                format!("clipboard:\n{t}")
                            }
                        })
                        .map_err(|e| anyhow!("clipboard: {e}"))
                })
                .await
                .unwrap_or_else(|e| Err(anyhow!("{e}"))),
                Cmd::ClipboardSet { text } => {
                    let n = text.chars().count();
                    tokio::task::spawn_blocking(move || {
                        let mut c = arboard::Clipboard::new().map_err(|e| anyhow!("clipboard: {e}"))?;
                        c.set_text(text).map_err(|e| anyhow!("clipboard: {e}"))?;
                        // On Linux the clipboard lives in this process: keep it a moment
                        // so a paste right after still finds it.
                        std::thread::spawn(move || {
                            std::thread::sleep(Duration::from_secs(30));
                            drop(c);
                        });
                        Ok::<_, anyhow::Error>(())
                    })
                    .await
                    .unwrap_or_else(|e| Err(anyhow!("{e}")))
                    .map(|_| format!("put {n} characters on the clipboard"))
                }
                _ => Err(anyhow!("not a tool command")),
            };
        let mut res = res.map(crate::privacy::hide_token);
        for k in keep {
            if res.is_ok() {
                crate::undo::did(&task, k);
            } else {
                crate::undo::forget(k);
            }
        }
        // Pop-ups of the page were answered on the way; the model should know.
        if let Some(b) = self.browser.try_lock().ok().as_mut().and_then(|g| g.as_mut()) {
            let said = b.take_dialogs();
            if let (Ok(t), false) = (&mut res, said.is_empty()) {
                t.push('\n');
                t.push_str(&said.join("\n"));
            }
        }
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

/// Where typing would go right now.
#[derive(Debug, Clone, Default)]
pub struct Place {
    /// The page address, when a field in SeaDive's browser has the focus.
    pub url: Option<String>,
    pub in_browser: bool,
    /// The focused window otherwise: its title, and its program in brackets
    /// (`Inbox - Outlook [olk.exe]`), so a web page's title is never taken for an app.
    pub window: Option<String>,
}

impl Place {
    pub fn describe(&self) -> String {
        match (&self.url, &self.window) {
            (Some(u), _) => vault::host_of(u).unwrap_or_else(|| u.clone()),
            (None, Some(w)) => format!("the window {w:?}"),
            _ => "the focused field".into(),
        }
    }
}

impl Engine {
    /// Finds out where typed text would land: a field in SeaDive's own browser
    /// (exact address) or the focused desktop window (its title).
    pub async fn place(&self) -> Place {
        {
            let mut g = self.browser.lock().await;
            if let Some(b) = g.as_mut() {
                if let Ok(f) = b.focus().await {
                    if f.editable && (b.is_headless() || f.focused) {
                        return Place { url: Some(f.url), in_browser: true, window: None };
                    }
                }
            }
        }
        let window = self
            .desk
            .run(|d| {
                let app = d.window_app();
                Ok(match (d.window_title(), app) {
                    (Some(t), Some(a)) => Some(format!("{t} [{a}]")),
                    (Some(t), None) => Some(t),
                    (None, Some(a)) => Some(format!("[{a}]")),
                    _ => None,
                })
            })
            .await
            .ok()
            .flatten();
        Place { url: None, in_browser: false, window }
    }

    async fn fill(&self, place: &Place, text: Zeroizing<String>, enter: bool) -> Result<()> {
        // Opening the vault or asking the person takes time, and the page or
        // window may have changed meanwhile. Type only where it was checked.
        let now = self.place().await;
        let host = |p: &Place| p.url.as_deref().and_then(vault::host_of);
        if now.in_browser != place.in_browser || host(&now) != host(place) || now.window != place.window {
            bail!("the focus moved to {} meanwhile, so nothing was typed; click the field again", now.describe());
        }
        if !place.in_browser && self.cfg().background {
            bail!("background mode types only into SeaDive's browser: browser_click the field first");
        }
        if place.in_browser {
            let mut g = self.browser.lock().await;
            let b = g.as_mut().ok_or_else(|| anyhow!("the browser closed"))?;
            return b.insert_focused(&text, enter).await;
        }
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

    /// Whether the vault exists and is open, without asking anyone.
    pub async fn vault_is_open(&self) -> bool {
        self.vault.lock().await.as_mut().is_some_and(|v| v.is_unlocked())
    }

    /// Opens the vault if there is one, proving it is you the hands-free way
    /// first (Windows Hello, fingerprint, your face or voice check), then by
    /// passphrase, which the web app takes typed or spoken.
    pub async fn vault_ready(&self, cfg: &Config) -> Result<bool> {
        let path = cfg.vault_path();
        if !Vault::exists(&path) {
            return Ok(false);
        }
        let mut g = self.vault.lock().await;
        if g.is_none() {
            *g = Some(Vault::load(&path)?);
        }
        let v = g.as_mut().unwrap();
        if v.is_unlocked() {
            return Ok(true);
        }
        let device = v.has_device_unlock();
        let _pause = self.guard.suspend();
        for method in &cfg.vault_unlock {
            if method == "passphrase" {
                let mut ask = "SeaDive vault passphrase (say it or type it)".to_string();
                for _ in 0..3 {
                    let Some(p) = self.prompts.secret(&ask).await else { break };
                    if v.unlock_with_passphrase(p.expose(), cfg.vault_unlock_minutes).is_ok() {
                        tracing::info!("vault opened with the passphrase");
                        self.audit.record("vault", serde_json::json!({"event": "opened", "by": "passphrase"}));
                        return Ok(true);
                    }
                    ask = "vault passphrase again: the last one did not open it".into();
                }
                continue;
            }
            if !device {
                continue;
            }
            match unlock::check(method, cfg).await {
                Verdict::Yes => {
                    v.unlock_with_device(cfg.vault_unlock_minutes)?;
                    tracing::info!("vault opened by {method}");
                    self.audit.record("vault", serde_json::json!({"event": "opened", "by": method}));
                    return Ok(true);
                }
                Verdict::No(why) => {
                    tracing::warn!("vault check {method}: {why}");
                    self.audit.record("vault", serde_json::json!({"event": "check failed", "by": method}));
                }
                Verdict::Unavailable(why) => tracing::debug!("vault check {method} unavailable: {why}"),
            }
        }
        Ok(false)
    }

    /// Names of saved entries, for the model. Never values.
    pub async fn vault_hint(&self) -> String {
        let mut g = self.vault.lock().await;
        let Some(v) = g.as_mut() else {
            return if Vault::exists(&self.cfg().vault_path()) {
                "\nVAULT: saved sign-ins exist; type_secret / type_otp use them.".into()
            } else {
                String::new()
            };
        };
        match v.list() {
            Ok(list) if !list.is_empty() => {
                let names: Vec<String> = list
                    .iter()
                    .take(60)
                    .map(|e| {
                        let kind = match e.kind {
                            Kind::Totp => "authenticator",
                            Kind::Pin => "PIN",
                            Kind::Password => "password",
                            Kind::Text => "secret",
                        };
                        format!("{} ({kind}{})", e.name, e.sites.first().map(|s| format!(", {s}")).unwrap_or_default())
                    })
                    .collect();
                format!("\nVAULT has: {}", names.join("; "))
            }
            Ok(_) => "\nVAULT: open and empty.".into(),
            Err(_) => "\nVAULT: locked; type_secret opens it.".into(),
        }
    }

    /// Picks the saved entry for `label` that may go to `place`.
    /// `Ok(None)`: nothing saved (the person is asked instead). `Err`: refused.
    async fn vault_pick(
        &self,
        cfg: &Config,
        label: &str,
        kinds: &[Kind],
        place: &Place,
    ) -> Result<Option<Entry>, String> {
        if !self.vault_ready(cfg).await.map_err(|e| e.to_string())? {
            return Ok(None);
        }
        let entry = {
            let mut g = self.vault.lock().await;
            let v = g.as_mut().ok_or("the vault closed")?;
            let mut found = None;
            for k in kinds {
                if let Some(e) = v.find(label, Some(*k)).map_err(|e| e.to_string())? {
                    found = Some(e);
                    break;
                }
            }
            if found.is_none() {
                found = v
                    .for_place(place.url.as_deref(), place.window.as_deref(), None)
                    .map_err(|e| e.to_string())?
                    .into_iter()
                    .find(|e| kinds.contains(&e.kind));
            }
            found
        };
        let Some(mut e) = entry else { return Ok(None) };
        match vault::binding(&e, place.url.as_deref(), place.window.as_deref()) {
            Binding::Match => {
                if !cfg.vault_auto_fill {
                    let _pause = self.guard.suspend();
                    if !self.prompts.confirm(&format!("Type your saved {} into {}?", e.name, place.describe())).await {
                        return Err("the user did not allow it".into());
                    }
                }
                Ok(Some(e))
            }
            Binding::Mismatch(why) => Err(format!("did not type the saved {:?}: {why}", e.name)),
            Binding::Unbound => {
                if place.window.as_deref().is_some_and(vault::is_browser_window) {
                    return Err(format!(
                        "did not type the saved {:?}: this browser window's address cannot be checked; open the site with browser_open and sign in there",
                        e.name
                    ));
                }
                if place.url.is_none() && place.window.is_none() {
                    return Err("cannot tell where the focused field is, so the saved value stays in the vault".into());
                }
                if cfg.vault_ask_unbound {
                    let _pause = self.guard.suspend();
                    let q = format!(
                        "Type your saved {} into {}? It is not tied to a site yet: yes ties it to this one.",
                        e.name,
                        place.describe()
                    );
                    if !self.prompts.confirm(&q).await {
                        return Err("the user did not allow it".into());
                    }
                }
                bind_here(&mut e, place);
                if let Some(v) = self.vault.lock().await.as_mut() {
                    v.upsert(e.clone()).map_err(|x| x.to_string())?;
                }
                Ok(Some(e))
            }
        }
    }

    async fn execute_vault(&self, cmd: &Cmd, cfg: &Config, focused_label: Option<&str>) -> ActOutcome {
        let line = cmd.to_string();
        let t0 = Instant::now();
        let mk = |status, message: String| ActOutcome {
            line: line.clone(),
            status,
            message,
            risk: Risk::Safe,
            change: 0.0,
            exec_ms: t0.elapsed().as_millis() as u64,
            settle_ms: 0,
            output: None,
            at: None,
        };
        match cfg.mode {
            Mode::DryRun => return mk(Status::Skipped, format!("dry run: would {line}")),
            Mode::Guide => return mk(Status::Skipped, format!("guide mode: would {line}")),
            Mode::Drive => {}
        }
        let place = self.place().await;
        let field = focused_label.map(|f| format!(" ({f})")).unwrap_or_default();
        let typed = |r: Result<()>, what: String| match r {
            Ok(()) => mk(Status::Done, what),
            Err(e) => mk(Status::Failed, e.to_string()),
        };
        match cmd {
            Cmd::TypeSecret { label, enter } => {
                match self.vault_pick(cfg, label, &[Kind::Password, Kind::Pin, Kind::Text], &place).await {
                    Err(why) => return mk(Status::Denied, why),
                    Ok(Some(e)) => {
                        let r = self.fill(&place, Zeroizing::new(e.secret.clone()), *enter).await;
                        return typed(r, format!("typed the saved {} into {}{field}", e.name, place.describe()));
                    }
                    Ok(None) => {}
                }
                // Nothing saved: the person types it, and may keep it for next time.
                let secret = {
                    let _pause = self.guard.suspend();
                    self.prompts.secret(&format!("{label} for {}{field}", place.describe())).await
                };
                let Some(sec) = secret else {
                    return mk(Status::Denied, format!("the user did not give the {label}"));
                };
                let value = Zeroizing::new(sec.expose().to_string());
                let r = self.fill(&place, value.clone(), *enter).await;
                let can_tie =
                    place.url.is_some() || place.window.as_deref().is_some_and(|w| !vault::is_browser_window(w));
                if r.is_ok() && self.vault_is_open().await && can_tie {
                    let _pause = self.guard.suspend();
                    let q =
                        format!("Save this {label} in your vault for {}, so next time needs no one?", place.describe());
                    if self.prompts.confirm(&q).await {
                        let kind = if label.to_lowercase().contains("pin") { Kind::Pin } else { Kind::Password };
                        let mut e = Entry {
                            name: vault_name(label, &place),
                            kind,
                            secret: value.to_string(),
                            username: None,
                            sites: vec![],
                            apps: vec![],
                        };
                        bind_here(&mut e, &place);
                        if let Some(v) = self.vault.lock().await.as_mut() {
                            let _ = v.upsert(e);
                        }
                    }
                }
                typed(r, format!("the user's {label} was typed into {}", place.describe()))
            }
            Cmd::TypeOtp { name, enter } => {
                let lname = name.to_lowercase();
                let code = if matches!(lname.as_str(), "sms" | "phone" | "text" | "message" | "email") {
                    match self.phone_code(cfg).await {
                        Ok(c) => Some((c, "the code sent to your phone".to_string())),
                        Err(e) => {
                            tracing::info!("no code from the phone: {e}");
                            None
                        }
                    }
                } else {
                    match self.vault_pick(cfg, name, &[Kind::Totp], &place).await {
                        Err(why) => return mk(Status::Denied, why),
                        Ok(Some(e)) => match vault::parse_totp(&e.secret).and_then(|s| vault::totp_now(&s)) {
                            Ok((c, _)) => Some((c, format!("the {} authenticator code", e.name))),
                            Err(err) => {
                                return mk(Status::Failed, format!("the saved key for {} is unusable: {err}", e.name))
                            }
                        },
                        Ok(None) => None,
                    }
                };
                let (code, what) = match code {
                    Some(c) => c,
                    None => {
                        let _pause = self.guard.suspend();
                        match self.prompts.secret(&format!("one-time code for {} ({name})", place.describe())).await {
                            Some(s) => (s.expose().to_string(), "the code the user gave".to_string()),
                            None => return mk(Status::Denied, format!("no one-time code for {name}")),
                        }
                    }
                };
                let r = self.fill(&place, Zeroizing::new(code), *enter).await;
                typed(r, format!("typed {what} into {}{field}", place.describe()))
            }
            Cmd::NewPassword { name, enter } => {
                match self.vault_ready(cfg).await {
                    Ok(true) => {}
                    Ok(false) if !Vault::exists(&cfg.vault_path()) => {
                        return mk(
                            Status::Failed,
                            "there is no vault yet: the user runs `seadive vault init` once".into(),
                        )
                    }
                    _ => return mk(Status::Denied, "the vault stayed locked".into()),
                }
                if place.window.as_deref().is_some_and(vault::is_browser_window) {
                    return mk(
                        Status::Failed,
                        "open the site with browser_open first: only there can SeaDive tell which site the password is for".into(),
                    );
                }
                if place.url.is_none() && place.window.is_none() {
                    return mk(
                        Status::Failed,
                        "click the password field first, so SeaDive knows which site it is for".into(),
                    );
                }
                let password = vault::generate_password(20);
                let mut e = Entry {
                    name: name.clone(),
                    kind: Kind::Password,
                    secret: password.clone(),
                    username: None,
                    sites: vec![],
                    apps: vec![],
                };
                bind_here(&mut e, &place);
                {
                    let mut g = self.vault.lock().await;
                    let v = g.as_mut().unwrap();
                    // Keep the old one until the site has taken the new one.
                    if let Ok(Some(mut old)) = v.find(name, Some(Kind::Password)) {
                        if old.name.eq_ignore_ascii_case(name) {
                            old.name = format!("{name} (previous)");
                            let _ = v.upsert(old);
                        }
                    }
                    if let Err(err) = v.upsert(e) {
                        return mk(Status::Failed, format!("could not save the new password: {err}"));
                    }
                }
                let r = self.fill(&place, Zeroizing::new(password), *enter).await;
                typed(r, format!("made a new password for {name}, saved it for {} and typed it", place.describe()))
            }
            Cmd::SaveTotp { name, key } => {
                let spec = match vault::parse_totp(key) {
                    Ok(s) => s,
                    Err(e) => return mk(Status::Failed, e.to_string()),
                };
                match self.vault_ready(cfg).await {
                    Ok(true) => {}
                    Ok(false) if !Vault::exists(&cfg.vault_path()) => {
                        return mk(
                            Status::Failed,
                            "there is no vault yet: the user runs `seadive vault init` once".into(),
                        )
                    }
                    _ => return mk(Status::Denied, "the vault stayed locked".into()),
                }
                let mut e = Entry {
                    name: name.clone(),
                    kind: Kind::Totp,
                    secret: key.trim().to_string(),
                    username: None,
                    sites: vec![],
                    apps: vec![],
                };
                // Bound to the page that showed the key, when it was SeaDive's browser.
                let page = { self.browser.lock().await.as_mut().map(|_| ()) };
                if page.is_some() {
                    if let Some(url) = self.page_url().await {
                        if let Some(h) = vault::host_of(&url) {
                            e.sites.push(h);
                        }
                    }
                }
                if e.sites.is_empty() {
                    bind_here(&mut e, &place);
                }
                let r = self.vault.lock().await.as_mut().unwrap().upsert(e);
                match r {
                    Ok(()) => mk(
                        Status::Done,
                        format!(
                            "saved the {} authenticator ({} digits); type_otp \"{name}\" types its codes",
                            name, spec.digits
                        ),
                    ),
                    Err(err) => mk(Status::Failed, err.to_string()),
                }
            }
            _ => mk(Status::Failed, "not a vault command".into()),
        }
    }

    async fn page_url(&self) -> Option<String> {
        let mut g = self.browser.lock().await;
        g.as_mut()?.focus().await.ok().map(|f| f.url)
    }

    /// The newest one-time code on the phone: waits up to a minute for one
    /// to arrive, preferring a code that was not there when it started.
    async fn phone_code(&self, cfg: &Config) -> Result<String> {
        let serial = cfg.device.strip_prefix("android:").map(String::from);
        let read = move |s: Option<String>| async move {
            // The helper app when a phone is connected with it, the cable otherwise.
            tokio::task::spawn_blocking(move || match crate::phone::saved() {
                Some(_) if s.is_none() => crate::phone::news().or_else(|_| crate::android::phone_texts(None)),
                _ => crate::android::phone_texts(s.as_deref()),
            })
            .await
            .map_err(|e| anyhow!("{e}"))?
        };
        let codes =
            |texts: Vec<String>| -> Vec<String> { texts.iter().filter_map(|t| vault::code_in_text(t)).collect() };
        let first = codes(read(serial.clone()).await?);
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(60) {
            if matches!(self.guard.check(), Some(Interrupt::Stop)) {
                bail!("stopped");
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
            let now = codes(read(serial.clone()).await?);
            if let Some(c) = now.iter().find(|c| !first.contains(c)) {
                return Ok(c.clone());
            }
            if t.elapsed() > Duration::from_secs(8) {
                if let Some(c) = first.first() {
                    return Ok(c.clone());
                }
            }
        }
        bail!("no code arrived on the phone within a minute")
    }
}

/// Ties an entry to the site of the focused page, or the focused app.
fn bind_here(e: &mut Entry, place: &Place) {
    if let Some(h) = place.url.as_deref().and_then(vault::host_of) {
        if !e.sites.contains(&h) {
            e.sites.push(h);
        }
    } else if let Some(w) = place.window.as_ref().filter(|w| !vault::is_browser_window(w)) {
        let w = w.rsplit_once(" [").map(|(t, _)| t).unwrap_or(w);
        // The app name is the last part of most titles: "Inbox - Outlook".
        let app = w.rsplit(['-', '\u{2014}', '|']).next().unwrap_or(w).trim().to_string();
        if !app.is_empty() && !e.apps.contains(&app) {
            e.apps.push(app);
        }
    }
}

fn vault_name(label: &str, place: &Place) -> String {
    let words: Vec<&str> = label
        .split_whitespace()
        .filter(|w| {
            !matches!(w.to_lowercase().as_str(), "password" | "pin" | "passcode" | "the" | "my" | "your" | "for")
        })
        .collect();
    if !words.is_empty() {
        return words.join(" ").to_lowercase();
    }
    place.url.as_deref().and_then(vault::host_of).unwrap_or_else(|| place.describe())
}

impl Engine {
    async fn with_memory<R>(&self, f: impl FnOnce(&mut crate::memory::Memory) -> R) -> Option<R> {
        let cfg = self.cfg();
        // The simulated app leaves your real memory alone.
        if !cfg.memory || (self.desk.backend == "fake" && cfg.memory_dir.is_none()) {
            return None;
        }
        let mut g = self.memory.lock().await;
        if g.is_none() {
            *g = crate::memory::Memory::load(&cfg.memory_dir()).map_err(|e| tracing::warn!("memory: {e}")).ok();
        }
        g.as_mut().map(f)
    }

    /// Notes and an earlier recipe that fit this task, for the planner.
    pub async fn memory_context(&self, task: &str) -> String {
        let k = self.cfg().memory_notes;
        self.with_memory(|m| m.context_for(task, k)).await.unwrap_or_default()
    }

    pub async fn known(&self, task: &str) -> Option<Vec<crate::skills::Step>> {
        self.with_memory(|m| m.known(task)).await.flatten()
    }

    pub async fn distrust(&self, task: &str) {
        self.with_memory(|m| m.distrust(task)).await;
    }

    pub async fn about_app(&self, window: &str) -> String {
        let app = crate::teach::stable(window).to_string();
        self.with_memory(|m| m.about_app(&app)).await.unwrap_or_default()
    }

    /// Learns what a press in an app did, from the window before and after it.
    pub async fn saw(&self, before: &str, control: &str, worked: bool) {
        let control = crate::privacy::redact(control);
        if before.is_empty() || control.trim().is_empty() || control.contains("[") {
            return;
        }
        let after = self.desk.run(|d| Ok(d.window_title())).await.ok().flatten().unwrap_or_default();
        let opens = if after != before && !after.starts_with("SeaDive") { after } else { String::new() };
        let app = crate::teach::stable(before).to_string();
        self.with_memory(|m| m.saw(&app, &control, &opens, worked)).await;
    }

    /// Remembers the commands that finished a task, and syncs when set up.
    pub async fn learn(&self, task: &str, steps: Vec<String>, again: Vec<crate::skills::Step>) {
        let clean: Vec<String> = steps.iter().map(|s| crate::privacy::redact(s)).collect();
        // Something private is not kept, and then it cannot be repeated either.
        let again = if clean == steps { again } else { vec![] };
        let steps = clean;
        let saved = self
            .with_memory(|m| {
                m.learn(task, steps, again);
                m.save().map(|_| m.dir().to_path_buf())
            })
            .await;
        if let (Some(Ok(dir)), Some(repo)) = (saved, self.cfg().memory_github) {
            tokio::task::spawn_blocking(move || {
                if let Err(e) = crate::memory::sync_github(&dir, Some(&repo)) {
                    tracing::warn!("memory sync: {e}");
                }
            });
        }
    }

    /// Forgets the loaded memory so the next task reads it fresh (after a CLI import).
    pub async fn reload_memory(&self) {
        *self.memory.lock().await = None;
    }
}

impl Engine {
    /// Reads the text of the screen (or a region in model coordinates) with OCR.
    async fn read_text(&self, cfg: &Config, region: Option<(i32, i32, i32, i32)>) -> Result<String> {
        let img = if cfg.background {
            let bytes = self.with_browser(cfg, async move |b| b.screenshot().await).await?;
            image::load_from_memory(&bytes)?.to_rgba8()
        } else {
            let cap = self.desk.run(|d| d.capture()).await?;
            let mut img = cap.img;
            let obs = match (region, self.last_observation()) {
                (Some(_), None) => self.observe(ObserveOpts { elements: false, marks: false }).await.ok(),
                (_, o) => o,
            };
            if let (Some((x, y, w, h)), Some(obs)) = (region, obs) {
                let a = self.resolve(&obs, &Target::Point { x: x as f32, y: y as f32 }, (0, 0))?;
                let b = self.resolve(&obs, &Target::Point { x: (x + w) as f32, y: (y + h) as f32 }, (0, 0))?;
                let (ox, oy) = cap.origin;
                let (x0, y0) = ((a.0 - ox).max(0) as u32, (a.1 - oy).max(0) as u32);
                let (x1, y1) =
                    (((b.0 - ox).max(0) as u32).min(img.width()), ((b.1 - oy).max(0) as u32).min(img.height()));
                if x1 <= x0 + 4 || y1 <= y0 + 4 {
                    bail!("that region is empty");
                }
                img = image::imageops::crop_imm(&img, x0, y0, x1 - x0, y1 - y0).to_image();
            }
            img
        };
        let langs = cfg.ocr_languages.clone();
        let text = crate::ocr::read(&img, &langs).await?;
        Ok(if text.is_empty() { "no text found there".into() } else { format!("text on the screen:\n{text}") })
    }
}
