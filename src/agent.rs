//! The loop: look, let the model write commands, run each line as soon as it
//! is complete, check what changed, repeat until the task is done and verified.

use std::sync::Arc;
use std::time::Instant;

use serde::Serialize;
use tokio::sync::mpsc;

use crate::command::{self, Cmd};
use crate::decider::Decider;
use crate::engine::{ActOutcome, Engine, ObserveOpts, Status};
use crate::prompts;
use crate::provider::{Provider, Request};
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

pub async fn run(
    engine: &Arc<Engine>,
    planner: &Provider,
    decider: Option<&Decider>,
    task: &str,
    opts: RunOpts,
    task_id: &str,
    tx: &mpsc::UnboundedSender<Event>,
) -> Outcome {
    let t_task = Instant::now();
    let cfg = engine.cfg();
    let speak = opts.speak || cfg.speak || voice::wants_voice(task);
    let max_steps = opts.max_steps.unwrap_or(cfg.max_steps).max(1);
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

    let mut history: Vec<String> = Vec::new();
    let mut recent: Vec<(String, f32)> = Vec::new();
    let mut empty_turns = 0;
    let mut verify_refusals = 0;
    let mut focused_label: Option<String> = None;

    for step in 0..max_steps {
        if let Some(i) = engine.guard.check() {
            let st = if matches!(i, crate::guard::Interrupt::Stop) { State::Stopped } else { State::Paused };
            return finish(st, "interrupted by the user".into(), step, answers);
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
        let system = prompts::system(&cfg, obs.model_w, obs.model_h, !obs.elements.is_empty());
        let user = prompts::step(task, &history, &obs.elements, step, max_steps, obs.scale, obs.origin);
        emit(
            tx,
            Event::Status { text: format!("step {}: thinking ({} controls on screen)", step + 1, obs.elements.len()) },
        );

        let (ctx, mut crx) = mpsc::channel::<String>(512);
        let p = planner.clone();
        let jpeg = obs.jpeg.clone();
        let t_model = Instant::now();
        let stream =
            tokio::spawn(
                async move { p.stream(&Request { system: &system, text: &user, jpeg: Some(&jpeg) }, ctx).await },
            );

        let mut buf = String::new();
        let mut in_think = false;
        let mut ran = 0usize;
        let mut replan = false;
        let mut stream_open = true;
        let mut end: Option<Outcome> = None;
        let mut first_chunk_ms: Option<u64> = None;

        'turn: loop {
            // Pull complete lines; the last partial line waits for more text.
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
                        history.push(format!("could not run `{line}`: {e}"));
                        continue;
                    }
                };
                ran += 1;
                if ran > cfg.max_lines_per_turn {
                    replan = true;
                    break 'turn;
                }
                let line_ready_ms = t_model.elapsed().as_millis() as u64;
                emit(tx, Event::Line { text: cmd.to_string() });
                match &cmd {
                    Cmd::Done { summary } => {
                        if let Some(d) = decider.filter(|_| verify_refusals < 2) {
                            let fresh = engine.observe(ObserveOpts { elements: false, marks: false }).await;
                            if let Ok(f) = fresh {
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
                                        verify_refusals += 1;
                                        history.push(format!("you wrote done \"{summary}\", but the screenshot does not show the task finished yet; keep going"));
                                        replan = true;
                                        break 'turn;
                                    }
                                }
                            }
                        }
                        if speak && !summary.is_empty() && answers.is_empty() {
                            let _ = engine.speaker.say(summary).await;
                        }
                        end = Some(finish(State::Done, summary.clone(), step + 1, answers.clone()));
                        break 'turn;
                    }
                    Cmd::Ask { question } => {
                        if speak {
                            let _ = engine.speaker.say(question).await;
                        }
                        end = Some(finish(State::NeedsInput, question.clone(), step + 1, answers.clone()));
                        break 'turn;
                    }
                    Cmd::Answer { text } => {
                        answers.push(text.clone());
                        emit(tx, Event::Answer { text: text.clone() });
                    }
                    _ => {}
                }
                let o = engine.execute(&cmd, focused_label.as_deref(), speak).await;
                if let Cmd::Click { .. } = &cmd {
                    focused_label = engine.label_of(Some(&obs), &cmd);
                }
                clocks.actions.push(ActionClocks {
                    line: o.line.clone(),
                    line_ready_ms,
                    exec_ms: o.exec_ms,
                    settle_ms: o.settle_ms,
                    change: o.change,
                    outcome: format!("{:?}", o.status),
                });
                emit(tx, Event::Action { outcome: o.clone() });
                history.push(format!("{} -> {:?}: {}", o.line, o.status, o.message));
                match o.status {
                    Status::Interrupted => {
                        let st = if o.message.starts_with("stopped") { State::Stopped } else { State::Paused };
                        end = Some(finish(st, o.message, step + 1, answers.clone()));
                        break 'turn;
                    }
                    Status::Failed | Status::Denied => {
                        replan = true;
                        break 'turn;
                    }
                    _ => {}
                }
                if cmd.is_input() {
                    recent.push((o.line.clone(), o.change));
                    let n = recent.len();
                    if n >= 3 && recent[n - 3..].iter().all(|(l, c)| *l == recent[n - 1].0 && *c == 0.0) {
                        history.push("that same action had no effect three times; do something different".into());
                    }
                    // A big change means the next lines were written for a screen that is gone.
                    let big = matches!(cmd, Cmd::Click { .. } | Cmd::Open { .. } | Cmd::Press { .. }) && o.change > 0.2;
                    if big {
                        replan = true;
                        break 'turn;
                    }
                }
            }
            if !stream_open {
                break;
            }
        }
        drop(crx);
        let usage = if replan || end.is_some() {
            stream.abort();
            None
        } else {
            match stream.await {
                Ok(Ok(u)) => Some(u),
                Ok(Err(e)) => {
                    let msg = format!("model error: {e}");
                    emit(tx, Event::Status { text: msg.clone() });
                    return finish(State::Failed, msg, step + 1, answers);
                }
                Err(_) => None,
            }
        };
        clocks.model_ms = t_model.elapsed().as_millis() as u64;
        clocks.first_token_ms = usage.and_then(|u| u.first_token_ms).or(first_chunk_ms);
        engine.log.write(&clocks);
        engine.update_task(task_id, |r| {
            r.steps = step + 1;
        });
        if let Some(o) = end {
            return o;
        }
        if ran == 0 {
            empty_turns += 1;
            history.push("your last reply had no valid command; write commands from the list only".into());
            if empty_turns >= 3 {
                return finish(State::Failed, "the model did not write valid commands".into(), step + 1, answers);
            }
        }
    }
    finish(State::OutOfSteps, format!("stopped after {max_steps} steps without finishing"), max_steps, answers)
}
