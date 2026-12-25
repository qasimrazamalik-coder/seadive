//! What came with 0.9: undo, skills, teaching by showing, split jobs, live talk,
//! phone answers, updates, long pages and steps without a picture.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::State as S;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use seadive::agent::{self, RunOpts, State};
use seadive::config::Config;
use seadive::desk::{fake::Fake, DeskHandle, Desktop};
use seadive::engine::Engine;
use seadive::provider::Provider;
use seadive::safety::{Autonomy, Confirmer};
use seadive::skills::{Skill, Step};
use seadive::timing::Log;
use serde_json::{json, Value};
use tokio::sync::mpsc;

/// These tests share one data folder, so one hidden browser at a time.
static HIDDEN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// One data folder for all tests in this file.
fn home() -> std::path::PathBuf {
    static ONCE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    ONCE.get_or_init(|| {
        let h = std::env::temp_dir().join(format!("seadive-v09-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&h);
        std::fs::create_dir_all(&h).unwrap();
        std::env::set_var("SEADIVE_HOME", &h);
        h
    })
    .clone()
}

fn engine(cfg: Config) -> Arc<Engine> {
    home();
    let desk = DeskHandle::spawn(|| Ok(Box::new(Fake::default()) as Box<dyn Desktop>)).unwrap();
    let vault_path = Some(std::env::temp_dir().join("seadive-no-vault-here.sdv"));
    let cfg = Config { settle_timeout_ms: 200, vault_path, autonomy: Autonomy::Full, ..cfg };
    Engine::new(cfg, desk, Confirmer::Deny, Log::none())
}

async fn run(e: &Arc<Engine>, planners: &[Provider], task: &str, id: &str, o: RunOpts) -> (agent::Outcome, String) {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let log = tokio::spawn(async move {
        let mut s = String::new();
        while let Some(ev) = rx.recv().await {
            s.push_str(&format!("{ev:?}\n"));
        }
        s
    });
    let o = agent::run(e, planners, None, task, RunOpts { max_steps: Some(8), ..o }, id, &tx).await;
    drop(tx);
    (o, log.await.unwrap())
}

fn mock(script: &[&str]) -> Provider {
    Provider::mock(script.iter().map(|s| s.to_string()).collect())
}

async fn serve(app: Router) -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await });
    format!("http://{at}")
}

/// A model that answers by what it is asked.
type Asked = Arc<Mutex<Vec<Value>>>;
async fn model(answer: impl Fn(&str) -> String + Send + Sync + 'static) -> (Provider, Asked) {
    let asked: Asked = Arc::default();
    let st = (Arc::new(answer) as Arc<dyn Fn(&str) -> String + Send + Sync>, asked.clone());
    type St = (Arc<dyn Fn(&str) -> String + Send + Sync>, Asked);
    async fn chat(S((f, asked)): S<St>, Json(b): Json<Value>) -> Response {
        if b["logprobs"] == true {
            return StatusCode::BAD_REQUEST.into_response();
        }
        let q = format!("{}\n{}", b["messages"][0]["content"].as_str().unwrap_or(""), b["messages"][1]["content"]);
        asked.lock().unwrap().push(b.clone());
        let r = f(&q);
        if b["stream"] == true {
            let d = json!({"choices": [{"delta": {"content": r}}]});
            return ([("content-type", "text/event-stream")], format!("data: {d}\n\ndata: [DONE]\n\n")).into_response();
        }
        Json(json!({"choices": [{"message": {"content": r}}]})).into_response()
    }
    let url = serve(Router::new().route("/v1/chat/completions", post(chat)).with_state(st)).await;
    (Provider::parse(&format!("compat:m@{url}/v1"), 10).unwrap(), asked)
}

