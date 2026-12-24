//! What came with 0.8: free models that take over from each other, positions on
//! the 0-1000 scale, the self-check, tasks side by side, voices and saved settings.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::State as S;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use seadive::agent::{self, RunOpts, State};
use seadive::config::Config;
use seadive::desk::{fake::Fake, DeskHandle, Desktop};
use seadive::engine::Engine;
use seadive::provider::Provider;
use seadive::safety::Confirmer;
use seadive::timing::Log;
use serde_json::{json, Value};
use tokio::sync::mpsc;

fn engine(cfg: Config) -> Arc<Engine> {
    let desk = DeskHandle::spawn(|| Ok(Box::new(Fake::default()) as Box<dyn Desktop>)).unwrap();
    let vault_path = Some(std::env::temp_dir().join("seadive-no-vault-here.sdv"));
    Engine::new(Config { settle_timeout_ms: 200, vault_path, ..cfg }, desk, Confirmer::Deny, Log::none())
}

/// A model server that gives these replies in order ("429" is a used-up limit)
/// and keeps what it was asked.
#[derive(Clone, Default)]
struct Model {
    replies: Arc<Mutex<VecDeque<String>>>,
    asked: Arc<Mutex<Vec<String>>>,
}

async fn chat(S(m): S<Model>, Json(b): Json<Value>) -> Response {
    m.asked.lock().unwrap().push(b["messages"].to_string());
    if b["logprobs"] == true {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let r = m.replies.lock().unwrap().pop_front().unwrap_or_else(|| "done \"end of script\"".into());
    if r == "429" {
        return (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "30")], "slow down").into_response();
    }
    if b["stream"] == true {
        let d = json!({"choices": [{"delta": {"content": r}}]});
        return ([("content-type", "text/event-stream")], format!("data: {d}\n\ndata: [DONE]\n\n")).into_response();
    }
    Json(json!({"choices": [{"message": {"content": r}}]})).into_response()
}

async fn serve(app: Router) -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await });
    format!("http://{at}")
}

async fn model(name: &str, replies: &[&str]) -> (Provider, Model) {
    let m = Model::default();
    m.replies.lock().unwrap().extend(replies.iter().map(|s| s.to_string()));
    let url = serve(Router::new().route("/v1/chat/completions", post(chat)).with_state(m.clone())).await;
    (Provider::parse(&format!("compat:{name}@{url}/v1"), 10).unwrap(), m)
}

async fn run(e: &Arc<Engine>, planners: &[Provider], task: &str) -> (agent::Outcome, String) {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let log = tokio::spawn(async move {
        let mut s = String::new();
        while let Some(ev) = rx.recv().await {
            s.push_str(&format!("{ev:?}\n"));
        }
        s
    });
    let o = agent::run(e, planners, None, task, RunOpts { max_steps: Some(8), ..Default::default() }, "t", &tx).await;
    drop(tx);
    (o, log.await.unwrap())
}

async fn state(e: &Engine) -> Value {
    e.desk.run(|d| Ok(d.state())).await.unwrap()
}

#[tokio::test]
async fn a_used_up_free_model_hands_over_at_once() {
    let e = engine(Config { verify: false, ..Config::default() });
    let (a, asked_a) = model("free-one", &["click #1", "429", "never asked"]).await;
    let (b, _) = model("free-two", &["type \"hi\" enter", "done \"ok\""]).await;
    let (o, log) = run(&e, &[a.clone(), b], "type hi in the box").await;
    assert_eq!(o.state, State::Done, "{log}");
    assert_eq!(state(&e).await["searched"], "hi", "{log}");
    assert!(a.resting(), "it is left alone until the limit is over");
    assert_eq!(asked_a.asked.lock().unwrap().len(), 2, "no retries against a limit\n{log}");
}

#[tokio::test]
async fn models_that_think_in_thousandths_hit_the_target() {
    // Search button centre (900,148) on the 1280x720 fake screen.
    let e = engine(Config { verify: false, ..Config::default() });
    let (p, m) = model("qwen3-vl", &["click 703 206 \"\"", "done \"ok\""]).await;
    let (_, log) = run(&e, &[p], "press search").await;
    let c = state(&e).await["cursor"].clone();
    let near = |i: usize, want: i64| (c[i].as_i64().unwrap() - want).abs() <= 2;
    assert!(near(0, 900) && near(1, 148), "{c} {log}");
    assert!(m.asked.lock().unwrap()[0].contains("0-1000 scale"));
}

