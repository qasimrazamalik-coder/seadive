//! End-to-end: the real agent loop, engine, safety gate and settle logic,
//! against the simulated app with a scripted model.

use std::sync::Arc;

use shaheen::agent::{self, RunOpts, State};
use shaheen::config::Config;
use shaheen::desk::{fake::Fake, DeskHandle, Desktop};
use shaheen::engine::{Engine, ObserveOpts, Status};
use shaheen::provider::Provider;
use shaheen::safety::{Autonomy, Confirmer, Mode};
use shaheen::timing::Log;
use tokio::sync::mpsc;

fn engine(mode: Mode, autonomy: Autonomy) -> Arc<Engine> {
    let desk = DeskHandle::spawn(|| Ok(Box::new(Fake::default()) as Box<dyn Desktop>)).unwrap();
    let cfg = Config { mode, autonomy, settle_timeout_ms: 200, max_steps: 5, ..Config::default() };
    Engine::new(cfg, desk, Confirmer::Deny, Log::none())
}

async fn state(e: &Engine) -> serde_json::Value {
    e.desk.run(|d| Ok(d.state())).await.unwrap()
}

async fn run(e: &Arc<Engine>, script: &[&str], task: &str) -> agent::Outcome {
    let p = Provider::mock(script.iter().map(|s| s.to_string()).collect());
    let (tx, mut rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Some(ev) = rx.recv().await {
            eprintln!("{ev:?}");
        }
    });
    agent::run(e, &p, None, task, RunOpts::default(), "t", &tx).await
}

#[tokio::test]
async fn searches_by_element_id() {
    let e = engine(Mode::Drive, Autonomy::Balanced);
    let out = run(&e, &["click #1\ntype \"rust agents\" enter", "done \"searched\""], "search for rust agents").await;
    assert_eq!(out.state, State::Done, "{out:?}");
    let s = state(&e).await;
    assert_eq!(s["searched"], "rust agents");
    assert_eq!(out.steps, 2);
}

#[tokio::test]
async fn pixel_targets_are_scaled_to_the_screen() {
    // The fake screen is 1280 wide; at max_width 640 the model sees half size.
    let desk = DeskHandle::spawn(|| Ok(Box::new(Fake::default()) as Box<dyn Desktop>)).unwrap();
    let cfg = Config { max_width: 640, settle_timeout_ms: 200, ..Config::default() };
    let e = Engine::new(cfg, desk, Confirmer::Deny, Log::none());
    // Search button centre is (900,148) on screen, (450,74) in the model image.
    let out = run(&e, &["click 450 74 \"Search\"", "done \"ok\""], "press the search button").await;
    assert_eq!(out.state, State::Done);
    assert_eq!(state(&e).await["cursor"], serde_json::json!([900, 148]));
    assert_eq!(state(&e).await["searched"], "");
}

#[tokio::test]
async fn risky_click_is_refused_without_local_approval() {
    let e = engine(Mode::Drive, Autonomy::Balanced);
    e.observe(ObserveOpts { elements: true, marks: false }).await.unwrap();
    let cmd = shaheen::command::parse_line("click #3").unwrap().unwrap();
    let o = e.execute(&cmd, None, false).await;
    assert_eq!(o.status, Status::Denied, "{o:?}");
    assert_eq!(state(&e).await["sent"], 0);
}

#[tokio::test]
async fn full_autonomy_sends_without_asking() {
    let e = engine(Mode::Drive, Autonomy::Full);
    let out = run(&e, &["click #3 \"Send\"", "done \"sent\""], "send it").await;
    assert_eq!(out.state, State::Done);
    assert_eq!(state(&e).await["sent"], 1);
}

#[tokio::test]
async fn dry_run_sends_no_input() {
    let e = engine(Mode::DryRun, Autonomy::Full);
    let out = run(&e, &["click #1\ntype \"x\" enter", "done \"ok\""], "type x").await;
    assert_eq!(out.state, State::Done);
    let s = state(&e).await;
    assert_eq!(s["log"], serde_json::json!([]));
}

#[tokio::test]
async fn guide_mode_points_but_never_clicks() {
    let e = engine(Mode::Guide, Autonomy::Full);
    let out = run(&e, &["click #2", "done \"shown\""], "show me the search button").await;
    assert_eq!(out.state, State::Done);
    let s = state(&e).await;
    assert_eq!(s["cursor"], serde_json::json!([900, 148]));
    assert!(s["searched"].is_null());
}

#[tokio::test]
async fn instant_commands_skip_the_model() {
    let e = engine(Mode::Drive, Autonomy::Balanced);
    // No script: a model call would get "no more scripted replies".
    let out = run(&e, &[], "scroll down a little").await;
    assert_eq!(out.state, State::Done);
    assert_eq!(out.steps, 0);
    assert_eq!(state(&e).await["scroll"], 2);
}

#[tokio::test]
async fn ask_returns_the_question() {
    let e = engine(Mode::Drive, Autonomy::Balanced);
    let out = run(&e, &["ask \"Which account should I use?\""], "log me in").await;
    assert_eq!(out.state, State::NeedsInput);
    assert_eq!(out.summary, "Which account should I use?");
}

#[tokio::test]
async fn prose_and_think_blocks_are_ignored() {
    let e = engine(Mode::Drive, Autonomy::Balanced);
    let out = run(
        &e,
        &["<think>\nclick #3 would send, avoid it\n</think>\nSure! Here is the plan:\nclick #2", "done \"ok\""],
        "click the search button",
    )
    .await;
    assert_eq!(out.state, State::Done);
    let s = state(&e).await;
    assert_eq!(s["sent"], 0);
    assert_eq!(s["searched"], "");
}

#[tokio::test]
async fn bad_targets_fail_and_the_loop_recovers() {
    let e = engine(Mode::Drive, Autonomy::Balanced);
    let out = run(&e, &["click #99", "click 5000 5000", "click #2", "done \"ok\""], "search").await;
    assert_eq!(out.state, State::Done, "{out:?}");
    assert_eq!(out.steps, 4);
}

#[tokio::test]
async fn gives_up_when_the_model_writes_no_commands() {
    let e = engine(Mode::Drive, Autonomy::Balanced);
    let out = run(&e, &["hello", "I can't see", "sorry"], "do something").await;
    assert_eq!(out.state, State::Failed);
}

#[tokio::test]
async fn answers_are_collected() {
    let e = engine(Mode::Drive, Autonomy::Balanced);
    let out = run(&e, &["answer \"The button says Send.\"\ndone \"answered\""], "what does the red button say?").await;
    assert_eq!(out.answers, vec!["The button says Send."]);
}
