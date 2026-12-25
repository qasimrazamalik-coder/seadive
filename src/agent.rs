//! The loop: look, let the model write commands, run each line as soon as it
//! is complete, check what changed, repeat until the task is done and verified.
//!
//! It does not give up on its own: models are retried and then swapped for
//! the next fallback, there is no step limit unless you set one, and when you
//! touch the mouse it waits for you to finish and carries on. Only Escape
//! twice, Ctrl+C, the Stop button or the `stop` tool end a task early.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::sync::mpsc;

use crate::command::{self, Cmd, Target};
use crate::config::CoordSpace;
use crate::decider::Decider;
use crate::engine::{ActOutcome, Engine, ObserveOpts, Status};
use crate::guard::Interrupt;
use crate::prompts;
use crate::provider::{Kind, Provider, Request, Usage};
use crate::timing::{ActionClocks, StepClocks};
use crate::voice;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Status {
        text: String,
    },
    Line {
        text: String,
        /// The same for people.
        #[serde(flatten)]
        plain: crate::plain::Plain,
    },
    Action {
        outcome: ActOutcome,
    },
    /// `tone` is the feeling to read it with, when the model gave one.
    Answer {
        text: String,
        tone: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Done,
    NeedsInput,
    Stopped,
    Paused,
    Failed,
    OutOfSteps,
}

#[derive(Debug, Clone, Serialize)]
pub struct Outcome {
    pub state: State,
    pub summary: String,
    pub steps: u32,
    pub answers: Vec<String>,
    pub ms: u64,
}

#[derive(Debug, Clone, Default)]
pub struct RunOpts {
    pub speak: bool,
    pub max_steps: Option<u32>,
    /// Run in a hidden browser next to the task on the screen.
    pub alongside: bool,
    /// The app reads the replies out loud itself, so they are written for the ear.
    pub read_aloud: bool,
    /// The split job this is a part of.
    pub parent: Option<String>,
    /// Steps the person showed, repeated without any AI as far as they go.
    pub replay: Option<Vec<crate::skills::Step>>,
    /// The skill those steps belong to; it learns when a button has moved.
    pub skill: Option<String>,
    /// Show the plan and wait for the person before starting.
    pub plan: bool,
}

struct TaskScope<'a>(&'a Engine);
impl Drop for TaskScope<'_> {
    fn drop(&mut self) {
        self.0.guard.end_task();
    }
}

fn emit(tx: &mpsc::UnboundedSender<Event>, e: Event) {
    let _ = tx.send(e);
}

/// One history line for the model. Tool output rides along, clipped.
fn history_line(o: &ActOutcome) -> String {
    let mut s = format!("{} -> {:?}: {}", o.line, o.status, o.message);
    if let Some(out) = &o.output {
        s.push('\n');
        s.push_str(&crate::tools::clip(out, 3500));
    }
    s
}

