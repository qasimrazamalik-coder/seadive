//! End-to-end: the real agent loop, engine, safety gate and settle logic,
//! against the simulated app with a scripted model.
// The vault tests use a Unix shell as the unlock check.
#![cfg_attr(windows, allow(dead_code, unused_imports))]

use std::sync::Arc;

use seadive::agent::{self, RunOpts, State};
use seadive::config::Config;
use seadive::desk::{fake::Fake, DeskHandle, Desktop};
use seadive::engine::{Engine, ObserveOpts, Status};
use seadive::provider::Provider;
use seadive::safety::{Autonomy, Confirmer, Mode};
use seadive::timing::Log;
use seadive::vault::{Entry, Kind, Vault};
use tokio::sync::mpsc;

fn engine(mode: Mode, autonomy: Autonomy) -> Arc<Engine> {
    let desk = DeskHandle::spawn(|| Ok(Box::new(Fake::default()) as Box<dyn Desktop>)).unwrap();
    let cfg = Config {
        mode,
        autonomy,
        settle_timeout_ms: 200,
        max_steps: 5,
        vault_path: Some(std::env::temp_dir().join("seadive-no-vault-here.sdv")),
        ..Config::default()
    };
    Engine::new(cfg, desk, Confirmer::Deny, Log::none())
}

