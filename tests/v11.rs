//! What is new in 0.11: jobs that repeat without the AI, second tries, what it
//! learns about apps, videos, the timeline and connecting other programs.

use std::sync::Arc;

use seadive::agent::{self, RunOpts, State};
use seadive::config::Config;
use seadive::desk::{fake::Fake, DeskHandle, Desktop};
use seadive::engine::Engine;
use seadive::provider::Provider;
use seadive::safety::Confirmer;
use seadive::timing::Log;

/// One after the other: only the last films are kept.
static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn home() -> std::path::PathBuf {
    static H: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    H.get_or_init(|| {
        let d = std::env::temp_dir().join(format!("seadive-v11-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::env::set_var("SEADIVE_HOME", &d);
        d
    })
    .clone()
}

fn engine(name: &str) -> Arc<Engine> {
    let cfg = Config {
        settle_timeout_ms: 200,
        max_steps: 6,
        overlay: false,
        verify: false,
        memory_dir: Some(home().join(name)),
        workdir: Some(home()),
        ..Default::default()
    };
    let desk = DeskHandle::spawn(|| Ok(Box::new(Fake::default()) as Box<dyn Desktop>)).unwrap();
    Engine::new(cfg, desk, Confirmer::Deny, Log::none())
}

async fn run(e: &Arc<Engine>, script: &[&str], task: &str) -> (agent::Outcome, String) {
    let p = Provider::mock(script.iter().map(|s| s.to_string()).collect());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let o = agent::run(e, &[p], None, task, RunOpts::default(), "t", &tx).await;
    drop(tx);
    let mut log = String::new();
    while let Some(x) = rx.recv().await {
        log.push_str(&format!("{x:?}\n"));
    }
    (o, log)
}

async fn state(e: &Arc<Engine>) -> serde_json::Value {
    e.desk.run(|d| Ok(d.state())).await.unwrap()
}

#[tokio::test]
async fn a_known_job_is_repeated_and_only_checked() {
    let _one = ONE.lock().await;
    let first = ["click #1\ntype \"whales\"", "press enter", "done \"searched\""];
    let e = engine("again");
    let (o, log) = run(&e, &first, "Search for whales").await;
    assert_eq!((o.state, o.steps), (State::Done, 3), "{log}");
    // The same words on a fresh screen: the AI is asked once, to look at the result.
    let e = engine("again");
    let (o, log) = run(&e, &["done \"it is there\""], "search for whales.").await;
    assert_eq!((o.state, o.steps), (State::Done, 1), "{log}");
    assert_eq!(state(&e).await["searched"], "whales");
    assert!(log.contains("I did this before"), "{log}");
    // And it stays known.
    let e = engine("again");
    assert_eq!(run(&e, &["done \"ok\""], "Search for whales").await.0.steps, 1);
    // Other words are another job, and it can be turned off.
    let e = engine("again");
    assert!(!run(&e, &["done \"ok\""], "search for sharks").await.1.contains("I did this before"));
    e.update_cfg(|c| c.repeat_known = false);
    assert!(!run(&e, &["done \"ok\""], "Search for whales").await.1.contains("I did this before"));
}

#[tokio::test]
async fn a_job_that_reads_or_answers_is_done_fresh_every_time() {
    let _one = ONE.lock().await;
    let e = engine("fresh");
    run(&e, &["click #1", "answer \"three\"\ndone \"told you\""], "how many whales are there").await;
    let (_, log) = run(&e, &["done \"ok\""], "how many whales are there").await;
    assert!(!log.contains("I did this before"), "{log}");
}

#[tokio::test]
async fn a_known_job_that_broke_goes_back_to_the_ai() {
    let _one = ONE.lock().await;
    let e = engine("broken");
    let step = seadive::skills::Step::Click {
        name: "Gone".into(),
        role: "button".into(),
        window: String::new(),
        x: 0.5,
        y: 0.5,
        double: false,
        right: false,
    };
    e.learn("press it", vec!["click #9".into()], vec![step]).await;
    let (o, log) = run(&e, &["click #2", "done \"ok\""], "press it").await;
    assert!(o.state == State::Done && log.contains("is different today"), "{log}");
    assert!(e.known("press it").await.is_none(), "the old way is forgotten");
}

#[tokio::test]
async fn a_click_beside_the_button_gets_a_second_try() {
    let _one = ONE.lock().await;
    // The search field ends at 800 and 176: this is a few pixels below it.
    let e = engine("beside");
    let (_, log) =
        run(&e, &["click 300 184 \"Search field\"\ntype \"x\"", "type \"hello\"", "done \"ok\""], "type hello").await;
    assert!(log.contains("nothing happened; trying"), "{log}");
    assert_eq!(state(&e).await["text"], "hello", "{log}");
    // Beside Send it is not tried again: that could send twice.
    let e = engine("beside2");
    let (_, log) = run(&e, &["click 1100 184 \"send button\"", "done \"ok\""], "send it").await;
    assert!(!log.contains("nothing happened; trying"), "{log}");
    assert_eq!(state(&e).await["sent"], 0);
}

#[test]
fn an_answer_is_not_lost_when_the_line_closes() {
    use std::io::Write;
    for _ in 0..6 {
        let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_seadive"))
            .args(["--fake", "mcp"])
            .env("SEADIVE_HOME", home().join("mcp"))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        // The line closes with the last letter of the question.
        c.stdin.take().unwrap().write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n").unwrap();
        let o = c.wait_with_output().unwrap();
        let (a, b) = (String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        assert!(a.contains("screen_act"), "{:?} said {a:?} and {b:?}", o.status);
    }
}

#[tokio::test]
async fn sending_is_never_repeated_without_the_ai() {
    let _one = ONE.lock().await;
    // The first time it is allowed; the job is still not kept for repeating.
    let e = engine("send");
    e.update_cfg(|c| c.autonomy = seadive::safety::Autonomy::Unrestricted);
    let (o, log) = run(&e, &["click #3 \"Send\"", "done \"sent\""], "send it now").await;
    assert_eq!((o.state, state(&e).await["sent"].as_i64()), (State::Done, Some(1)), "{log}");
    assert!(e.known("send it now").await.is_none());
}

#[tokio::test]
async fn nearly_the_same_words_are_another_job() {
    let _one = ONE.lock().await;
    let e = engine("words");
    let step = seadive::skills::Step::Type { text: "x".into() };
    e.learn("email ali.khan@x.com the report", vec!["type \"x\"".into()], vec![step]).await;
    assert!(e.known("Email ali.khan@x.com the report!").await.is_some());
    for t in ["email ali_khan@x.com the report", "email ali khan@x.com the report"] {
        assert!(e.known(t).await.is_none(), "{t}");
    }
}

#[test]
fn it_learns_what_buttons_do() {
    let mut m = seadive::memory::Memory::load(&home().join("apps")).unwrap();
    m.saw("Notepad", "File", "", true);
    assert!(m.about_app("Notepad").is_empty(), "nothing worth telling yet");
    m.saw("Notepad", "Page setup", "Page Setup", true);
    m.saw("Notepad", "Old thing", "", false);
    m.saw("Notepad", "Old thing", "", false);
    m.save().unwrap();
    let m = seadive::memory::Memory::load(&home().join("apps")).unwrap();
    let t = m.about_app("Notepad");
    assert!(t.contains("\"Page setup\" opens \"Page Setup\"") && t.contains("did nothing the last 2 times"), "{t}");
    assert!(m.about_app("Paint").is_empty());
}

#[tokio::test]
async fn one_change_can_be_put_back_alone() {
    let _one = ONE.lock().await;
    home();
    let d = std::env::temp_dir().join(format!("seadive-timeline-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let e = engine("timeline");
    let (a, b) = (d.join("a.txt"), d.join("b.txt"));
    std::fs::write(&a, "old").unwrap();
    let script = format!("write_file \"{}\" \"new\"\nwrite_file \"{}\" \"b\"\ndone \"ok\"", a.display(), b.display());
    let (o, log) = run(&e, &[&script.replace('\\', "/")], "write two notes").await;
    assert_eq!(o.state, State::Done, "{log}");
    let t = seadive::undo::timeline();
    let t = t.iter().find(|t| t["id"] == "t").unwrap_or_else(|| panic!("{t:?} {log}"));
    let c = t["changes"].as_array().unwrap();
    assert_eq!((c[0]["what"].as_str(), c[1]["what"].as_str()), (Some("made"), Some("changed")), "{c:?}");
    seadive::undo::undo_one("t", c[1]["n"].as_u64().unwrap() as usize).unwrap();
    assert_eq!((std::fs::read_to_string(&a).unwrap().as_str(), b.exists()), ("old", true));
    assert!(seadive::undo::undo_one("t", 9).is_err());
    // The job is there as a film, with what was done in plain words.
    let f = seadive::film::index("t").unwrap();
    assert!(f.to_string().contains("Writing the file a.txt"), "{f}");
    assert!(seadive::film::picture("t", 0).unwrap().starts_with(&[0xff, 0xd8]));
}