#[tokio::test]
async fn a_near_miss_with_the_right_name_hits_the_control() {
    let e = engine(Config { verify: false, autonomy: seadive::safety::Autonomy::Full, ..Config::default() });
    let (p, m) = model("pixel-model", &["click 700 300 \"Send\"", "done \"ok\""]).await;
    let (_, log) = run(&e, &[p], "press send").await;
    assert_eq!(state(&e).await["cursor"], json!([1110, 148]), "{log}");
    assert!(m.asked.lock().unwrap()[0].contains("pixels of the screenshot"));
}

#[tokio::test]
async fn it_looks_again_before_saying_done() {
    let e = engine(Config::default());
    // Says done too early; its own second look says no; then it finishes.
    let script = ["click #1", "done \"typed\"", "no", "type \"hi\" enter", "done \"typed\"", "yes"];
    let (p, _) = model("checker", &script).await;
    let (o, log) = run(&e, &[p], "type hi").await;
    assert_eq!((o.state, state(&e).await["searched"].as_str()), (State::Done, Some("hi")), "{log}");
}

#[tokio::test]
async fn a_stronger_model_helps_when_stuck() {
    let (strong, asked) = model("strong", &["click #1\ntype \"hi\" enter", "done \"ok\""]).await;
    // compat ids carry the address, so the config can name it.
    let spec = format!("compat:{}@{}", strong.model, strong.base_url);
    let e = engine(Config { verify: false, zoom: false, strong: Some(spec), ..Config::default() });
    let (p, _) = model("weak", &["click #99", "click #98", "click #97", "click #96"]).await;
    let (o, log) = run(&e, &[p], "type hi").await;
    assert_eq!(o.state, State::Done, "{log}");
    assert!(log.contains("takes over") && !asked.asked.lock().unwrap().is_empty(), "{log}");
}