#[tokio::test]
async fn undo_puts_every_file_back() {
    let dir = home().join("undo-work");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("old.txt"), "before").unwrap();
    std::fs::write(dir.join("move-me.txt"), "m").unwrap();
    std::fs::write(dir.join("gone.txt"), "precious").unwrap();
    std::fs::write(dir.join("touched.txt"), "a").unwrap();
    let e = engine(Config { workdir: Some(dir.clone()), ..Default::default() });
    let p = mock(&[
        "write_file \"old.txt\" \"after\"\nwrite_file \"new/deep/file.txt\" \"x\"",
        "move_file \"move-me.txt\" \"sorted/moved.txt\"\ndelete \"gone.txt\"",
        "write_file \"touched.txt\" \"b\"",
        "done \"ok\"",
    ]);
    let (o, log) = run(&e, &[p], "change files", "undo-1", RunOpts::default()).await;
    assert_eq!(o.state, State::Done, "{log}");
    assert_eq!(std::fs::read_to_string(dir.join("old.txt")).unwrap(), "after", "{log}");
    assert!(!dir.join("gone.txt").exists() && dir.join("sorted/moved.txt").exists());
    assert!(seadive::undo::count("undo-1") >= 5);
    // Something you changed afterwards is yours.
    std::fs::write(dir.join("touched.txt"), "mine").unwrap();
    let said = seadive::undo::undo("undo-1").unwrap();
    let read = |f: &str| std::fs::read_to_string(dir.join(f)).unwrap();
    assert_eq!(
        (read("old.txt").as_str(), read("gone.txt").as_str(), read("move-me.txt").as_str()),
        ("before", "precious", "m"),
        "{said}"
    );
    assert_eq!(read("touched.txt"), "mine");
    assert!(said.contains("changed after the task"), "{said}");
    assert!(!dir.join("new").exists() && !dir.join("sorted").exists(), "{said}");
    assert!(seadive::undo::undo("undo-1").is_err(), "only once");
}

#[tokio::test]
async fn text_steps_go_without_a_picture_and_to_the_quick_model() {
    let dir = home().join("text-work");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("n.txt"), "the code is 4711").unwrap();
    let (main, asked_main) =
        model(|q| if q.contains("STEP 1") { "read_file \"n.txt\"".into() } else { "done \"main\"".into() }).await;
    let (quick, asked_quick) = model(|_| "answer \"4711\"\ndone \"quick\"".into()).await;
    let spec = format!("compat:{}@{}", quick.model, quick.base_url);
    let e = engine(Config { workdir: Some(dir), cheap: Some(spec), ..Default::default() });
    let (o, log) = run(&e, &[main], "what is the code in n.txt", "t1", RunOpts::default()).await;
    assert_eq!((o.state, o.summary.as_str()), (State::Done, "quick"), "{log}");
    let has_picture = |v: &Value| v["messages"].to_string().contains("image_url");
    assert!(has_picture(&asked_main.lock().unwrap()[0]));
    let q = asked_quick.lock().unwrap();
    assert!(!has_picture(&q[0]) && q[0]["messages"].to_string().contains("4711"));
}

#[tokio::test]
async fn shown_steps_repeat_without_any_ai() {
    let e = engine(Config::default());
    let click = |name: &str, role: &str| Step::Click {
        name: name.into(),
        role: role.into(),
        window: String::new(),
        x: 0.3,
        y: 0.2,
        double: false,
        right: false,
    };
    let steps =
        vec![click("Search", "edit"), Step::Type { text: "blue whales".into() }, Step::Press { keys: "enter".into() }];
    let (o, log) = run(&e, &[], "repeat", "r1", RunOpts { replay: Some(steps.clone()), ..Default::default() }).await;
    assert_eq!(o.state, State::Done, "{log}");
    let s = e.desk.run(|d| Ok(d.state())).await.unwrap();
    assert_eq!(s["searched"], "blue whales", "{log}");
    // A button that is gone: the AI takes over, and knows what was done.
    let e = engine(Config::default());
    let (p, asked) = model(|_| "done \"I finished it\"".into()).await;
    let steps = vec![click("Search", "edit"), click("No such button", "button")];
    let (o, log) = run(&e, &[p], "repeat", "r2", RunOpts { replay: Some(steps), ..Default::default() }).await;
    assert_eq!(o.summary, "I finished it", "{log}");
    assert!(asked.lock().unwrap().iter().any(|a| a["messages"].to_string().contains("steps 1 to 1")));
}

#[tokio::test]
async fn your_own_skills_are_saved_run_and_deleted() {
    home();
    let s = Skill {
        name: "Weekly report!".into(),
        steps: vec![Step::Type { text: "{text1}".into() }],
        fields: vec![seadive::skills::Field { key: "text1".into(), label: "What".into(), default: "a".into() }],
        ..Default::default()
    };
    let a = seadive::skills::save(s.clone()).unwrap();
    let b = seadive::skills::save(s).unwrap();
    assert_eq!((a.id.as_str(), b.id.as_str()), ("weekly-report", "weekly-report-2"));
    let k = seadive::skills::get("weekly-report").unwrap();
    let v = BTreeMap::from([("text1".to_string(), "week 52".to_string())]);
    assert_eq!(k.filled(&v).unwrap(), [Step::Type { text: "week 52".into() }]);
    assert!(k.as_task(&v).unwrap().contains("type \"week 52\""));
    seadive::skills::remove("weekly-report").unwrap();
    assert!(seadive::skills::get("weekly-report").is_err());
    assert!(seadive::skills::remove("sort-files").is_err(), "built-in ones stay");
    assert!(seadive::skills::remove("../config").is_err());
}