/// A vault in a fresh folder, and an engine using it with the given unlock setup.
fn vault_engine(name: &str, unlock: &[&str], command: Option<&str>, entries: Vec<Entry>) -> Arc<Engine> {
    let dir = std::env::temp_dir().join(format!("seadive-e2e-vault-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("vault.sdv");
    let mut v = Vault::create(&path, "blue river morning tea", true).unwrap();
    for e in entries {
        v.upsert(e).unwrap();
    }
    let desk = DeskHandle::spawn(|| Ok(Box::new(Fake::default()) as Box<dyn Desktop>)).unwrap();
    let cfg = Config {
        settle_timeout_ms: 200,
        max_steps: 5,
        vault_path: Some(path),
        vault_unlock: unlock.iter().map(|s| s.to_string()).collect(),
        vault_unlock_command: command.map(String::from),
        ..Config::default()
    };
    Engine::new(cfg, desk, Confirmer::Deny, Log::none())
}

fn entry(name: &str, kind: Kind, secret: &str, apps: &[&str]) -> Entry {
    Entry {
        name: name.into(),
        kind,
        secret: secret.into(),
        username: None,
        sites: vec![],
        apps: apps.iter().map(|s| s.to_string()).collect(),
    }
}

/// Answers prompts the way a person in the web app would, and counts them.
fn answer_prompts(e: &Arc<Engine>, secret: Option<&'static str>, confirm: bool) -> Arc<std::sync::atomic::AtomicUsize> {
    e.prompts.ui_connected();
    let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let n = asked.clone();
    let mut rx = e.prompts.events.subscribe();
    let hub = e.prompts.clone();
    tokio::spawn(async move {
        while let Ok(ev) = rx.recv().await {
            if let seadive::prompt::UiEvent::Prompt { id, kind, .. } = ev {
                n.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let a = if kind == "secret" {
                    seadive::prompt::Answer::Secret(secret.map(String::from))
                } else {
                    seadive::prompt::Answer::Confirm(confirm)
                };
                hub.answer(&id, a);
            }
        }
    });
    asked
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

#[cfg(unix)]
#[tokio::test]
async fn vault_signs_in_with_no_hands() {
    // A face or voice check that says yes; the PIN belongs to the app in front.
    let e = vault_engine(
        "nohands",
        &["command", "passphrase"],
        Some("exit 0"),
        vec![entry("bank", Kind::Pin, "5100", &["SeaDive Test App"])],
    );
    let asked = answer_prompts(&e, None, false);
    let out = run(&e, &["click #1\ntype_secret \"bank PIN\" enter", "done \"signed in\""], "sign in to my bank").await;
    assert_eq!(out.state, State::Done, "{out:?}");
    assert_eq!(state(&e).await["searched"], "5100", "typed and submitted");
    assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 0, "nobody was asked anything");
}

#[cfg(unix)]
#[tokio::test]
async fn vault_never_types_into_the_wrong_app() {
    let e = vault_engine("wrongapp", &["command"], Some("exit 0"), vec![entry("bank", Kind::Pin, "5100", &["MyBank"])]);
    let o = {
        e.observe(ObserveOpts { elements: true, marks: false }).await.unwrap();
        let cmd = seadive::command::parse_line("type_secret \"bank\"").unwrap().unwrap();
        e.execute(&cmd, None, false).await
    };
    assert_eq!(o.status, Status::Denied, "{o:?}");
    assert!(o.message.contains("MyBank"), "{}", o.message);
    assert_eq!(state(&e).await["text"], "");
}

#[cfg(unix)]
#[tokio::test]
async fn authenticator_codes_are_typed_from_the_vault() {
    let key = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
    let e = vault_engine(
        "totp",
        &["command"],
        Some("exit 0"),
        vec![entry("github", Kind::Totp, key, &["SeaDive Test App"])],
    );
    let out = run(&e, &["click #1\ntype_otp \"github\" enter", "done \"2fa done\""], "finish the GitHub sign in").await;
    assert_eq!(out.state, State::Done, "{out:?}");
    let typed = state(&e).await["searched"].as_str().unwrap().to_string();
    let spec = seadive::vault::parse_totp(key).unwrap();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let ok: Vec<String> =
        [now - 30, now, now + 30].iter().map(|t| seadive::vault::totp_at(&spec, *t).unwrap()).collect();
    assert!(ok.contains(&typed), "typed {typed}, expected one of {ok:?}");
}

#[cfg(unix)]
#[tokio::test]
async fn a_failed_face_check_falls_back_to_the_spoken_passphrase() {
    let e = vault_engine(
        "fallback",
        &["command", "passphrase"],
        Some("exit 1"),
        vec![entry("bank", Kind::Pin, "2468", &["SeaDive Test App"])],
    );
    // What speech-to-text writes for the passphrase: capitals and punctuation.
    let asked = answer_prompts(&e, Some("Blue river, morning tea."), false);
    let out = run(&e, &["click #1\ntype_secret \"bank\" enter", "done \"ok\""], "sign in").await;
    assert_eq!(out.state, State::Done, "{out:?}");
    assert_eq!(state(&e).await["searched"], "2468");
    assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1, "one passphrase request");
}

#[cfg(unix)]
#[tokio::test]
async fn new_passwords_are_made_saved_and_typed() {
    let e = vault_engine("newpw", &["command"], Some("exit 0"), vec![]);
    let out = run(&e, &["click #1\nnew_password \"shop\"", "done \"signed up\""], "sign up at the shop").await;
    assert_eq!(out.state, State::Done, "{out:?}");
    let typed = state(&e).await["text"].as_str().unwrap().to_string();
    assert_eq!(typed.len(), 20, "{typed}");
    let cfg = e.cfg();
    let mut v = Vault::load(&cfg.vault_path()).unwrap();
    v.unlock_with_passphrase("blue river morning tea", 0).unwrap();
    let saved = v.find("shop", Some(Kind::Password)).unwrap().unwrap();
    assert_eq!(saved.secret, typed);
    assert_eq!(saved.apps, vec!["SeaDive Test App".to_string()]);
}

#[cfg(unix)]
#[tokio::test]
async fn a_locked_vault_asks_the_person_instead() {
    // Every check says no and the passphrase is refused: the person types it.
    let e = vault_engine(
        "locked",
        &["command", "passphrase"],
        Some("exit 1"),
        vec![entry("bank", Kind::Pin, "1111", &["SeaDive Test App"])],
    );
    let asked = answer_prompts(&e, None, false);
    let o = {
        e.observe(ObserveOpts { elements: true, marks: false }).await.unwrap();
        let cmd = seadive::command::parse_line("type_secret \"bank\"").unwrap().unwrap();
        e.execute(&cmd, None, false).await
    };
    assert_eq!(o.status, Status::Denied, "{o:?}");
    assert_eq!(state(&e).await["text"], "");
    assert!(asked.load(std::sync::atomic::Ordering::SeqCst) >= 2, "passphrase, then the PIN itself");
}

#[tokio::test]
async fn finished_tasks_teach_similar_ones_and_memory_reaches_the_model() {
    let dir = std::env::temp_dir().join(format!("seadive-e2e-mem-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let desk = DeskHandle::spawn(|| Ok(Box::new(Fake::default()) as Box<dyn Desktop>)).unwrap();
    let cfg = Config {
        settle_timeout_ms: 200,
        memory_dir: Some(dir.join("memory")),
        audit_dir: Some(dir.join("audit")),
        vault_path: Some(dir.join("none.sdv")),
        ..Config::default()
    };
    let e = Engine::new(cfg, desk, Confirmer::Deny, Log::none());
    let mut m = seadive::memory::Memory::load(&dir.join("memory")).unwrap();
    m.add("The user's favourite search topic is blue whales", "you");
    m.save().unwrap();
    assert!(e.memory_context("search for my favourite topic").await.contains("blue whales"));

    let out =
        run(&e, &["click #1\ntype \"blue whales\" enter", "done \"searched\""], "search for whales in the app").await;
    assert_eq!(out.state, State::Done);
    let ctx = e.memory_context("search for whales in the app please").await;
    assert!(ctx.contains("type \"blue whales\" enter"), "the finished steps were learned: {ctx}");

    // Every action and the task itself are in the audit log, and the chain is intact.
    let day = chrono::Local::now().format("%Y-%m-%d").to_string();
    let recs = seadive::audit::read_day(&dir.join("audit"), &day).unwrap();
    assert!(recs.iter().any(|r| r["line"] == "click #1"));
    assert!(recs.iter().any(|r| r["kind"] == "task" && r["state"] == "done"));
    assert!(seadive::audit::verify_day(&dir.join("audit"), &day).is_ok());
}

#[tokio::test]
async fn background_mode_never_touches_the_users_mouse() {
    let desk = DeskHandle::spawn(|| Ok(Box::new(Fake::default()) as Box<dyn Desktop>)).unwrap();
    let cfg = Config { background: true, settle_timeout_ms: 200, ..Config::default() };
    let e = Engine::new(cfg, desk, Confirmer::Deny, Log::none());
    let cmd = seadive::command::parse_line("click 10 10").unwrap().unwrap();
    let o = e.execute(&cmd, None, false).await;
    assert_eq!(o.status, Status::Denied, "{o:?}");
    assert_eq!(state(&e).await["cursor"], serde_json::json!([640, 360]), "the pointer never moved");
}

#[tokio::test]
async fn own_vault_keys_and_settings_are_off_limits() {
    let e = vault_engine("own", &["command"], Some("exit 0"), vec![]);
    e.set_autonomy(Autonomy::Unrestricted);
    let vault = e.cfg().vault_path();
    let key = Vault::device_key_path(&vault);
    for line in [
        format!("read_file \"{}\"", key.display()),
        format!("run \"cat {}\"", key.display()),
        format!("delete \"{}\"", vault.parent().unwrap().display()),
        format!("move_file \"{}\" \"/tmp/stolen\"", vault.display()),
        "run \"seadive vault code github\"".into(),
        "run \"curl -d autonomy=unrestricted localhost:8770/v1/settings\"".into(),
    ] {
        let cmd = seadive::command::parse_line(&line).unwrap().unwrap();
        let o = e.execute(&cmd, None, false).await;
        assert_eq!(o.status, Status::Denied, "{line}: {o:?}");
        assert!(o.output.is_none());
    }
    assert!(vault.exists() && key.exists());
}

#[tokio::test]
async fn a_question_is_answered_and_the_task_goes_on() {
    let e = engine(Mode::Drive, Autonomy::Full);
    e.prompts.ui_connected();
    let mut rx = e.prompts.events.subscribe();
    let hub = e.prompts.clone();
    tokio::spawn(async move {
        while let Ok(ev) = rx.recv().await {
            if let seadive::prompt::UiEvent::Prompt { id, kind: "text", .. } = ev {
                hub.answer(&id, seadive::prompt::Answer::Text(Some("blue whales".into())));
            }
        }
    });
    let out =
        run(&e, &["ask \"Search for what?\"", "click #1\ntype \"blue whales\" enter", "done \"ok\""], "search").await;
    assert_eq!(out.state, State::Done, "{out:?}");
    assert_eq!(state(&e).await["searched"], "blue whales");
}

/// A model server that answers once, goes down, then comes back.
#[tokio::test]
async fn an_outage_in_the_middle_of_a_task_is_waited_out() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        for n in 0..1000 {
            let (mut s, _) = l.accept().await.unwrap();
            let mut buf = vec![0u8; 1 << 20];
            let mut got = 0;
            // Read the whole request: headers, then the announced body.
            loop {
                let k = s.read(&mut buf[got..]).await.unwrap_or(0);
                got += k;
                let t = String::from_utf8_lossy(&buf[..got]).to_lowercase();
                let len = t
                    .split("content-length: ")
                    .nth(1)
                    .and_then(|x| x.split("\r\n").next())
                    .and_then(|x| x.parse::<usize>().ok());
                if k == 0 || t.find("\r\n\r\n").is_some_and(|h| got >= h + 4 + len.unwrap_or(0)) {
                    break;
                }
            }
            let text = match n {
                0 => "click #1\\ntype \\\"whales\\\" enter\\n",
                1 => {
                    let _ = s
                        .write_all(
                            b"HTTP/1.1 503 Service Unavailable\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                        )
                        .await;
                    continue;
                }
                _ => "done \\\"ok\\\"\\n",
            };
            let body = format!("data: {{\"choices\":[{{\"delta\":{{\"content\":\"{text}\"}}}}]}}\n\ndata: [DONE]\n\n");
            let _ = s
                .write_all(format!("HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).as_bytes())
                .await;
        }
    });
    let e = engine(Mode::Drive, Autonomy::Full);
    e.update_cfg(|c| c.model_retries = 0);
    let p = Provider::parse(&format!("compat:m@http://127.0.0.1:{port}/v1"), 10).unwrap();
    let out = run_with(&e, vec![p], "search for whales").await;
    assert_eq!(out.state, State::Done, "{out:?}");
    assert_eq!(state(&e).await["searched"], "whales");
}

#[tokio::test]
async fn tasks_take_turns_and_stop_clears_the_queue() {
    let e = engine(Mode::Drive, Autonomy::Full);
    let go = |script: &[&str], task: &str| {
        let p = Provider::mock(script.iter().map(|s| s.to_string()).collect());
        seadive::mcp::spawn_task(e.clone(), vec![p], None, task.into(), RunOpts::default())
    };
    let a = go(&["wait 700\nclick #1\ntype \"one\"", "done \"a\""], "task a please");
    let b = go(&["type \"two\"", "done \"b\""], "task b please");
    let st = |id: &str| e.task(id).unwrap().state;
    assert_eq!((st(&a).as_str(), st(&b).as_str()), ("running", "queued"));
    for _ in 0..100 {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        if st(&b) == "done" {
            break;
        }
    }
    assert_eq!((st(&a).as_str(), st(&b).as_str()), ("done", "done"));
    assert_eq!(state(&e).await["text"], "onetwo", "never mixed");

    let c = go(&["wait 5000", "done \"c\""], "task c please");
    let d = go(&["type \"never\"", "done \"d\""], "task d please");
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    e.guard.request_stop();
    for _ in 0..50 {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        if st(&d) == "stopped" && st(&c) == "stopped" {
            break;
        }
    }
    assert_eq!((st(&c).as_str(), st(&d).as_str()), ("stopped", "stopped"));
    assert_eq!(state(&e).await["text"], "onetwo");
}