async fn wait_for(e: &Engine, id: &str, want: &str) {
    for _ in 0..900 {
        if e.task(id).unwrap().state == want {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{id} is {:?}, not {want}", e.task(id));
}

#[tokio::test]
async fn tasks_run_side_by_side_and_stop_one_by_one() {
    if seadive::browser::find_browser().is_none() {
        eprintln!("skipped: no browser here");
        return;
    }
    let home = std::env::temp_dir().join(format!("seadive-v08-{}", std::process::id()));
    std::env::set_var("SEADIVE_HOME", &home);
    let e = engine(Config { parallel: 2, browser_port: 9641, ..Config::default() });
    let go = |script: &[&str], alongside| {
        let p = Provider::mock(script.iter().map(|s| s.to_string()).collect());
        let o = RunOpts { alongside, ..Default::default() };
        seadive::mcp::spawn_task(e.clone(), vec![p], None, format!("task {}", script[0]), o)
    };
    // One wait is ten seconds at most, and a slow machine needs longer to start a browser.
    let forever = ["wait 10000"; 30];
    let screen = go(&forever, false);
    let long = go(&forever, true);
    let short = go(&["wait 300\nanswer \"found\"", "done \"short\""], true);
    let third = go(&["wait 100", "done \"third\""], true);
    assert_eq!(e.task(&third).unwrap().state, "queued", "two hidden browsers at most");
    wait_for(&e, &short, "done").await;
    wait_for(&e, &third, "done").await;
    assert_eq!(e.task(&screen).unwrap().state, "running");
    assert!(e.runs(&long).is_some());
    assert!(e.stop_task(&long));
    wait_for(&e, &long, "stopped").await;
    assert_eq!(e.task(&screen).unwrap().state, "running", "the others carry on");
    // Stop everything still means everything.
    let more = go(&forever, true);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    e.guard.request_stop();
    wait_for(&e, &screen, "stopped").await;
    wait_for(&e, &more, "stopped").await;
    let _ = std::fs::remove_dir_all(&home);
}

#[tokio::test]
async fn gemini_speaks_and_hears() {
    use base64::Engine as _;
    let asked: Arc<Mutex<Vec<Value>>> = Arc::default();
    let (a, b) = (asked.clone(), asked.clone());
    let sound = base64::engine::general_purpose::STANDARD.encode(vec![0u8; 4800]);
    let app = Router::new()
        .route(
            "/interactions",
            post(move |Json(v): Json<Value>| async move {
                a.lock().unwrap().push(v);
                Json(json!({"steps": [{"content": [{"type": "audio", "data": sound}]}]}))
            }),
        )
        .route(
            "/models/{m}",
            post(move |Json(v): Json<Value>| async move {
                b.lock().unwrap().push(v);
                Json(json!({"candidates": [{"content": {"parts": [{"text": " فائل کھولو \n"}]}}]}))
            }),
        );
    std::env::set_var("GEMINI_BASE_URL", serve(app).await);
    std::env::set_var("GEMINI_API_KEY", "test-key");
    let cfg =
        Config { tts: "gemini:gemini-3.8-flash-tts/Aoede".into(), voice_tone: "auto".into(), ..Config::default() };
    let s = seadive::voice::Speaker::new(seadive::voice::Style::of(&cfg));
    let wav = s.wav("[excited] کام ہو گیا ہے", s.style()).await.unwrap().unwrap();
    assert!(wav.starts_with(b"RIFF") && wav.len() == 4844);
    let q = asked.lock().unwrap()[0].clone();
    let part = &q["input"][0]["content"][0];
    assert_eq!(part["text"], "کام ہو گیا ہے", "the tone is not read out");
    let how = part["annotations"][0]["style"].as_str().unwrap();
    assert!(how.starts_with("excited") && how.contains("Pakistani Urdu"), "{how}");
    assert_eq!(q["generation_config"]["speech_config"][0]["voice"], "Aoede");

    let f = std::env::temp_dir().join(format!("seadive-hear-{}.wav", std::process::id()));
    std::fs::write(&f, &wav).unwrap();
    assert_eq!(seadive::voice::transcribe("gemini:gemini-3.5-flash-lite", &f, None).await.unwrap(), "فائل کھولو");
    std::fs::remove_file(f).unwrap();
}

#[tokio::test]
async fn the_app_saves_choices_and_never_shows_keys() {
    let dir = std::env::temp_dir().join(format!("seadive-v08-cfg-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("config.toml");
    std::fs::write(&file, "# mine\nmarks = true\n").unwrap();
    let e = engine(Config::load(Some(&file)).unwrap());
    let base = serve(seadive::api::router(e.clone(), "tok".into())).await;
    let http = reqwest::Client::new();
    let call = |path: &str, body: Value| http.post(format!("{base}{path}")).bearer_auth("tok").json(&body).send();
    let r = call("/v1/settings", json!({"planner": "free", "voice_tone": "calm", "voice_speed": 9.0, "strong": ""}));
    let r = r.await.unwrap();
    assert!(r.status().is_success());
    let v: Value = r.json().await.unwrap();
    assert_eq!((v["planner"].as_str(), v["voice_speed"].as_f64()), (Some("free"), Some(2.0)));
    let t = std::fs::read_to_string(&file).unwrap();
    assert!(t.contains("# mine") && t.contains("planner = \"free\"") && t.contains("voice_tone = \"calm\""), "{t}");
    assert_eq!(call("/v1/settings", json!({"planner": "nonsense"})).await.unwrap().status(), 400);
    assert_eq!(call("/v1/keys", json!({"name": "PATH", "value": "x"})).await.unwrap().status(), 400);
    assert_eq!(call("/v1/open", json!({"name": "calc.exe"})).await.unwrap().status(), 400);
    let without = http.get(format!("{base}/v1/brains")).send().await.unwrap();
    assert_eq!(without.status(), 401);
    let b = http.get(format!("{base}/v1/brains")).bearer_auth("tok").send().await.unwrap().text().await.unwrap();
    assert!(b.contains("GEMINI_API_KEY") && !b.contains("test-key"), "{b}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn background_words_start_a_task_alongside() {
    let w = seadive::agent::wants_alongside;
    assert_eq!(w("find cheap flights in the background"), ("find cheap flights".into(), true));
    assert_eq!(w("Background mein news dhoondo"), ("news dhoondo".into(), true));
    assert_eq!(w("open the background settings"), ("open the background settings".into(), false));
}