async fn finished(e: &Engine, id: &str) -> seadive::engine::TaskRecord {
    for _ in 0..600 {
        if let Some(r) = e.task(id).filter(|r| r.ended_ms.is_some()) {
            return r;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{:?}", e.task(id));
}

#[tokio::test]
async fn a_big_job_is_split_and_put_together() {
    if seadive::browser::find_browser().is_none() {
        return;
    }
    let _one = HIDDEN.lock().await;
    let e = engine(Config { parallel: 2, ..Config::default() });
    let (p, _) = model(|q| {
        if q.contains("You split a job") {
            "part: count the blue shops\npart: count the red shops\npart: count the green shops".into()
        } else if q.contains("Several workers did parts") {
            assert!(q.contains("7 blue") && q.contains("8 red") && q.contains("9 green"), "{q}");
            "24 shops in all".into()
        } else {
            let c = if q.contains("blue shops") {
                "7 blue"
            } else if q.contains("red shops") {
                "8 red"
            } else {
                "9 green"
            };
            format!("write_file \"{c}.txt\" \"x\"\nanswer \"{c}\"\ndone \"counted\"")
        }
    })
    .await;
    let id = seadive::team::spawn(e.clone(), vec![p.clone()], "count all shops".into(), RunOpts::default());
    let r = finished(&e, &id).await;
    assert_eq!((r.state.as_str(), r.result.as_str()), ("done", "24 shops in all"), "{r:?}");
    let kids = e.tasks.lock().unwrap().values().filter(|t| t.parent.as_deref() == Some(id.as_str())).count();
    assert_eq!(kids, 3, "three parts, two at a time");
    // What the workers changed is undone with the job.
    assert_eq!(seadive::undo::count(&id), 3);
    seadive::undo::undo(&id).unwrap();
    // Stopping the job stops its workers.
    let (slow, _) =
        model(|q| if q.contains("You split") { "part: aaaa\npart: bbbb".into() } else { "wait 60000".into() }).await;
    let id = seadive::team::spawn(e.clone(), vec![slow], "slow".into(), RunOpts::default());
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(e.stop_task(&id));
    assert_eq!(finished(&e, &id).await.state, "stopped");
    let left = || e.tasks.lock().unwrap().values().filter(|t| t.ended_ms.is_none()).count();
    for _ in 0..300 {
        if left() == 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{} still running", left());
}

#[tokio::test]
async fn background_tasks_share_a_sign_in_but_not_tabs() {
    if seadive::browser::find_browser().is_none() {
        return;
    }
    async fn page(h: axum::http::HeaderMap) -> Response {
        let c = h.get("cookie").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        let b = format!("<title>t</title><p>cookie is {c}</p><a href='/x' target=_blank>Open new</a>");
        ([("set-cookie", "who=sana; Max-Age=9999"), ("content-type", "text/html")], b).into_response()
    }
    let url = serve(Router::new().route("/", get(page)).route("/x", get(page))).await;
    let _one = HIDDEN.lock().await;
    let e = engine(Config { parallel: 2, ..Config::default() });
    let go = |script: Vec<String>| {
        let p = Provider::mock(script);
        seadive::mcp::spawn_task(
            e.clone(),
            vec![p],
            None,
            "x".into(),
            RunOpts { alongside: true, ..Default::default() },
        )
    };
    let first = go(vec![format!("browser_open \"{url}\""), "done \"in\"".into()]);
    let r = finished(&e, &first).await;
    assert_eq!(r.state, "done", "{:?}", r);
    // Two at once: both are signed in, and each sees only its own tabs.
    let s = |_: usize| {
        vec![
            format!("browser_open \"{url}\"\nbrowser_read"),
            "browser_click \"Open new\"".into(),
            "browser_tabs".into(),
            "wait 1500".into(),
            "done \"ok\"".into(),
        ]
    };
    let (a, b) = (go(s(0)), go(s(1)));
    let (ra, rb) = (finished(&e, &a).await, finished(&e, &b).await);
    for r in [ra, rb] {
        let log = r.log.join("\n");
        assert_eq!(r.state, "done", "{log}");
        assert!(log.contains("opened a new tab") && log.contains("2 tab(s)"), "{log}");
    }
    let cookies = home().join(seadive::engine::HIDDEN_PROFILE);
    assert!(cookies.exists());
}

#[tokio::test]
async fn long_pages_come_in_parts_and_can_be_searched() {
    if seadive::browser::find_browser().is_none() {
        return;
    }
    let mut body = String::from("<title>Long</title><nav><a href=/a>Home</a><a href=/b>About</a></nav>");
    for i in 0..9 {
        body.push_str(&format!("<h2>Section {i}</h2>"));
        for j in 0..20 {
            body.push_str(&format!("<p>Row {i}-{j} <button>Buy item {i}-{j}</button></p>"));
        }
    }
    body.push_str("<h2>Contact</h2><p>Our fax is 0992-1234</p>");
    let html = body.clone();
    let url = serve(Router::new().route("/", get(move || async move { axum::response::Html(html) }))).await;
    let mut b = seadive::browser::Browser::new(9741, true, None, home().join("long-profile"));
    b.open(&url).await.unwrap();
    let one = b.read(1, 5000).await.unwrap();
    assert!(one.contains("part 1 of 4") && one.contains("-- menu") && one.contains("-- Section 0"), "{one}");
    assert!(!one.contains("button \"Buy item 8-19\""), "{one}");
    let last = b.read(4, 5000).await.unwrap();
    assert!(last.contains("Buy item 8-19\""), "{last}");
    let f = b.search("buy item 8-19").await.unwrap();
    let n = f.split("] button").next().unwrap().rsplit('[').next().unwrap().to_string();
    assert!(b.locate(&format!("[{n}]")).await.unwrap().desc.contains("8-19"), "{f}");
    assert!(b.search("fax").await.unwrap().contains("0992-1234"));
    assert!(b.search("zebra").await.unwrap().contains("not on this page"));
    b.leave().await;
}

#[tokio::test]
async fn typing_into_a_page_never_only_pretends() {
    if seadive::browser::find_browser().is_none() {
        return;
    }
    let html = "<label>Day <input type=date id=d></label><label>Level <input type=range min=1 max=10 id=r></label><label>City <select id=c><option>Lahore<option>Karachi</select></label><label>Fixed <input readonly id=f></label><label>Name <input id=n></label>";
    let url = serve(Router::new().route("/", get(move || async move { axum::response::Html(html) }))).await;
    let mut b = seadive::browser::Browser::new(0, true, None, home().join("type-profile"));
    b.open(&url).await.unwrap();
    let mut put = async |field: &str, text: &str| {
        let at = b.locate(field).await.unwrap();
        b.type_into(&at, text, false).await
    };
    put("Day", "1995-03-04").await.unwrap();
    put("Level", "7").await.unwrap();
    put("Name", "سنا").await.unwrap();
    assert!(put("Day", "4 March").await.unwrap_err().to_string().contains("2026-03-31"));
    assert!(put("Fixed", "x").await.unwrap_err().to_string().contains("locked"));
    put("Day", "1995-03-04").await.unwrap();
    b.select("City", "Karachi").await.unwrap();
    let page = b.read(1, 2000).await.unwrap();
    for want in ["1995-03-04", "value \"7\"", "سنا", "chosen \"Karachi\""] {
        assert!(page.contains(want), "{want}: {page}");
    }
    b.leave().await;
}

#[tokio::test]
async fn a_field_that_takes_no_text_says_so_and_changes_nothing() {
    if seadive::browser::find_browser().is_none() {
        return;
    }
    let html = "<label>First <input id=a value=keep></label><label>Agree <input type=checkbox id=c></label><label>Off <input id=o disabled></label>
        <button id=b onclick=\"document.title='pressed'\">Send</button><label>Level <input type=range min=1 max=10 value=5 id=r></label>
        <div style=position:relative><label>Under <input id=u></label><div style='position:absolute;inset:0;background:red'></div></div>
        <input id=k1 maxlength=1 aria-label='Code 1' oninput='k2.focus()'><input id=k2 maxlength=1 aria-label='Code 2'>";
    let url = serve(Router::new().route("/", get(move || async move { axum::response::Html(html) }))).await;
    let mut b = seadive::browser::Browser::new(0, true, None, home().join("honest-profile"));
    b.open(&url).await.unwrap();
    let at = b.locate("First").await.unwrap();
    b.type_into(&at, "one", false).await.unwrap();
    for (field, text) in [("Agree", "x"), ("Off", "x"), ("Send", "x"), ("Under", "x"), ("Level", "99")] {
        let at = b.locate(field).await.unwrap();
        assert!(b.type_into(&at, text, false).await.is_err(), "{field}");
    }
    let at = b.locate("Code 1").await.unwrap();
    b.type_into(&at, "4", false).await.unwrap();
    let page = b.read(1, 2000).await.unwrap();
    for want in ["value \"one\"", "not checked", "value \"5\"", "value \"4\"", "page: \n"] {
        assert!(page.contains(want), "{want}: {page}");
    }
    assert!(b.open("http://127.0.0.1:1/").await.unwrap_err().to_string().contains("did not open"));
    b.leave().await;
}

#[tokio::test]
async fn stop_works_while_the_ai_checks_itself() {
    let (p, _) =
        model(|q| if q.contains("STEP 1") { "click 300 148 \"Search\"".into() } else { "done \"x\"".into() }).await;
    let slow = Router::new()
        .route("/v1/chat/completions", post(|| async { tokio::time::sleep(Duration::from_secs(30)).await }));
    let judge = Provider::parse(&format!("compat:j@{}/v1", serve(slow).await), 40).unwrap();
    let e = engine(Config { verify: true, ..Default::default() });
    let d = seadive::decider::Decider { provider: judge };
    let id = seadive::mcp::spawn_task(e.clone(), vec![p], Some(d), "x".into(), RunOpts::default());
    tokio::time::sleep(Duration::from_secs(3)).await;
    let t = std::time::Instant::now();
    assert!(e.stop_task(&id));
    assert_eq!(finished(&e, &id).await.state, "stopped");
    assert!(t.elapsed() < Duration::from_secs(3));
}

#[tokio::test]
async fn stop_works_while_the_ai_thinks() {
    let slow = Router::new()
        .route("/v1/chat/completions", post(|| async { tokio::time::sleep(Duration::from_secs(30)).await }));
    let url = serve(slow).await;
    let p = Provider::parse(&format!("compat:m@{url}/v1"), 40).unwrap();
    let e = engine(Config { parallel: 1, ..Default::default() });
    let one = seadive::mcp::spawn_task(e.clone(), vec![p.clone()], None, "x".into(), RunOpts::default());
    let job = seadive::team::spawn(e.clone(), vec![p], "y".into(), RunOpts::default());
    tokio::time::sleep(Duration::from_millis(600)).await;
    let t = std::time::Instant::now();
    assert!(e.stop_task(&one) && e.stop_task(&job));
    assert_eq!((finished(&e, &one).await.state, finished(&e, &job).await.state), ("stopped".into(), "stopped".into()));
    assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
}

#[tokio::test]
async fn a_weak_cheap_model_and_long_forms() {
    let dir = home().join("weak-work");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("n.txt"), "4711").unwrap();
    let (main, asked) = model(|q| {
        if q.contains("STEP 1") {
            "read_file \"n.txt\"".into()
        } else if q.contains("only the lines before") {
            "write_file \"f8.txt\" \"x\"\ndone \"all\"".into()
        } else {
            let l: Vec<String> = (0..9).map(|i| format!("write_file \"f{i}.txt\" \"x\"")).collect();
            format!("<think>write_file \"bad.txt\" \"x\"</think>{}", l.join("\n"))
        }
    })
    .await;
    let (weak, _) = model(|_| "I think so".into()).await;
    let cheap = Some(format!("compat:{}@{}", weak.model, weak.base_url));
    let e = engine(Config { workdir: Some(dir.clone()), cheap, ..Default::default() });
    let (o, log) = run(&e, &[main], "write files", "weak-1", RunOpts::default()).await;
    assert_eq!((o.state, o.summary.as_str()), (State::Done, "all"), "{log}");
    assert!(log.contains("going on without it") && asked.lock().unwrap().len() >= 3, "{log}");
    assert!((0..9).all(|i| dir.join(format!("f{i}.txt")).exists()) && !dir.join("bad.txt").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn undo_and_links_and_failures() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let dir = home().join("link-work");
    std::fs::create_dir_all(dir.join("folder")).unwrap();
    std::fs::create_dir_all(dir.join("locked")).unwrap();
    std::fs::write(dir.join("real.txt"), "old").unwrap();
    std::fs::write(dir.join("locked/a.txt"), "old").unwrap();
    symlink(dir.join("real.txt"), dir.join("link.txt")).unwrap();
    symlink(dir.join("real.txt"), dir.join("link2.txt")).unwrap();
    symlink("../real.txt", dir.join("folder/inner")).unwrap();
    let e = engine(Config { workdir: Some(dir.clone()), ..Default::default() });
    let p = mock(&["write_file \"link.txt\" \"new\"\ndelete \"link2.txt\"\ndelete \"folder\"", "done \"ok\""]);
    run(&e, &[p], "x", "link-1", RunOpts::default()).await;
    let is_link = |f: &str| dir.join(f).symlink_metadata().is_ok_and(|m| m.is_symlink());
    assert!(!is_link("link2.txt") && dir.join("real.txt").exists());
    let said = seadive::undo::undo("link-1").unwrap();
    assert_eq!(std::fs::read_to_string(dir.join("real.txt")).unwrap(), "old", "{said}");
    assert!(is_link("link.txt") && is_link("link2.txt") && is_link("folder/inner"), "{said}");
    // The copies are for your eyes only.
    let mode = std::fs::metadata(seadive::undo::dir()).unwrap().permissions().mode();
    assert_eq!(mode & 0o077, 0);
    // A restore that fails keeps the copy, so it can be tried again.
    let p = mock(&["write_file \"locked/a.txt\" \"new\"", "done \"ok\""]);
    run(&e, &[p], "x", "lock-1", RunOpts::default()).await;
    let block = dir.join("locked/.a.txt.seadive-undo");
    std::fs::create_dir_all(block.join("x")).unwrap();
    let said = seadive::undo::undo("lock-1").unwrap();
    assert!(said.contains("press Undo again"), "{said}");
    let _ = std::fs::remove_dir_all(&block);
    seadive::undo::undo("lock-1").unwrap();
    assert_eq!(std::fs::read_to_string(dir.join("locked/a.txt")).unwrap(), "old");
}

#[tokio::test]
async fn a_dead_link_is_not_the_end_of_a_task() {
    if seadive::browser::find_browser().is_none() {
        return;
    }
    let _one = HIDDEN.lock().await;
    let url = serve(Router::new().route("/", get(|| async { axum::response::Html("<p>alive</p>") }))).await;
    // This one over a port, as the setting still allows.
    let e = engine(Config { browser_port: 9791, ..Config::default() });
    let p = mock(&["browser_open \"http://127.0.0.1:1/\"", &format!("browser_open \"{url}\""), "done \"ok\""]);
    let id = seadive::mcp::spawn_task(
        e.clone(),
        vec![p],
        None,
        "x".into(),
        RunOpts { alongside: true, ..Default::default() },
    );
    let r = finished(&e, &id).await;
    let log = r.log.join("\n");
    assert!(r.state == "done" && log.contains("did not open") && log.contains("opened http"), "{log}");
}

#[tokio::test]
async fn a_stuck_file_keeps_its_first_version() {
    let dir = home().join("stuck-work");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "original").unwrap();
    let e = engine(Config { workdir: Some(dir.clone()), ..Default::default() });
    let p = mock(&["write_file \"a.txt\" \"one\"", "write_file \"a.txt\" \"two\"", "done \"ok\""]);
    run(&e, &[p], "x", "stuck-1", RunOpts::default()).await;
    let block = dir.join(".a.txt.seadive-undo");
    std::fs::create_dir_all(block.join("x")).unwrap();
    seadive::undo::undo("stuck-1").unwrap();
    let _ = std::fs::remove_dir_all(&block);
    let said = seadive::undo::undo("stuck-1").unwrap();
    assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "original", "{said}");
}

/// A stand-in for ntfy: keeps what was sent and hands out answers.
#[tokio::test]
async fn the_phone_hears_and_answers() {
    let sent: Asked = Arc::default();
    let queue: Arc<Mutex<VecDeque<String>>> = Arc::default();
    let (s1, q1) = (sent.clone(), queue.clone());
    let app = Router::new()
        .route(
            "/",
            post(move |Json(v): Json<Value>| async move {
                s1.lock().unwrap().push(v);
                "{}"
            }),
        )
        .route(
            "/{topic}/json",
            get(move || {
                let q = q1.clone();
                async move {
                    let st = futures_util::stream::unfold(q, |q| async move {
                        loop {
                            tokio::time::sleep(Duration::from_millis(50)).await;
                            let m = q.lock().unwrap().pop_front();
                            if let Some(m) = m {
                                let l = json!({"event": "message", "message": m}).to_string() + "\n";
                                return Some((Ok::<_, std::io::Error>(l), q));
                            }
                        }
                    });
                    axum::body::Body::from_stream(st).into_response()
                }
            }),
        );
    let url = serve(app).await;
    let cfg = Config {
        phone_alerts: Some(format!("{url}/seadive-0123456789abcdef")),
        phone_answers: true,
        phone_after_s: 0,
        ..Default::default()
    };
    let e = engine(cfg);
    tokio::spawn(seadive::notify::run_forever(e.clone()));
    tokio::time::sleep(Duration::from_millis(700)).await;
    let wait = async |n: usize| {
        for _ in 0..100 {
            if sent.lock().unwrap().len() >= n {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        sent.lock().unwrap().last().cloned().unwrap()
    };
    let hub = e.prompts.clone();
    let t = tokio::spawn(async move { hub.confirm("send the email").await });
    let m = wait(1).await;
    assert_eq!(m["topic"], "seadive-0123456789abcdef");
    // A plain "yes" is not enough; the button's own message is.
    queue.lock().unwrap().push_back("yes".into());
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(!t.is_finished());
    queue.lock().unwrap().push_back(m["actions"][0]["body"].as_str().unwrap().into());
    assert!(tokio::time::timeout(Duration::from_secs(5), t).await.unwrap().unwrap());
    // A payment is announced, but only the computer can say yes to it.
    e.prompts.ui_connected();
    let hub = e.prompts.clone();
    let t = tokio::spawn(async move { hub.confirm_here("pay 5000").await });
    let m = wait(2).await;
    assert!(m["actions"].is_null(), "{m}");
    let (id, _) = e.prompts.open_questions()[0].clone();
    assert_eq!(e.prompts.open_events().len(), 1);
    queue.lock().unwrap().push_back(format!("{id} yes"));
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(!t.is_finished());
    e.prompts.answer(&id, seadive::prompt::Answer::Confirm(false));
    assert!(!t.await.unwrap());
    // A password is announced but can never be answered from there.
    let hub = e.prompts.clone();
    let t = tokio::spawn(async move { hub.secret("PIN for the bank").await.is_some() });
    let m = wait(3).await;
    assert!(m["actions"].is_null() && !m.to_string().contains("bank"), "{m}");
    let id = e.prompts.open_questions()[0].0.clone();
    queue.lock().unwrap().push_back(format!("{id} 1234"));
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(!t.is_finished());
    e.prompts.answer(&id, seadive::prompt::Answer::Secret(None));
    assert!(!t.await.unwrap());
    let id = seadive::mcp::spawn_task(
        e.clone(),
        vec![mock(&["done \"all sorted\""])],
        None,
        "sort".into(),
        RunOpts::default(),
    );
    finished(&e, &id).await;
    assert!(wait(4).await["message"].as_str().unwrap().contains("all sorted"));
}

#[tokio::test]
async fn an_update_is_checked_before_it_replaces_anything() {
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return;
    }
    let dir = home().join("update");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("seadive"), "new program").unwrap();
    let name = "seadive-x86_64-unknown-linux-gnu.tar.gz";
    let ok = std::process::Command::new("tar").args(["-czf", name, "seadive"]).current_dir(&dir).status().unwrap();
    assert!(ok.success());
    let data = std::fs::read(dir.join(name)).unwrap();
    use sha2::Digest;
    let good: String = sha2::Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
    let sum = Arc::new(Mutex::new("0".repeat(64)));
    let s2 = sum.clone();
    use ed25519_dalek::Signer;
    let key = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
    use base64::Engine as _;
    std::env::set_var(
        "SEADIVE_RELEASE_KEY",
        base64::engine::general_purpose::STANDARD.encode(key.verifying_key().as_bytes()),
    );
    let sign = |version: &str, sum: &str| -> Vec<u8> {
        key.sign(format!("SeaDive {version}\n{sum}  {name}\n").as_bytes()).to_bytes().to_vec()
    };
    let sig = Arc::new(Mutex::new(Vec::new()));
    let g2 = sig.clone();
    let app = Router::new()
        .route("/f", get(move || async move { data }))
        .route("/s", get(move || async move { format!("{}  {name}\n", s2.lock().unwrap()) }))
        .route("/g", get(move || async move { g2.lock().unwrap().clone() }));
    let url = serve(app).await;
    let rel = json!({"tag_name": "v99.0.0", "assets": [
        {"name": name, "browser_download_url": format!("{url}/f")},
        {"name": "SHA256SUMS", "browser_download_url": format!("{url}/s")},
        {"name": "SHA256SUMS.sig", "browser_download_url": format!("{url}/g")}]});
    let api = serve(Router::new().route("/", get(move || async move { Json(rel) }))).await;
    std::env::set_var("SEADIVE_RELEASES", api);
    assert_eq!(seadive::update::check().await.unwrap().as_deref(), Some("99.0.0"));
    let exe = home().join("prog/seadive");
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    std::fs::write(&exe, "old program").unwrap();
    // No signature, one for another version, one for another list, one by somebody else.
    let other = ed25519_dalek::SigningKey::from_bytes(&[8; 32]);
    let theirs = other.sign(format!("SeaDive 99.0.0\n{good}  {name}\n").as_bytes()).to_bytes().to_vec();
    for (s, bad) in
        [(&good, vec![]), (&good, sign("98.0.0", &good)), (&good, sign("99.0.0", &"0".repeat(64))), (&good, theirs)]
    {
        *sum.lock().unwrap() = s.clone();
        *sig.lock().unwrap() = bad;
        let err = seadive::update::install(&exe).await.unwrap_err().to_string();
        assert!(err.contains("signature"), "{err}");
    }
    // Signed, but the file is another one.
    *sum.lock().unwrap() = "0".repeat(64);
    *sig.lock().unwrap() = sign("99.0.0", &"0".repeat(64));
    let err = seadive::update::install(&exe).await.unwrap_err().to_string();
    assert!(err.contains("does not match"), "{err}");
    assert_eq!(std::fs::read_to_string(&exe).unwrap(), "old program");
    *sig.lock().unwrap() = sign("99.0.0", &good);
    *sum.lock().unwrap() = good;
    assert_eq!(seadive::update::install(&exe).await.unwrap(), "99.0.0");
    assert_eq!(std::fs::read_to_string(&exe).unwrap(), "new program");
}

#[tokio::test]
async fn the_app_api_for_the_new_things() {
    let (p, _) = model(|q| {
        if q.contains("talking out loud") {
            "say: [cheerful] Sure!\ntask: scroll down".into()
        } else {
            "red".into()
        }
    })
    .await;
    let spec = format!("compat:{}@{}", p.model, p.base_url);
    let e = engine(Config { planner: spec, ..Config::default() });
    let base = serve(seadive::api::router(e.clone(), "tok".into())).await;
    let http = reqwest::Client::new();
    let call = async |path: &str, body: Value| -> (u16, Value) {
        let r = http.post(format!("{base}{path}")).bearer_auth("tok").json(&body).send().await.unwrap();
        (r.status().as_u16(), r.json().await.unwrap_or(Value::Null))
    };
    let (st, v) = call("/v1/talk", json!({"text": "scroll a bit", "history": []})).await;
    assert_eq!((st, v["say"].as_str(), v["tone"].as_str()), (200, Some("Sure!"), Some("cheerful")), "{v}");
    assert_eq!(finished(&e, v["started"]["task_id"].as_str().unwrap()).await.state, "done");
    let (st, v) = call("/v1/brains/test", json!({})).await;
    assert_eq!((st, v["sees"].as_bool()), (200, Some(true)), "{v}");
    let (st, v) = call("/v1/skills/invoice/run", json!({"values": {}})).await;
    assert!(st == 400 && v["error"].as_str().unwrap().contains("From (you)"), "{v}");
    assert_eq!(call("/v1/undo", json!({"task_id": "nope"})).await.0, 400);
    assert_eq!(call("/v1/signin", json!({"url": "file:///etc/passwd"})).await.0, 400);
    assert_eq!(call("/v1/phone", json!({"do": "off"})).await.0, 200);
    for path in ["/v1/skills", "/v1/voices"] {
        assert_eq!(http.get(format!("{base}{path}")).send().await.unwrap().status(), 401, "{path}");
    }
    for path in ["/v1/talk", "/v1/teach", "/v1/undo", "/v1/phone", "/v1/update", "/v1/signin", "/v1/brains/test"] {
        let r =
            http.post(format!("{base}{path}")).json(&json!({"do": "x", "text": "x", "url": "x"})).send().await.unwrap();
        assert_eq!(r.status(), 401, "{path}");
    }
}
