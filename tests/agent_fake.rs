//! End-to-end: the real agent loop, engine, safety gate and settle logic,
//! against the simulated app with a scripted model.

use std::sync::Arc;

use seadive::agent::{self, RunOpts, State};
use seadive::config::Config;
use seadive::desk::{fake::Fake, DeskHandle, Desktop};
use seadive::engine::{Engine, ObserveOpts, Status};
use seadive::provider::Provider;
use seadive::safety::{Autonomy, Confirmer, Mode};
use seadive::timing::Log;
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
    agent::run(e, &[p], None, task, RunOpts::default(), "t", &tx).await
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
    let cmd = seadive::command::parse_line("click #3").unwrap().unwrap();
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

async fn run_with(e: &Arc<Engine>, planners: Vec<Provider>, task: &str) -> agent::Outcome {
    let (tx, mut rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Some(ev) = rx.recv().await {
            eprintln!("{ev:?}");
        }
    });
    agent::run(e, &planners, None, task, RunOpts::default(), "t", &tx).await
}

fn cmd(s: &str) -> seadive::command::Cmd {
    seadive::command::parse_line(s).unwrap().unwrap()
}

#[tokio::test]
async fn falls_back_when_a_model_is_down() {
    let desk = DeskHandle::spawn(|| Ok(Box::new(Fake::default()) as Box<dyn Desktop>)).unwrap();
    let cfg = Config { settle_timeout_ms: 200, model_retries: 1, ..Config::default() };
    let e = Engine::new(cfg, desk, Confirmer::Deny, Log::none());
    // Nothing listens on port 9; the scripted model takes over.
    let down = Provider::parse("compat:nobody@http://127.0.0.1:9/v1", 5).unwrap();
    let up = Provider::mock(vec!["click #2".into(), "done \"searched\"".into()]);
    let out = run_with(&e, vec![down, up], "press search").await;
    assert_eq!(out.state, State::Done, "{out:?}");
    assert_eq!(state(&e).await["searched"], "");
}

#[tokio::test]
async fn secrets_come_from_the_person() {
    let e = engine(Mode::Drive, Autonomy::Full);
    e.prompts.ui_connected();
    let mut rx = e.prompts.events.subscribe();
    let hub = e.prompts.clone();
    tokio::spawn(async move {
        while let Ok(ev) = rx.recv().await {
            if let seadive::prompt::UiEvent::Prompt { id, kind: "secret", text } = ev {
                assert!(text.contains("PIN"), "{text}");
                hub.answer(&id, seadive::prompt::Answer::Secret(Some("4321".into())));
            }
        }
    });
    let out = run(&e, &["click #1\ntype_secret \"PIN\" enter", "done \"entered\""], "enter my PIN").await;
    assert_eq!(out.state, State::Done, "{out:?}");
    let s = state(&e).await;
    assert_eq!(s["searched"], "4321", "typed and submitted");
}

#[tokio::test]
async fn a_refused_secret_types_nothing() {
    let e = engine(Mode::Drive, Autonomy::Full);
    let out = run(&e, &["click #1\ntype_secret \"password\"", "done \"gave up\""], "log in").await;
    assert_eq!(out.state, State::Done);
    assert_eq!(state(&e).await["text"], "");
}

#[tokio::test]
async fn codes_with_files_and_the_shell() {
    let dir = std::env::temp_dir().join(format!("seadive-e2e-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let desk = DeskHandle::spawn(|| Ok(Box::new(Fake::default()) as Box<dyn Desktop>)).unwrap();
    let cfg = Config { workdir: Some(dir.clone()), settle_timeout_ms: 200, ..Config::default() };
    let e = Engine::new(cfg, desk, Confirmer::Deny, Log::none());
    let out = run(
        &e,
        &[
            "mkdir \"app\"\nwrite_file \"app/hello.sh\" \"echo made by seadive\\n\"\nrun \"sh app/hello.sh\"",
            "write_file \"app/old.txt\" \"x\"\ndelete \"app/old.txt\"\nlist \"app\"",
            "done \"built and ran it\"",
        ],
        "make a script and run it",
    )
    .await;
    assert_eq!(out.state, State::Done, "{out:?}");
    assert_eq!(std::fs::read_to_string(dir.join("app/hello.sh")).unwrap(), "echo made by seadive\n");
    assert!(!dir.join("app/old.txt").exists(), "moved to the trash");
}

#[tokio::test]
async fn shell_output_comes_back() {
    let e = engine(Mode::Drive, Autonomy::Full);
    let o = e.execute(&cmd("run \"echo hi\""), None, false).await;
    assert_eq!(o.status, Status::Done);
    assert!(o.message.starts_with("exit 0"), "{o:?}");
    assert!(o.output.unwrap().contains("hi"));
}

#[tokio::test]
async fn critical_commands_need_approval_even_in_full_autonomy() {
    let e = engine(Mode::Drive, Autonomy::Full);
    // Harmless where it would run (no such command on Linux), but rated critical.
    let o = e.execute(&cmd("run \"format Z:\""), None, false).await;
    assert_eq!(o.status, Status::Denied, "{o:?}");
    let o = e.execute(&cmd("run \"git push origin main\""), None, false).await;
    assert_ne!(o.status, Status::Denied, "risky but allowed in full autonomy: {o:?}");
}

#[tokio::test]
async fn reads_run_in_dry_run_but_changes_do_not() {
    let dir = std::env::temp_dir().join(format!("seadive-dry-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "hello").unwrap();
    let desk = DeskHandle::spawn(|| Ok(Box::new(Fake::default()) as Box<dyn Desktop>)).unwrap();
    let cfg = Config { workdir: Some(dir.clone()), mode: Mode::DryRun, ..Config::default() };
    let e = Engine::new(cfg, desk, Confirmer::Deny, Log::none());
    assert_eq!(e.execute(&cmd("read_file \"a.txt\""), None, false).await.message, "hello");
    assert_eq!(e.execute(&cmd("mkdir \"b\""), None, false).await.status, Status::Skipped);
    assert!(!dir.join("b").exists());
}
