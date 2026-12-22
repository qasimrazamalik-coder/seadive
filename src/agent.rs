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

use crate::command::{self, Cmd};
use crate::decider::Decider;
use crate::engine::{ActOutcome, Engine, ObserveOpts, Status};
use crate::guard::Interrupt;
use crate::prompts;
use crate::provider::{Provider, Request, Usage};
use crate::timing::{ActionClocks, StepClocks};
use crate::voice;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Status { text: String },
    Line { text: String },
    Action { outcome: ActOutcome },
    Answer { text: String },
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
    if engine.cfg().record_tasks {
        *engine.filming.lock().unwrap() = Some(Vec::new());
    }
    let out = run_inner(engine, planners, decider, task, opts, task_id, tx, &mut done_lines).await;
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
        engine.learn(task, done_lines).await;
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
            emit(tx, Event::Line { text: c.to_string() });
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
    if planners.is_empty() {
        return finish(State::Failed, "no model configured".into(), 0, answers);
    }

    let memory_ctx = engine.memory_context(task).await;
    let mut history: Vec<String> = Vec::new();
    let mut recent: Vec<(String, f32)> = Vec::new();
    let mut empty_turns = 0;
    let mut verify_refusals = 0;
    let mut focused_label: Option<String> = None;
    let mut current = 0usize;
    let mut step = 0u32;
    let mut notes: Vec<String> = Vec::new();
    let mut outage: Option<Instant> = None;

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
        let obs = match engine.observe(ObserveOpts { elements: true, marks: true }).await {
            Ok(o) => o,
            Err(e) => return finish(State::Failed, format!("could not see the screen: {e}"), step, answers),
        };
        let mut clocks = StepClocks {
            task_id: task_id.to_string(),
            step,
            capture_ms: obs.capture_ms,
            elements_ms: obs.elements_ms,
            encode_ms: obs.encode_ms,
            ..Default::default()
        };
        let mut system = prompts::system(&cfg, obs.model_w, obs.model_h, !obs.elements.is_empty());
        system.push_str(&engine.vault_hint().await);
        system.push_str(&memory_ctx);
        let user = prompts::step(task, &notes, &history, &obs.elements, step, limit, obs.scale, obs.origin);
        emit(
            tx,
            Event::Status {
                text: format!(
                    "step {}: thinking with {} ({} controls on screen)",
                    step + 1,
                    planners[current].model,
                    obs.elements.len()
                ),
            },
        );

        // Try the current model, retry it, then fall back down the list.
        let mut attempt = 0u32;
        let turn = loop {
            let p = &planners[current];
            let r = one_turn(
                engine,
                p,
                decider,
                task,
                &system,
                &user,
                &obs,
                step,
                speak,
                &mut TurnState {
                    history: &mut history,
                    recent: &mut recent,
                    answers: &mut answers,
                    focused_label: &mut focused_label,
                    verify_refusals: &mut verify_refusals,
                    notes: &mut notes,
                    clocks: &mut clocks,
                    tx,
                    done_lines: &mut *done_lines,
                },
            )
            .await;
            match r {
                Ok((turn, ran)) => {
                    outage = None;
                    if ran == 0 && matches!(turn, Turn::Next) {
                        empty_turns += 1;
                        history.push("your last reply had no valid command; write commands from the list only".into());
                    } else {
                        empty_turns = 0;
                    }
                    break turn;
                }
                Err(e) => {
                    attempt += 1;
                    if attempt <= cfg.model_retries {
                        emit(
                            tx,
                            Event::Status { text: format!("{}:{} failed ({e}); retry {attempt}", p.vendor, p.model) },
                        );
                        tokio::time::sleep(Duration::from_millis(600 * attempt as u64)).await;
                        continue;
                    }
                    if current + 1 < planners.len() {
                        current += 1;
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
                        format!("every model failed; last error: {e}"),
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
            return finish(State::Failed, "the model did not write valid commands".into(), step, answers);
        }
    }
    finish(State::OutOfSteps, format!("stopped after {limit} steps without finishing"), step, answers)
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
    step: u32,
    speak: bool,
    st: &mut TurnState<'_>,
) -> anyhow::Result<(Turn, usize)> {
    let cfg = engine.cfg();
    let tx = st.tx;
    let (ctx, mut crx) = mpsc::channel::<String>(512);
    let p = planner.clone();
    let jpeg = obs.jpeg.clone();
    let (system, user) = (system.to_string(), user.to_string());
    let t_model = Instant::now();
    let stream =
        tokio::spawn(async move { p.stream(&Request { system: &system, text: &user, jpeg: Some(&jpeg) }, ctx).await });

    let mut buf = String::new();
    let mut in_think = false;
    let mut ran = 0usize;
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
            match crx.recv().await {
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
            let line = raw.trim();
            if line.contains("<think>") {
                in_think = !line.contains("</think>");
                continue;
            }
            if in_think {
                if line.contains("</think>") {
                    in_think = false;
                }
                continue;
            }
            let cmd = match command::parse_line(line) {
                Ok(Some(c)) => c,
                Ok(None) => continue,
                Err(e) => {
                    st.history.push(format!("could not run `{line}`: {e}"));
                    continue;
                }
            };
            ran += 1;
            if ran > cfg.max_lines_per_turn {
                stop_reading = true;
                break 'turn;
            }
            let line_ready_ms = t_model.elapsed().as_millis() as u64;
            emit(tx, Event::Line { text: cmd.to_string() });
            match &cmd {
                Cmd::Done { summary } => {
                    if let Some(d) = decider.filter(|_| *st.verify_refusals < 2) {
                        if let Ok(f) = engine.observe(ObserveOpts { elements: false, marks: false }).await {
                            if let Ok(j) = d.yes_no(&prompts::done_check(task, summary), Some(&f.jpeg)).await {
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
                                    st.history.push(format!("you wrote done \"{summary}\", but the screenshot does not show the task finished yet; keep going"));
                                    stop_reading = true;
                                    break 'turn;
                                }
                            }
                        }
                    }
                    if speak && !summary.is_empty() && st.answers.is_empty() {
                        let _ = engine.speaker.say(summary).await;
                    }
                    end = Some(finish(crate::agent::State::Done, summary.clone(), st.answers));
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
                    st.answers.push(text.clone());
                    emit(tx, Event::Answer { text: text.clone() });
                }
                _ => {}
            }
            let o = engine.execute(&cmd, st.focused_label.as_deref(), speak).await;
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
            if o.status == Status::Done {
                st.done_lines.push(o.line.clone());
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
                    stop_reading = true;
                    break 'turn;
                }
                _ => {}
            }
            // Results the model has to read before it can write the next line.
            if cmd.needs_reading() {
                stop_reading = true;
                break 'turn;
            }
            if cmd.is_input() {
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