/// Waits while the person uses the computer. `false` when they stopped the task instead.
async fn wait_for_idle(engine: &Engine, idle_ms: u64, tx: &mpsc::UnboundedSender<Event>) -> bool {
    emit(
        tx,
        Event::Status {
            text: format!(
                "paused while you use the computer; continuing {:.1} s after you stop",
                idle_ms as f64 / 1000.0
            ),
        },
    );
    loop {
        if matches!(engine.guard.check(), Some(Interrupt::Stop)) {
            return false;
        }
        if engine.guard.user_idle_ms() >= idle_ms {
            engine.guard.clear_takeover();
            emit(tx, Event::Status { text: "continuing".into() });
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

enum Turn {
    /// The model's reply ran; carry on.
    Next,
    /// No model answered; look again and retry the same step.
    Retry,
    /// Stop the loop with this outcome.
    End(Outcome),
}

#[allow(clippy::too_many_arguments)]
pub async fn run(
    engine: &Arc<Engine>,
    planners: &[Provider],
    decider: Option<&Decider>,
    task: &str,
    opts: RunOpts,
    task_id: &str,
    tx: &mpsc::UnboundedSender<Event>,
) -> Outcome {
    let mut done_lines = Vec::new();
    // The same as steps for next time; none any more once one of them cannot be repeated.
    let mut taught = Some(Vec::new());
    if engine.cfg().record_tasks {
        *engine.filming.lock().unwrap() = Some(Vec::new());
    }
    crate::film::start(task_id, task);
    // The parts of a split job are undone together.
    let job = opts.parent.clone().unwrap_or_else(|| task_id.to_string());
    let inner = run_inner(engine, planners, decider, task, opts, task_id, tx, &mut done_lines, &mut taught);
    let inner = crate::undo::TASK.scope(job, Box::pin(inner));
    let out = crate::guard::CURRENT.scope(engine.guard.clone(), inner).await;
    engine.audit.record(
        "task",
        serde_json::json!({"id": task_id, "task": task, "state": format!("{:?}", out.state).to_lowercase(), "summary": out.summary, "steps": out.steps, "ms": out.ms}),
    );
    let frames = engine.filming.lock().unwrap().take();
    if let Some(frames) = frames.filter(|f| f.len() > 1) {
        let name = format!("{}-{}", chrono::Local::now().format("%Y%m%d-%H%M%S"), task_id);
        match tokio::task::spawn_blocking(move || crate::record::task_video(&frames, &name)).await {
            Ok(Ok(p)) => emit(tx, Event::Status { text: format!("task video: {}", p.display()) }),
            Ok(Err(e)) => tracing::warn!("task video: {e}"),
            Err(e) => tracing::warn!("task video: {e}"),
        }
    }
    // A task the model finished teaches the next similar one.
    if out.state == State::Done && out.steps > 0 && !done_lines.is_empty() {
        engine.learn(task, done_lines, taught.unwrap_or_default()).await;
    }
    out
}

#[allow(clippy::too_many_arguments)]
async fn run_inner(
    engine: &Arc<Engine>,
    planners: &[Provider],
    decider: Option<&Decider>,
    task: &str,
    opts: RunOpts,
    task_id: &str,
    tx: &mpsc::UnboundedSender<Event>,
    done_lines: &mut Vec<String>,
    taught: &mut Option<Vec<crate::skills::Step>>,
) -> Outcome {
    let t_task = Instant::now();
    let cfg = engine.cfg();
    let speak = opts.speak || cfg.speak || voice::wants_voice(task);
    let limit = opts.max_steps.unwrap_or(cfg.max_steps);
    let max_steps = if limit == 0 { u32::MAX } else { limit };
    engine.guard.begin_task();
    let _scope = TaskScope(engine);
    let mut answers = Vec::new();
    let finish = |state, summary: String, steps, answers: Vec<String>| Outcome {
        state,
        summary,
        steps,
        answers,
        ms: t_task.elapsed().as_millis() as u64,
    };

    // Instant commands: no model, no screenshot sent anywhere.
    if let Some(cmds) = command::instant(task) {
        emit(tx, Event::Status { text: "instant command, no model needed".into() });
        for c in &cmds {
            emit(tx, Event::Line { text: c.to_string(), plain: crate::plain::step(c, None) });
            let o = engine.execute(c, None, speak).await;
            let st = o.status;
            emit(tx, Event::Action { outcome: o.clone() });
            match st {
                Status::Interrupted => return finish(State::Stopped, o.message, 0, answers),
                Status::Denied | Status::Failed => return finish(State::Failed, o.message, 0, answers),
                _ => {}
            }
        }
        return finish(
            State::Done,
            format!("ran {}", cmds.iter().map(|c| c.to_string()).collect::<Vec<_>>().join("; ")),
            0,
            answers,
        );
    }
    let mut history: Vec<String> = Vec::new();
    if let Some(steps) = &opts.replay {
        emit(tx, Event::Status { text: format!("repeating the {} steps you showed, no AI needed", steps.len()) });
        let mut fixed = Vec::new();
        let (n, why) = crate::teach::replay(engine, steps, planners, &mut fixed, tx).await;
        let Some(why) = why else {
            // Only a job that went through to the end proves that the new button was the right one.
            if let Some(id) = opts.skill.as_ref().filter(|_| !fixed.is_empty()) {
                if crate::skills::repair(id, &fixed).is_ok() {
                    let now: Vec<String> = fixed.iter().map(|f| f.1.in_words()).collect();
                    let text = format!("did all {n} steps; learned what changed: {}", now.join("; "));
                    return finish(State::Done, text, 0, answers);
                }
            }
            return finish(State::Done, format!("did all {n} steps the way you showed"), 0, answers);
        };
        if engine.guard.is_stopped() {
            return finish(State::Stopped, "stopped by you".into(), 0, answers);
        }
        if !planners.iter().any(|p| p.ready()) {
            return finish(State::Failed, format!("did {n} of {} steps, then: {why}", steps.len()), 0, answers);
        }
        emit(tx, Event::Status { text: format!("step {} did not work ({why}); the AI takes over", n + 1) });
        history.push(format!("steps 1 to {n} of the list are done; step {} failed: {why}. Go on from there", n + 1));
    }
    // It did exactly this before: the same steps again, and the AI only looks at the result.
    let same = opts.replay.is_none()
        && !opts.plan
        && cfg.repeat_known
        && !cfg.background
        && !opts.alongside
        && cfg.mode == crate::safety::Mode::Drive;
    let known = if same { engine.known(task).await } else { None };
    if let Some(steps) = known {
        emit(tx, Event::Status { text: format!("I did this before: repeating {} steps", steps.len()) });
        // A changed button is the AI's job here, so none is asked to look for it.
        let (n, why) = crate::teach::replay(engine, &steps, &[], &mut Vec::new(), tx).await;
        if engine.guard.is_stopped() {
            return finish(State::Stopped, "stopped by you".into(), 0, answers);
        }
        let did = steps[..n].iter().map(|s| s.in_words()).collect::<Vec<_>>().join("; ");
        match why {
            None => {
                history.push(format!("all steps that finished this task last time were just repeated: {did}. Look at the screen: when the task is finished, write done; otherwise go on"));
                done_lines.extend(steps.iter().map(|s| s.in_words()));
                *taught = Some(steps);
            }
            Some(why) => {
                engine.distrust(task).await;
                emit(tx, Event::Status { text: format!("step {} is different today ({why}); the AI goes on", n + 1) });
                history.push(format!("already done: {did}. The next step failed: {why}. Go on from there"));
                *taught = None;
            }
        }
    }
    // A local model that cannot fit would only slow the computer down.
    let mut fitting = Vec::new();
    let mut why = String::from("no AI is set up. Press ✨ and choose one");
    for p in planners {
        match crate::brains::no_room(p).await {
            Some(w) => {
                emit(tx, Event::Status { text: w.clone() });
                why = w;
            }
            None => fitting.push(p.clone()),
        }
    }
    let planners = &fitting[..];
    if planners.is_empty() {
        return finish(State::Failed, why, 0, answers);
    }

    let memory_ctx = engine.memory_context(task).await;
    let mut recent: Vec<(String, f32)> = Vec::new();
    let mut empty_turns = 0;
    let mut verify_refusals = 0;
    let mut focused_label: Option<String> = None;
    let mut current = 0usize;
    let mut step = 0u32;
    let mut notes: Vec<String> = Vec::new();
    let mut outage: Option<Instant> = None;
    // The stronger model for hard moments, and for how many steps it stays.
    let mut strong = cfg.strong.as_deref().and_then(|s| crate::provider::tuned(&cfg, s).ok()).filter(|p| p.ready());
    let mut strong_left = 0u32;
    // A cheaper model for steps that only work with text.
    let mut cheap = cfg.cheap.as_deref().and_then(|s| crate::provider::tuned(&cfg, s).ok()).filter(|p| p.ready());
    for (key, s) in [("strong", &cfg.strong), ("cheap", &cfg.cheap)] {
        if let Some(Err(e)) = s.as_deref().map(|s| crate::provider::tuned(&cfg, s)) {
            emit(tx, Event::Status { text: format!("the setting {key} is not used: {e}") });
        }
    }
    let mut text_only = false;
    let mut screen_used = false;
    let mut stuck = 0u32;
    let mut limited = false;

    if (opts.plan || cfg.plan_first && engine.prompts.has_ui() && !opts.alongside && opts.parent.is_none())
        && opts.replay.is_none()
    {
        match make_plan(&cfg, planners, task).await {
            Ok(plan) => {
                let _pause = engine.guard.suspend();
                match engine.prompts.plan(&plan).await {
                    Some((p, agreed)) => {
                        emit(tx, Event::Status { text: format!("the plan:\n{p}") });
                        let whose = if agreed {
                            "the user approved this plan"
                        } else {
                            "this plan was made before the start; nobody has looked at it"
                        };
                        notes.push(format!(
                            "{whose}; follow it, and say so when a step cannot be done:\n{}",
                            crate::tools::clip(&p, 2000)
                        ));
                    }
                    None => return finish(State::Stopped, "you did not start the plan".into(), 0, answers),
                }
            }
            Err(e) => emit(tx, Event::Status { text: format!("no plan ({e:#}); starting without one") }),
        }
    }

    while step < max_steps {
        match engine.guard.check() {
            Some(Interrupt::Stop) => return finish(State::Stopped, "stopped by you".into(), step, answers),
            Some(Interrupt::Takeover) if cfg.resume_after_idle_ms == 0 => {
                return finish(State::Paused, "interrupted by you".into(), step, answers)
            }
            Some(Interrupt::Takeover) if !wait_for_idle(engine, cfg.resume_after_idle_ms, tx).await => {
                return finish(State::Stopped, "stopped by you".into(), step, answers)
            }
            _ => {}
        }
        // The last command read a file, a page or some output: the next step needs that
        // text, not another picture of the same screen. In the background not even a look.
        let picture = !(cfg.skip_pictures && text_only && !screen_used && stuck == 0);
        let old = engine.last_observation().filter(|_| !picture && cfg.background && step > 0);
        let looked = u64::from(old.is_none());
        let obs = match old {
            Some(o) => Ok(o),
            None => engine.observe(ObserveOpts { elements: true, marks: true }).await,
        };
        let obs = match obs {
            Ok(o) => o,
            Err(e) => return finish(State::Failed, format!("could not see the screen: {e}"), step, answers),
        };
        if looked == 1 {
            crate::film::look(task_id, &obs.jpeg);
        }
        let mut clocks = StepClocks {
            task_id: task_id.to_string(),
            step,
            capture_ms: obs.capture_ms * looked,
            elements_ms: obs.elements_ms * looked,
            encode_ms: obs.encode_ms * looked,
            ..Default::default()
        };
        let window = match obs.elements.is_empty() || cfg.background {
            true => String::new(),
            false => engine.desk.run(|d| Ok(d.window_title())).await.ok().flatten().unwrap_or_default(),
        };
        let extra = engine.vault_hint().await + &memory_ctx + &engine.about_app(&window).await;
        if stuck >= 3 && strong_left == 0 {
            if let Some(s) = &strong {
                strong_left = 4;
                emit(tx, Event::Status { text: format!("stuck: {} takes over for a few steps", s.id()) });
            }
            stuck = 0;
        }
        // A model that hit its limit comes back when the limit is over.
        if limited {
            current = planners.iter().position(|p| !p.resting()).unwrap_or(current);
        }
        emit(
            tx,
            Event::Status {
                text: format!(
                    "step {}: thinking with {} ({} controls on screen)",
                    step + 1,
                    if strong_left > 0 { strong.as_ref().unwrap_or(&planners[current]) } else { &planners[current] }
                        .model,
                    obs.elements.len()
                ),
            },
        );

        // Try the current model, retry it, then fall back down the list.
        let mut attempt = 0u32;
        // Each model gets one go per step, so two broken ones cannot pass it back and forth.
        let mut tried = vec![current];
        let turn = loop {
            let helper = match strong.clone().filter(|_| strong_left > 0) {
                Some(s) => Some(s),
                None => cheap.clone().filter(|c| !picture && !c.resting()),
            };
            let p = helper.as_ref().unwrap_or(&planners[current]);
            // Each model gets the rules in the way it gives positions.
            let coords = if cfg.coords == CoordSpace::Auto { p.coords() } else { cfg.coords };
            let mut system = prompts::system(
                &cfg,
                coords,
                obs.model_w,
                obs.model_h,
                !obs.elements.is_empty(),
                speak || opts.read_aloud,
            );
            system.push_str(&extra);
            let place = prompts::Place {
                space: coords,
                scale: obs.scale,
                origin: obs.origin,
                size: (obs.model_w, obs.model_h),
            };
            let user = prompts::step(task, &notes, &history, &obs.elements, step, limit, &place, picture);
            let mut st = TurnState {
                history: &mut history,
                recent: &mut recent,
                answers: &mut answers,
                focused_label: &mut focused_label,
                verify_refusals: &mut verify_refusals,
                notes: &mut notes,
                clocks: &mut clocks,
                tx,
                done_lines: &mut *done_lines,
                taught: &mut *taught,
                window: &window,
                id: task_id,
                stuck: &mut stuck,
                text_only: &mut text_only,
                screen_used: &mut screen_used,
                judge: &planners[current],
            };
            let turn = one_turn(engine, p, decider, task, &system, &user, &obs, picture, step, speak, &mut st);
            let r = crate::engine::COORDS.scope(coords, turn).await;
            match r {
                Ok((turn, ran)) => {
                    outage = None;
                    let was_strong = strong_left > 0;
                    strong_left = strong_left.saturating_sub(1);
                    if ran == 0 && matches!(turn, Turn::Next) && helper.is_some() {
                        emit(tx, Event::Status { text: format!("{} wrote no commands; going on without it", p.id()) });
                        if was_strong {
                            (strong, strong_left) = (None, 0);
                        } else {
                            cheap = None;
                        }
                    } else if ran == 0 && matches!(turn, Turn::Next) {
                        empty_turns += 1;
                        history.push("your last reply had no valid command; write commands from the list only".into());
                    } else {
                        empty_turns = 0;
                    }
                    break turn;
                }
                Err(e) => {
                    if helper.is_some() {
                        emit(
                            tx,
                            Event::Status { text: format!("{} is not answering ({e}); going on without it", p.id()) },
                        );
                        if strong_left > 0 {
                            (strong, strong_left) = (None, 0);
                        } else {
                            cheap = None;
                        }
                        continue;
                    }
                    attempt += 1;
                    // A used-up limit does not come back in a second: straight to the next model.
                    let limit = e.to_string().contains(crate::provider::LIMIT);
                    limited |= limit;
                    if attempt <= cfg.model_retries && !limit {
                        emit(
                            tx,
                            Event::Status { text: format!("{}:{} failed ({e}); retry {attempt}", p.vendor, p.model) },
                        );
                        tokio::time::sleep(Duration::from_millis(600 * attempt as u64)).await;
                        continue;
                    }
                    let next = (current + 1..planners.len())
                        .chain(0..if limited { current } else { 0 })
                        .find(|i| !planners[*i].resting() && !tried.contains(i));
                    if let Some(n) = next {
                        tried.push(n);
                        current = n;
                        attempt = 0;
                        emit(
                            tx,
                            Event::Status {
                                text: format!(
                                    "{}:{} is not answering ({e}); switching to {}:{}",
                                    p.vendor, p.model, planners[current].vendor, planners[current].model
                                ),
                            },
                        );
                        continue;
                    }
                    // It worked before, so this is an outage: wait it out rather than drop the task.
                    let since = *outage.get_or_insert_with(Instant::now);
                    if step > 0 && since.elapsed() < Duration::from_secs(cfg.wait_for_model_min * 60) {
                        let pause = (5 + since.elapsed().as_secs() / 2).min(60);
                        emit(
                            tx,
                            Event::Status { text: format!("no model is answering ({e}); trying again in {pause} s") },
                        );
                        let t = Instant::now();
                        while t.elapsed() < Duration::from_secs(pause) {
                            if matches!(engine.guard.check(), Some(Interrupt::Stop)) {
                                break;
                            }
                            tokio::time::sleep(Duration::from_millis(100)).await;
                        }
                        current = 0;
                        // Back to the top: checks for a stop and takes a fresh look.
                        break Turn::Retry;
                    }
                    break Turn::End(finish(
                        State::Failed,
                        crate::brains::advise(&format!("no AI answered: {e}")),
                        step + 1,
                        answers.clone(),
                    ));
                }
            }
        };
        if matches!(turn, Turn::Retry) {
            continue;
        }
        engine.log.write(&clocks);
        step += 1;
        engine.update_task(task_id, |r| r.steps = step);
        if let Turn::End(mut o) = turn {
            o.ms = t_task.elapsed().as_millis() as u64;
            return o;
        }
        if empty_turns >= 3 {
            return finish(State::Failed, crate::brains::advise("the AI did not write valid commands"), step, answers);
        }
    }
    finish(State::OutOfSteps, format!("stopped after {limit} steps without finishing"), step, answers)
}

/// A few short steps in the person's own language, before anything is touched.
async fn make_plan(cfg: &crate::config::Config, planners: &[Provider], task: &str) -> anyhow::Result<String> {
    let system = format!(
        "You plan a job on the user's {} computer before it starts. Write 2 to 8 short numbered steps, each one thing somebody can check. Put what cannot be undone (sending, paying, deleting) in its own step. Write in {}. Only the numbered steps, nothing else.",
        std::env::consts::OS,
        prompts::language(cfg, false)
    );
    let mut why = anyhow::anyhow!("no AI is free");
    for p in planners.iter().filter(|p| !p.resting()) {
        match p.complete(&Request { system: &system, text: &format!("TASK: {task}"), jpeg: None }).await {
            Ok(r) => match plan_steps(&r) {
                s if s.is_empty() => why = anyhow::anyhow!("the AI wrote none"),
                s => return Ok(s),
            },
            Err(e) => why = e,
        }
    }
    Err(why)
}

fn plan_steps(r: &str) -> String {
    let r = crate::provider::no_thoughts(r);
    let steps: Vec<&str> = r
        .lines()
        .map(|l| l.trim().trim_start_matches(['*', '-', '•', ' ']))
        .filter(|l| l.chars().next().is_some_and(|c| c.is_numeric()))
        .take(10)
        .collect();
    steps.join("\n")
}

/// "find me a flight in the background" runs next to the other task. Returns the
/// task without those words.
pub fn wants_alongside(task: &str) -> (String, bool) {
    const WAYS: &[&str] = &[
        "in the background",
        "in background",
        "background mein",
        "background main",
        "saath saath",
        "sath sath",
        "ساتھ ساتھ",
    ];
    let low = task.to_lowercase();
    for w in WAYS {
        // Lower-casing can change lengths outside ASCII, so cut only where the text still matches.
        let Some(i) = low.find(w) else { continue };
        let (Some(a), Some(b)) = (task.get(..i), task.get(i + w.len()..)) else { return (task.into(), true) };
        let rest = format!("{} {}", a.trim_end(), b.trim_start()).trim().trim_matches(',').trim().to_string();
        return (if rest.is_empty() { task.into() } else { rest }, true);
    }
    (task.into(), false)
}

fn acts_on_screen(line: &str) -> bool {
    let w = line.split_whitespace().next().unwrap_or("");
    !matches!(w, "say" | "answer" | "note" | "wait" | "run" | "read_file" | "list" | "windows" | "move")
}

/// A click with no effect at all: the control moved in the meantime, or the spot was
/// just beside it. Never for something that sends, pays or deletes: that could happen twice.
async fn second_try(engine: &Engine, obs: &crate::engine::Observation, cmd: &Cmd) -> Option<(Cmd, String)> {
    let Cmd::Click { target, button: crate::command::Btn::Left, count: 1, label } = cmd else { return None };
    let cfg = engine.cfg();
    if cfg.background || obs.elements.is_empty() {
        return None;
    }
    let was = match target {
        Target::Element { id } => obs.elements.iter().find(|e| e.id == *id).cloned(),
        _ => None,
    };
    let name = was.as_ref().map(|e| e.name.clone()).or(label.clone()).unwrap_or_default();
    // The words that need care are English, so names in other scripts are left alone.
    if name.is_empty()
        || !name.is_ascii()
        || !matches!(crate::safety::assess(cmd, Some(&name)), crate::safety::Risk::Safe)
    {
        return None;
    }
    let at = engine.resolve(obs, target, (0, 0)).ok()?;
    tokio::time::sleep(std::time::Duration::from_millis(350)).await;
    let new = engine.observe(ObserveOpts { elements: true, marks: true }).await.ok()?;
    // Something did happen, only later: a second press would be one too many.
    if obs.sig.change(&new.sig) > 0.0 {
        return None;
    }
    let e = match &was {
        // The same control in another place now.
        Some(w) => {
            let mut l = new.elements.iter().filter(|e| e.enabled && e.name == w.name && e.role == w.role);
            let e = l.next().filter(|_| l.next().is_none())?;
            let (a, b) = (e.center(), w.center());
            ((a.0 - b.0).abs() + (a.1 - b.1).abs() > 6).then_some(e)?
        }
        // The nearest control within a finger's width, when the spot is on none.
        None => {
            let gap = |e: &crate::desk::Element| {
                let d = |p: i32, a: i32, n: i32| (a - p).max(p - (a + n)).max(0);
                d(at.0, e.x, e.w).max(d(at.1, e.y, e.h))
            };
            let mut l: Vec<_> = new.elements.iter().filter(|e| e.enabled && gap(e) <= 14 && e.w < 900).collect();
            l.sort_by_key(|e| gap(e));
            let first = *l.first()?;
            let meant = crate::teach::same_name(&name, &first.name);
            (meant && gap(first) > 0 && l.get(1).is_none_or(|n| gap(n) > gap(first) + 3)).then_some(first)?
        }
    };
    if !matches!(crate::safety::assess(cmd, Some(&e.name)), crate::safety::Risk::Safe) {
        return None;
    }
    let c = Cmd::Click {
        target: Target::Element { id: e.id },
        button: crate::command::Btn::Left,
        count: 1,
        label: Some(e.name.clone()),
    };
    Some((c, format!("nothing happened; trying \"{}\" again where it is now", crate::tools::clip(&e.name, 60))))
}

/// Screens are shown to the model smaller than they are, so a small target found
/// by position can be off by a few pixels. This asks again on a sharp close-up.
async fn refine(engine: &Engine, p: &Provider, obs: &crate::engine::Observation, cmd: &Cmd) -> Option<(Cmd, String)> {
    let Cmd::Click { target: t @ Target::Point { .. }, label: Some(l), button, count } = cmd else { return None };
    let cfg = engine.cfg();
    let slow = matches!(p.kind, Kind::Mock | Kind::Codex);
    if !cfg.zoom || slow || cfg.background || obs.scale < 1.2 || cfg.mode != crate::safety::Mode::Drive {
        return None;
    }
    let at = engine.resolve(obs, t, (0, 0)).ok()?;
    let inside = |e: &&crate::desk::Element| {
        at.0 >= e.x && at.0 < e.x + e.w && at.1 >= e.y && at.1 < e.y + e.h && e.w < 420 && e.h < 130
    };
    if obs.elements.iter().any(|e| inside(&e)) {
        return None;
    }
    let (jpeg, corner) = engine.closeup(at, 480, 360).await.ok()?;
    let space = if cfg.coords == CoordSpace::Auto { p.coords() } else { cfg.coords };
    let system = format!(
        "You find one thing in a close-up of a computer screen. {}. Answer with one line and nothing else: click X Y, the exact centre of it, or none when it is not there.",
        prompts::positions(space, 960, 720)
    );
    let ask = format!("Find: {l}");
    let r = p.complete(&Request { system: &system, text: &ask, jpeg: Some(&jpeg) }).await.ok()?;
    let found = r.lines().filter_map(|l| command::parse_line(l.trim()).ok().flatten()).next()?;
    let Cmd::Click { target: Target::Point { x, y }, .. } = found else { return None };
    let (x, y) = if space == CoordSpace::Norm1000 { (x * 0.96, y * 0.72) } else { (x, y) };
    if !(0.0..=960.0).contains(&x) || !(0.0..=720.0).contains(&y) {
        return None;
    }
    let (px, py) = (corner.0 as f32 + x / 2.0, corner.1 as f32 + y / 2.0);
    let (dx, dy) = (px - at.0 as f32, py - at.1 as f32);
    if dx.hypot(dy) < 3.0 {
        return None;
    }
    // Back to the way this model writes positions, so everything after stays the same.
    let (mut mx, mut my) = ((px - obs.origin.0 as f32) / obs.scale, (py - obs.origin.1 as f32) / obs.scale);
    if space == CoordSpace::Norm1000 {
        (mx, my) = (mx / obs.model_w as f32 * 1000.0, my / obs.model_h as f32 * 1000.0);
    }
    let better =
        Cmd::Click { target: Target::Point { x: mx, y: my }, label: Some(l.clone()), button: *button, count: *count };
    Some((better, format!("looked closer: moved the click by {:.0} pixels", dx.hypot(dy))))
}

struct TurnState<'a> {
    history: &'a mut Vec<String>,
    recent: &'a mut Vec<(String, f32)>,
    answers: &'a mut Vec<String>,
    focused_label: &'a mut Option<String>,
    verify_refusals: &'a mut u32,
    notes: &'a mut Vec<String>,
    clocks: &'a mut StepClocks,
    tx: &'a mpsc::UnboundedSender<Event>,
    done_lines: &'a mut Vec<String>,
    taught: &'a mut Option<Vec<crate::skills::Step>>,
    /// The title of the window in front.
    window: &'a str,
    id: &'a str,
    /// Actions in a row that failed or changed nothing.
    stuck: &'a mut u32,
    /// The last command only read text.
    text_only: &'a mut bool,
    /// The task has clicked or typed on the screen.
    screen_used: &'a mut bool,
    /// Who checks "done": the main model, not a helper that may not see well.
    judge: &'a Provider,
}

/// One model reply, its lines run as they stream in. `Err` only when the
/// model call failed before any line ran, so it is safe to retry.
#[allow(clippy::too_many_arguments)]
async fn one_turn(
    engine: &Arc<Engine>,
    planner: &Provider,
    decider: Option<&Decider>,
    task: &str,
    system: &str,
    user: &str,
    obs: &crate::engine::Observation,
    picture: bool,
    step: u32,
    speak: bool,
    st: &mut TurnState<'_>,
) -> anyhow::Result<(Turn, usize)> {
    let cfg = engine.cfg();
    let tx = st.tx;
    let (ctx, mut crx) = mpsc::channel::<String>(512);
    let p = planner.clone();
    let jpeg = picture.then(|| obs.jpeg.clone());
    let (system, user) = (system.to_string(), user.to_string());
    let t_model = Instant::now();
    let stream =
        tokio::spawn(
            async move { p.stream(&Request { system: &system, text: &user, jpeg: jpeg.as_deref() }, ctx).await },
        );

    let mut buf = String::new();
    let mut in_think = false;
    let mut ran = 0usize;
    let mut fields = 0usize;
    let mut stop_reading = false;
    let mut stream_open = true;
    let mut first_chunk_ms: Option<u64> = None;
    let mut end: Option<Outcome> = None;
    let finish = |state, summary: String, answers: &Vec<String>| Outcome {
        state,
        summary,
        steps: step + 1,
        answers: answers.clone(),
        ms: 0,
    };

    'turn: loop {
        let mut lines: Vec<String> = Vec::new();
        if stream_open {
            let chunk = loop {
                tokio::select! {
                    c = crx.recv() => break c,
                    _ = tokio::time::sleep(Duration::from_millis(100)) => {
                        if matches!(engine.guard.check(), Some(Interrupt::Stop)) {
                            end = Some(finish(State::Stopped, "stopped by you".into(), st.answers));
                            break 'turn;
                        }
                    }
                }
            };
            match chunk {
                Some(chunk) => {
                    first_chunk_ms.get_or_insert(t_model.elapsed().as_millis() as u64);
                    buf.push_str(&chunk);
                }
                None => stream_open = false,
            }
        }
        while let Some(pos) = buf.find('\n') {
            lines.push(buf.drain(..=pos).collect());
        }
        if !stream_open && !buf.trim().is_empty() {
            lines.push(std::mem::take(&mut buf));
        }
        for raw in lines {
            // Thoughts may end, or begin, in the middle of a line.
            let whole = if in_think { format!("<think>{raw}") } else { raw };
            in_think = whole.rfind("<think>") > whole.rfind("</think>");
            let line = crate::provider::no_thoughts(&whole);
            let line = line.trim();
            let mut cmd = match command::parse_line(line) {
                Ok(Some(c)) => c,
                Ok(None) => continue,
                Err(e) => {
                    st.history.push(format!("could not run `{line}`: {e}"));
                    continue;
                }
            };
            ran += 1;
            // Filling a form is one thing, however many fields it has.
            let field = matches!(cmd, Cmd::BrowserType { .. } | Cmd::BrowserSelect { .. });
            fields += field as usize;
            if ran - fields > cfg.max_lines_per_turn.max(1) || fields > 40 {
                st.history.push(format!(
                    "only the lines before `{cmd}` ran, that is the most for one reply; write the rest again"
                ));
                stop_reading = true;
                break 'turn;
            }
            let line_ready_ms = t_model.elapsed().as_millis() as u64;
            emit(
                tx,
                Event::Line {
                    text: cmd.to_string(),
                    plain: crate::plain::words(&cmd, &obs.elements, st.focused_label.as_deref()),
                },
            );
            if matches!(engine.guard.check(), Some(Interrupt::Stop)) {
                end = Some(finish(State::Stopped, "stopped by you".into(), st.answers));
                break 'turn;
            }
            match &cmd {
                Cmd::Done { summary } => {
                    let own;
                    let judge = match decider {
                        Some(d) => Some(d),
                        // Without a separate verifier the model checks itself, once something was done.
                        None if cfg.verify
                            && !matches!(planner.kind, Kind::Mock | Kind::Codex)
                            && st.done_lines.iter().any(|l| acts_on_screen(l)) =>
                        {
                            own = Decider { provider: st.judge.clone() };
                            Some(&own)
                        }
                        None => None,
                    };
                    if let Some(d) = judge.filter(|_| *st.verify_refusals < 2) {
                        if let Ok(f) = engine.observe(ObserveOpts { elements: false, marks: false }).await {
                            let ask = prompts::done_check(task, summary);
                            let halt = async {
                                while !matches!(engine.guard.check(), Some(Interrupt::Stop)) {
                                    tokio::time::sleep(Duration::from_millis(100)).await;
                                }
                            };
                            let judged = tokio::select! {
                                j = d.yes_no(&ask, Some(&f.jpeg)) => j,
                                _ = halt => {
                                    end = Some(finish(State::Stopped, "stopped by you".into(), st.answers));
                                    break 'turn;
                                }
                            };
                            if let Ok(j) = judged {
                                emit(
                                    tx,
                                    Event::Status {
                                        text: format!(
                                            "verifier: {:.0}% sure it is done ({} in {} ms)",
                                            j.yes * 100.0,
                                            j.source,
                                            j.ms
                                        ),
                                    },
                                );
                                if j.yes < 0.35 {
                                    *st.verify_refusals += 1;
                                    *st.stuck += 1;
                                    st.history.push(format!("you wrote done \"{summary}\", but the screenshot does not show the task finished yet; keep going"));
                                    stop_reading = true;
                                    break 'turn;
                                }
                            }
                        }
                    }
                    if speak && !summary.is_empty() && st.answers.is_empty() {
                        if engine.cfg().background {
                            // Do not talk over what another task is saying.
                            engine.speaker.finish().await;
                        }
                        let _ = engine.speaker.say(summary).await;
                    }
                    end = Some(finish(crate::agent::State::Done, voice::split_tone(summary).1, st.answers));
                    break 'turn;
                }
                Cmd::Ask { question } => {
                    if speak {
                        let _ = engine.speaker.say(question).await;
                    }
                    // Someone there to answer (app, voice, terminal)? Then carry on with it.
                    let said = {
                        let _pause = engine.guard.suspend();
                        engine.prompts.ask(question).await
                    };
                    if let Some(a) = said {
                        emit(tx, Event::Status { text: format!("you answered: {a}") });
                        st.notes.push(format!("asked the user \"{question}\", who answered: {a}"));
                        stop_reading = true;
                        break 'turn;
                    }
                    end = Some(finish(State::NeedsInput, question.clone(), st.answers));
                    break 'turn;
                }
                Cmd::Note { text } => {
                    st.notes.push(crate::tools::clip(text, 600));
                    if st.notes.len() > 40 {
                        st.notes.remove(0);
                    }
                }
                Cmd::Answer { text } => {
                    let (tone, shown) = voice::split_tone(text);
                    st.answers.push(shown.clone());
                    emit(tx, Event::Answer { text: shown, tone });
                }
                _ => {}
            }
            if let Some((better, how)) = refine(engine, planner, obs, &cmd).await {
                emit(tx, Event::Status { text: how });
                cmd = better;
            }
            let mut o = engine.execute(&cmd, st.focused_label.as_deref(), speak).await;
            // A click that changed nothing on the screen most likely missed.
            let mut seen = None;
            if o.status == Status::Done && o.change == 0.0 {
                if let Some((c, how)) = second_try(engine, obs, &cmd).await {
                    emit(tx, Event::Status { text: how });
                    let again = engine.execute(&c, st.focused_label.as_deref(), speak).await;
                    if again.status == Status::Done {
                        (cmd, o) = (c, again);
                        seen = engine.last_observation();
                    }
                }
            }
            if let Cmd::Click { .. } = &cmd {
                *st.focused_label = engine.label_of(Some(obs), &cmd);
            }
            st.clocks.actions.push(ActionClocks {
                line: o.line.clone(),
                line_ready_ms,
                exec_ms: o.exec_ms,
                settle_ms: o.settle_ms,
                change: o.change,
                outcome: format!("{:?}", o.status),
            });
            emit(tx, Event::Action { outcome: o.clone() });
            let words = crate::plain::words(&cmd, &obs.elements, st.focused_label.as_deref());
            crate::film::did(st.id, words, o.at, o.status == Status::Done);
            // Ticking a box changes nothing the rest of the form was written for.
            let ticked = matches!(cmd, Cmd::BrowserClick { .. })
                && o.status == Status::Done
                && ["clicked input:checkbox", "clicked input:radio"].iter().any(|b| o.message.starts_with(b));
            let must_read = cmd.needs_reading() && !ticked;
            *st.text_only = must_read && o.status == Status::Done;
            *st.screen_used |= cmd.is_input();
            if o.status == Status::Done {
                st.done_lines.push(o.line.clone());
                let e = match &cmd {
                    Cmd::Click { target: Target::Element { id }, .. } => {
                        seen.as_deref().unwrap_or(obs).elements.iter().find(|e| e.id == *id)
                    }
                    _ => None,
                };
                if let Some(e) = e.filter(|_| !cfg.background) {
                    engine.saw(st.window, &e.name, o.change > 0.0).await;
                }
                if !matches!(cmd, Cmd::Wait { .. } | Cmd::Move { .. } | Cmd::Say { .. }) {
                    let place = (obs.origin.0, obs.origin.1, obs.phys_w, obs.phys_h);
                    // A job with a step that may need your yes is done with the AI every time.
                    let step = crate::teach::as_step(&cmd, e, st.window, place)
                        .filter(|_| o.risk == crate::safety::Risk::Safe);
                    match (step, st.taught.as_mut()) {
                        (Some(s), Some(l)) if l.len() < 40 => l.push(s),
                        _ => *st.taught = None,
                    }
                }
            }
            st.history.push(history_line(&o));
            match o.status {
                Status::Interrupted => {
                    if o.message.starts_with("stopped") {
                        end = Some(finish(State::Stopped, o.message, st.answers));
                    }
                    // A takeover pause: the loop waits for idle and takes a fresh look.
                    stop_reading = true;
                    break 'turn;
                }
                Status::Failed | Status::Denied => {
                    *st.stuck += (o.status == Status::Failed) as u32;
                    stop_reading = true;
                    break 'turn;
                }
                _ => {}
            }
            // Results the model has to read before it can write the next line. After a
            // second try the numbers in its other lines belong to an older picture.
            if must_read || seen.is_some() {
                stop_reading = true;
                break 'turn;
            }
            if cmd.is_input() {
                *st.stuck = if o.change == 0.0 { *st.stuck + 1 } else { 0 };
                st.recent.push((o.line.clone(), o.change));
                let n = st.recent.len();
                if n >= 3 && st.recent[n - 3..].iter().all(|(l, c)| *l == st.recent[n - 1].0 && *c == 0.0) {
                    st.history.push("that same action had no effect three times; do something different".into());
                }
                // A big change means the next lines were written for a screen that is gone.
                if matches!(cmd, Cmd::Click { .. } | Cmd::Open { .. } | Cmd::Press { .. }) && o.change > 0.2 {
                    stop_reading = true;
                    break 'turn;
                }
            }
        }
        if !stream_open {
            break;
        }
    }
    drop(crx);
    st.clocks.model_ms = t_model.elapsed().as_millis() as u64;
    let usage: Option<Usage> = if stop_reading || end.is_some() {
        stream.abort();
        None
    } else {
        match stream.await {
            Ok(Ok(u)) => Some(u),
            Ok(Err(e)) if ran == 0 => return Err(e),
            Ok(Err(e)) => {
                emit(tx, Event::Status { text: format!("the model stopped mid-reply: {e}") });
                None
            }
            Err(_) => None,
        }
    };
    st.clocks.first_token_ms = usage.and_then(|u| u.first_token_ms).or(first_chunk_ms);
    Ok((end.map(Turn::End).unwrap_or(Turn::Next), ran))
}
