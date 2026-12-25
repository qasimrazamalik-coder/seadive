//! The local HTTP server: the SeaDive web app, its live event stream, and
//! the tool API for other programs.
//!
//! - `GET /` the web app (works on a phone too, and installs as an app)
//! - `GET /v1/events` live timeline and prompts (server-sent events)
//! - `GET /v1/screen.jpg` the latest screenshot as the model saw it
//! - `POST /v1/tasks`, `POST /v1/stop`, `POST /v1/answer`, `GET|POST /v1/settings`
//! - `POST /v1/tools/{name}` the MCP tools over HTTP, `POST /mcp` one MCP JSON-RPC message
//!
//! Every `/v1` route except health needs the token, as `Authorization: Bearer`
//! or `?token=` (for the event stream and images). It binds to 127.0.0.1
//! unless `--allow-remote` is given, for using it from a phone on your Wi-Fi.

use std::net::SocketAddr;
use std::sync::Arc;

use anyhow::{bail, Result};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::agent::RunOpts;
use crate::decider::Decider;
use crate::engine::{Engine, ObserveOpts};
use crate::mcp::Server;
use crate::prompt::{Answer, PromptHub};
use crate::provider::Provider;
use crate::safety::{Autonomy, Mode};

const INDEX: &str = include_str!("ui/index.html");
const ICON_SVG: &str = include_str!("../assets/seadive-icon.svg");
const ICON_192: &[u8] = include_bytes!("../assets/seadive-icon-192.png");
const ICON_512: &[u8] = include_bytes!("../assets/seadive-icon-512.png");

#[derive(Clone)]
struct AppState {
    server: Arc<Server>,
    token: Arc<String>,
}

impl AppState {
    fn engine(&self) -> &Arc<Engine> {
        &self.server.engine
    }
}

#[derive(Deserialize, Default)]
struct TokenQuery {
    token: Option<String>,
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn authorized(h: &HeaderMap, q: &TokenQuery, token: &str) -> bool {
    let from_header = h
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(|t| same(t, token));
    from_header.unwrap_or(false) || q.token.as_deref().map(|t| same(t, token)).unwrap_or(false)
}

fn deny() -> Response {
    (StatusCode::UNAUTHORIZED, Json(json!({"error": "missing or wrong token"}))).into_response()
}

macro_rules! auth {
    ($s:expr, $h:expr, $q:expr) => {
        if !authorized(&$h, &$q, &$s.token) {
            return deny();
        }
    };
}

async fn index() -> Response {
    ([(header::CACHE_CONTROL, "no-store")], Html(INDEX)).into_response()
}

async fn urdu() -> Response {
    let js = include_str!("ui/urdu.js");
    ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], js)
        .into_response()
}

async fn sea() -> Response {
    let js = include_str!("ui/sea.js");
    ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], js)
        .into_response()
}

async fn icon_svg() -> Response {
    ([(header::CONTENT_TYPE, "image/svg+xml"), (header::CACHE_CONTROL, "max-age=86400")], ICON_SVG).into_response()
}

async fn icon_192() -> Response {
    ([(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "max-age=86400")], ICON_192).into_response()
}

async fn icon_512() -> Response {
    ([(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "max-age=86400")], ICON_512).into_response()
}

async fn manifest() -> Response {
    let m = json!({
        "name": "SeaDive",
        "short_name": "SeaDive",
        "description": "The computer-use agent that goes deeper.",
        "start_url": "/",
        "display": "standalone",
        "background_color": "#031424",
        "theme_color": "#062743",
        "icons": [
            {"src": "/icon-192.png", "sizes": "192x192", "type": "image/png"},
            {"src": "/icon-512.png", "sizes": "512x512", "type": "image/png"},
            {"src": "/icon.svg", "sizes": "any", "type": "image/svg+xml"}
        ]
    });
    ([(header::CONTENT_TYPE, "application/manifest+json")], m.to_string()).into_response()
}

#[derive(Deserialize)]
struct HealthQuery {
    ask: Option<String>,
}

async fn health(State(s): State<AppState>, Query(q): Query<HealthQuery>) -> Json<Value> {
    let e = s.engine();
    Json(json!({
        "ok": true,
        "proof": q.ask.filter(|a| a.len() == 32).map(|a| proof(&s.token, &a)),
        "version": env!("CARGO_PKG_VERSION"),
        "backend": e.desk.backend,
        "mode": e.cfg().mode,
        "guard": e.guard.available.load(std::sync::atomic::Ordering::SeqCst),
    }))
}

/// Counts the open web app while its event stream lives.
struct UiSeat(Arc<PromptHub>);
impl Drop for UiSeat {
    fn drop(&mut self) {
        self.0.ui_disconnected();
    }
}

async fn events(State(s): State<AppState>, h: HeaderMap, Query(q): Query<TokenQuery>) -> Response {
    auth!(s, h, q);
    let hub = s.engine().prompts.clone();
    hub.ui_connected();
    let seat = UiSeat(hub.clone());
    let rx = hub.events.subscribe();
    let first: Vec<_> = hub.open_events().iter().filter_map(|e| serde_json::to_string(e).ok()).collect();
    let first = futures_util::stream::iter(first.into_iter().map(|d| Ok(SseEvent::default().data(d))));
    let stream = futures_util::stream::unfold((rx, seat), |(mut rx, seat)| async move {
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    let data = serde_json::to_string(&ev).unwrap_or_default();
                    return Some((Ok::<_, std::convert::Infallible>(SseEvent::default().data(data)), (rx, seat)));
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => return None,
            }
        }
    });
    Sse::new(futures_util::StreamExt::chain(first, stream)).keep_alive(KeepAlive::default()).into_response()
}

#[derive(Deserialize, Default)]
struct ScreenQuery {
    token: Option<String>,
    fresh: Option<u8>,
    /// The picture of a task that runs alongside.
    task: Option<String>,
}

async fn screen(State(s): State<AppState>, h: HeaderMap, Query(q): Query<ScreenQuery>) -> Response {
    auth!(s, h, TokenQuery { token: q.token.clone() });
    if let Some(id) = &q.task {
        return match s.engine().runs(id).and_then(|e| e.last_observation()) {
            Some(o) => ([(header::CONTENT_TYPE, "image/jpeg"), (header::CACHE_CONTROL, "no-store")], o.jpeg.clone())
                .into_response(),
            None => StatusCode::NO_CONTENT.into_response(),
        };
    }
    let e = s.engine();
    let obs = match (q.fresh.unwrap_or(0) == 1, e.last_observation()) {
        (false, Some(o)) => Ok(o),
        _ => e.observe(ObserveOpts { elements: true, marks: true }).await,
    };
    match obs {
        Ok(o) => ([(header::CONTENT_TYPE, "image/jpeg"), (header::CACHE_CONTROL, "no-store")], o.jpeg.clone())
            .into_response(),
        Err(err) => (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"error": err.to_string()}))).into_response(),
    }
}

#[derive(Deserialize)]
struct NewTask {
    task: String,
    #[serde(default)]
    speak: bool,
    planner: Option<String>,
    max_steps: Option<u32>,
    #[serde(default)]
    alongside: bool,
    /// The app reads the replies out loud.
    #[serde(default)]
    read_aloud: bool,
    /// Several workers share the job.
    #[serde(default)]
    split: bool,
    /// Show the plan before starting.
    #[serde(default)]
    plan: bool,
}

async fn start_task(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<TokenQuery>,
    Json(b): Json<NewTask>,
) -> Response {
    auth!(s, h, q);
    let e = s.engine().clone();
    if b.task.trim().is_empty() {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "empty task"}))).into_response();
    }
    let cfg = e.cfg();
    let (task, asked) = crate::agent::wants_alongside(&b.task);
    let alongside = b.alongside || asked;
    let planners = match crate::provider::chain(&cfg, b.planner.as_deref()) {
        Ok(p) => p,
        Err(err) => return (StatusCode::BAD_REQUEST, Json(json!({"error": err.to_string()}))).into_response(),
    };
    let decider = cfg.decider.as_deref().and_then(|d| Provider::parse(d, 30).ok()).map(|provider| Decider { provider });
    let o = RunOpts {
        speak: b.speak,
        max_steps: b.max_steps,
        alongside,
        read_aloud: b.read_aloud,
        plan: b.plan,
        ..Default::default()
    };
    let id = if b.split {
        crate::team::spawn(e, planners, task, o)
    } else {
        crate::mcp::spawn_task(e, planners, decider, task, o)
    };
    Json(json!({"task_id": id, "alongside": alongside || b.split})).into_response()
}

#[derive(Deserialize, Default)]
struct StopBody {
    task_id: Option<String>,
}

async fn stop(State(s): State<AppState>, h: HeaderMap, Query(q): Query<TokenQuery>, b: axum::body::Bytes) -> Response {
    auth!(s, h, q);
    // Whatever else is wrong with the request: a stop is a stop.
    if let Some(id) = serde_json::from_slice::<StopBody>(&b).ok().and_then(|b| b.task_id) {
        return Json(json!({"ok": s.engine().stop_task(&id)})).into_response();
    }
    s.engine().guard.request_stop();
    s.engine().speaker.stop();
    Json(json!({"ok": true})).into_response()
}

#[derive(Deserialize)]
struct AnswerBody {
    text: Option<String>,
    id: String,
    ok: Option<bool>,
    secret: Option<String>,
    /// Somebody is changing the plan: wait for them.
    #[serde(default)]
    hold: bool,
}

async fn answer(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<TokenQuery>,
    Json(b): Json<AnswerBody>,
) -> Response {
    auth!(s, h, q);
    if b.hold {
        s.engine().prompts.hold(&b.id);
        return Json(json!({"ok": true})).into_response();
    }
    let a = match (b.secret, b.ok, b.text) {
        (Some(sec), _, _) => Answer::Secret(Some(sec)),
        (None, _, Some(t)) => Answer::Text(Some(t)),
        (None, Some(ok), None) => Answer::Confirm(ok),
        (None, None, None) => Answer::Secret(None),
    };
    let found = s.engine().prompts.answer(&b.id, a);
    Json(json!({"ok": found})).into_response()
}

fn settings_json(e: &Engine) -> Value {
    let c = e.cfg();
    let tasks: Vec<Value> = {
        let t = e.tasks.lock().unwrap();
        let mut v: Vec<_> = t.values().cloned().collect();
        v.sort_by_key(|r| std::cmp::Reverse(r.started_ms));
        v.into_iter()
            .take(20)
            .map(|r| json!({"id": r.id, "task": r.task, "state": r.state, "result": r.result, "steps": r.steps, "alongside": r.alongside, "job": r.job, "parent": r.parent, "undo": crate::undo::count(&r.id), "film": crate::film::len(&r.id), "started_ms": r.started_ms}))
            .collect()
    };
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "device": c.device,
        "backend": e.desk.backend,
        "planner": c.planner,
        "fallbacks": c.fallbacks,
        "autonomy": c.autonomy,
        "mode": c.mode,
        "speak": c.speak,
        "reply_language": c.reply_language,
        "tts": c.tts,
        "tts_urdu": c.tts_urdu,
        "voice_tone": c.voice_tone,
        "voice_accent": c.voice_accent,
        "voice_speed": c.voice_speed,
        "hearing": c.stt,
        "stt": crate::voice::stt_spec(&c).is_some(),
        "strong": c.strong,
        "parallel": c.parallel,
        "phone_away": crate::phone::AWAY.load(std::sync::atomic::Ordering::SeqCst),
        "phone_paired": crate::phone::saved().is_some(),
        "live": crate::keys::get("GEMINI_API_KEY").is_some(),
        "cheap": c.cheap,
        "phone_alerts": c.phone_alerts,
        "phone_answers": c.phone_answers,
        "check_updates": c.check_updates,
        "plan_first": c.plan_first,
        "report_at": c.report_at,
        "bar": c.bar,
        "bar_hide_s": c.bar_hide_s,
        "bar_shortcut": crate::bar::keys(),
        "wake_word": c.wake_word,
        "repeat_known": c.repeat_known,
        "new_version": *e.new_version.lock().unwrap(),
        "teaching": e.teacher.is_on(),
        "saved": c.path.is_some(),
        "max_steps": c.max_steps,
        "guard": e.guard.available.load(std::sync::atomic::Ordering::SeqCst),
        "tasks": tasks,
    })
}

async fn get_settings(State(s): State<AppState>, h: HeaderMap, Query(q): Query<TokenQuery>) -> Response {
    auth!(s, h, q);
    Json(settings_json(s.engine())).into_response()
}

#[derive(Deserialize)]
struct SettingsBody {
    planner: Option<String>,
    fallbacks: Option<Vec<String>>,
    autonomy: Option<String>,
    mode: Option<String>,
    speak: Option<bool>,
    reply_language: Option<String>,
    tts: Option<String>,
    /// Empty text clears it; so do `strong` and `hearing`.
    tts_urdu: Option<String>,
    voice_tone: Option<String>,
    voice_accent: Option<String>,
    voice_speed: Option<f32>,
    hearing: Option<String>,
    strong: Option<String>,
    cheap: Option<String>,
    phone_answers: Option<bool>,
    check_updates: Option<bool>,
    plan_first: Option<bool>,
    /// Empty text turns it off.
    report_at: Option<String>,
    bar: Option<bool>,
    bar_hide_s: Option<u64>,
    wake_word: Option<bool>,
    repeat_known: Option<bool>,
    ui_language: Option<String>,
    parallel: Option<usize>,
}

async fn set_settings(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<TokenQuery>,
    Json(b): Json<SettingsBody>,
) -> Response {
    auth!(s, h, q);
    for p in b.planner.iter().chain(b.strong.iter().chain(&b.cheap).filter(|s| !s.is_empty())).filter(|p| *p != "free")
    {
        if let Err(err) = Provider::parse(p, 5) {
            return (StatusCode::BAD_REQUEST, Json(json!({"error": err.to_string()}))).into_response();
        }
    }
    for f in b.fallbacks.iter().flatten().filter(|f| *f != "free" && !f.trim().is_empty()) {
        if let Err(err) = Provider::parse(f, 5) {
            return (StatusCode::BAD_REQUEST, Json(json!({"error": format!("fallback {f}: {err}")}))).into_response();
        }
    }
    let autonomy: Option<Autonomy> = match b.autonomy.as_deref().map(str::parse) {
        Some(Ok(a)) => Some(a),
        Some(Err(err)) => return (StatusCode::BAD_REQUEST, Json(json!({"error": err}))).into_response(),
        None => None,
    };
    let mode: Option<Mode> = match b.mode.as_deref().map(str::parse) {
        Some(Ok(m)) => Some(m),
        Some(Err(err)) => return (StatusCode::BAD_REQUEST, Json(json!({"error": err}))).into_response(),
        None => None,
    };
    let sent = [
        ("planner", b.planner.is_some()),
        ("fallbacks", b.fallbacks.is_some()),
        ("autonomy", b.autonomy.is_some()),
        ("speak", b.speak.is_some()),
        ("reply_language", b.reply_language.is_some()),
        ("tts", b.tts.is_some()),
        ("tts_urdu", b.tts_urdu.is_some()),
        ("voice_tone", b.voice_tone.is_some()),
        ("voice_accent", b.voice_accent.is_some()),
        ("voice_speed", b.voice_speed.is_some()),
        ("stt", b.hearing.is_some()),
        ("strong", b.strong.is_some()),
        ("parallel", b.parallel.is_some()),
        ("cheap", b.cheap.is_some()),
        ("phone_answers", b.phone_answers.is_some()),
        ("check_updates", b.check_updates.is_some()),
        ("plan_first", b.plan_first.is_some()),
        ("report_at", b.report_at.is_some()),
        ("bar", b.bar.is_some()),
        ("bar_hide_s", b.bar_hide_s.is_some()),
        ("wake_word", b.wake_word.is_some()),
        ("repeat_known", b.repeat_known.is_some()),
        ("ui_language", b.ui_language.is_some()),
    ];
    let changed: Vec<&str> = sent.iter().filter(|(_, on)| *on).map(|(k, _)| *k).collect();
    s.engine().update_cfg(|c| {
        if let Some(p) = b.planner {
            c.planner = p;
        }
        if let Some(f) = b.fallbacks {
            c.fallbacks = f.into_iter().filter(|x| !x.trim().is_empty()).collect();
        }
        if let Some(a) = autonomy {
            c.autonomy = a;
        }
        if let Some(m) = mode {
            c.mode = m;
        }
        if let Some(sp) = b.speak {
            c.speak = sp;
        }
        if let Some(l) = b.reply_language.filter(|l| !l.trim().is_empty()) {
            c.reply_language = l;
        }
        let some = |s: String| Some(s.trim().to_string()).filter(|s| !s.is_empty());
        if let Some(v) = b.tts.and_then(some) {
            c.tts = v;
        }
        if let Some(v) = b.tts_urdu {
            c.tts_urdu = some(v);
        }
        if let Some(v) = b.voice_tone {
            c.voice_tone = some(v).unwrap_or_else(|| "auto".into());
        }
        if let Some(v) = b.voice_accent {
            c.voice_accent = v.trim().chars().take(60).collect();
        }
        if let Some(v) = b.voice_speed {
            c.voice_speed = v.clamp(0.5, 2.0);
        }
        c.bar = b.bar.unwrap_or(c.bar);
        c.bar_hide_s = b.bar_hide_s.map_or(c.bar_hide_s, |v| v.min(3600));
        c.wake_word = b.wake_word.unwrap_or(c.wake_word);
        c.repeat_known = b.repeat_known.unwrap_or(c.repeat_known);
        if let Some(v) = b.ui_language.filter(|v| matches!(v.as_str(), "auto" | "en" | "ur")) {
            c.ui_language = v;
        }
        if let Some(v) = b.plan_first {
            c.plan_first = v;
        }
        if let Some(v) = b.report_at {
            // Something that is no time leaves the old one alone.
            if v.trim().is_empty() || chrono::NaiveTime::parse_from_str(v.trim(), "%H:%M").is_ok() {
                c.report_at = some(v);
            }
        }
        if let Some(v) = b.hearing {
            c.stt = some(v);
        }
        if let Some(v) = b.strong {
            c.strong = some(v);
        }
        if let Some(v) = b.cheap {
            c.cheap = some(v);
        }
        if let Some(v) = b.phone_answers {
            c.phone_answers = v;
        }
        if let Some(v) = b.check_updates {
            c.check_updates = v;
        }
        if let Some(v) = b.parallel {
            c.parallel = v.clamp(1, crate::engine::MAX_LANES);
        }
    });
    // Only what was changed here is written, so the choice is still there tomorrow.
    if let Err(err) = s.engine().cfg().save(&changed) {
        tracing::warn!("could not save the settings: {err:#}");
    }
    Json(settings_json(s.engine())).into_response()
}

/// Which AIs are on this computer and which keys are set (never the keys themselves).
async fn brains(State(s): State<AppState>, h: HeaderMap, Query(q): Query<TokenQuery>) -> Response {
    auth!(s, h, q);
    Json(crate::brains::status(&s.engine().cfg()).await).into_response()
}

fn reply(r: Result<()>) -> Response {
    match r {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error": format!("{e:#}")}))).into_response(),
    }
}

#[derive(Deserialize)]
struct KeyBody {
    name: String,
    /// Empty removes the key.
    value: String,
}

async fn set_key(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<TokenQuery>,
    Json(b): Json<KeyBody>,
) -> Response {
    auth!(s, h, q);
    reply(crate::keys::set(&b.name, &b.value))
}

#[derive(Deserialize)]
struct Named {
    name: String,
}

/// Opens a terminal window on this computer for signing in to Codex or for Claude Code.
async fn open_window(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<TokenQuery>,
    Json(b): Json<Named>,
) -> Response {
    auth!(s, h, q);
    reply(crate::brains::open_terminal(&b.name))
}

/// Downloads a local model (`model:<name>`) or an offline voice (`voice:<name>`);
/// progress comes over the event stream.
async fn download(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<TokenQuery>,
    Json(b): Json<Named>,
) -> Response {
    auth!(s, h, q);
    let e = s.engine().clone();
    tokio::spawn(async move {
        let (hub, name) = (e.prompts.clone(), b.name.clone());
        let last = std::sync::atomic::AtomicU32::new(u32::MAX);
        let progress = move |p: f32| {
            let pct = (p * 100.0) as u32;
            if last.swap(pct, std::sync::atomic::Ordering::Relaxed) != pct {
                hub.emit(crate::prompt::UiEvent::Download { name: name.clone(), done: p.min(0.99), error: None });
            }
        };
        progress(0.0);
        let r = match b.name.split_once(':') {
            Some(("model", m)) => crate::brains::ollama_pull(m, progress).await,
            Some(("voice", v)) => crate::voice::get_piper(v, progress).await.map(|_| ()),
            _ => Err(anyhow::anyhow!("nothing called {:?} to download", b.name)),
        };
        let error = r.err().map(|e| format!("{e:#}"));
        e.prompts.emit(crate::prompt::UiEvent::Download { name: b.name, done: 1.0, error });
    });
    Json(json!({"ok": true})).into_response()
}

/// One tiny question with a picture: does this AI answer, does it see, how fast?
#[derive(Deserialize, Default)]
struct TestBody {
    planner: Option<String>,
}

fn answer_json<T: serde::Serialize>(r: Result<T>) -> Response {
    match r {
        Ok(v) => Json(v).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error": format!("{e:#}")}))).into_response(),
    }
}

async fn test_brain(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<TokenQuery>,
    Json(b): Json<TestBody>,
) -> Response {
    auth!(s, h, q);
    answer_json(crate::brains::try_it(&s.engine().cfg(), b.planner.as_deref()).await)
}

async fn list_skills(State(s): State<AppState>, h: HeaderMap, Query(q): Query<TokenQuery>) -> Response {
    auth!(s, h, q);
    Json(json!({"skills": crate::skills::all()})).into_response()
}

async fn save_skill(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<TokenQuery>,
    Json(b): Json<crate::skills::Skill>,
) -> Response {
    auth!(s, h, q);
    answer_json(crate::skills::save(b))
}

async fn delete_skill(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<TokenQuery>,
    Path(id): Path<String>,
) -> Response {
    auth!(s, h, q);
    reply(crate::skills::remove(&id))
}

/// The skill as a file, to give to somebody else.
async fn skill_file(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<TokenQuery>,
    Path(id): Path<String>,
) -> Response {
    auth!(s, h, q);
    answer_json(crate::skills::export(&id).map(|t| json!({"name": format!("{id}.seadive.toml"), "text": t})))
}

#[derive(Deserialize)]
struct AddSkill {
    text: Option<String>,
    url: Option<String>,
    /// Without it the skill is only shown.
    #[serde(default)]
    install: bool,
}

/// A skill from somebody else: shown with what to look at first, saved only on the second call.
async fn add_skill(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<TokenQuery>,
    Json(b): Json<AddSkill>,
) -> Response {
    auth!(s, h, q);
    let r = async {
        let text = match (b.text, b.url) {
            (Some(t), _) => t,
            (None, Some(u)) => crate::skills::fetch(&u).await?,
            _ => bail!("choose a file or paste a link"),
        };
        let (k, look) = crate::skills::read(&text)?;
        if b.install {
            return Ok(json!({"saved": crate::skills::save(k)?}));
        }
        let steps: Vec<String> = k.steps.iter().map(|x| x.in_words()).collect();
        // The text goes back too: what is installed is what was shown, not what the link says later.
        Ok(json!({"skill": k, "steps": steps, "look": look, "text": text}))
    };
    answer_json(r.await)
}

#[derive(Deserialize)]
struct DayQuery {
    token: Option<String>,
    day: Option<String>,
}

async fn report(State(s): State<AppState>, h: HeaderMap, Query(d): Query<DayQuery>) -> Response {
    auth!(s, h, TokenQuery { token: d.token.clone() });
    let day = d.day.unwrap_or_else(|| chrono::Local::now().format("%Y-%m-%d").to_string());
    if chrono::NaiveDate::parse_from_str(&day, "%Y-%m-%d").is_err() {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "write the day like 2026-12-25"}))).into_response();
    }
    Json(crate::report::day(&s.engine().cfg(), &day)).into_response()
}

/// Finds the best AI that works on this computer and chooses it.
async fn setup(State(s): State<AppState>, h: HeaderMap, Query(q): Query<TokenQuery>) -> Response {
    auth!(s, h, q);
    let e = s.engine();
    let r = async {
        let v = crate::brains::setup(&e.cfg(), |text| {
            e.prompts.emit(crate::prompt::UiEvent::Live { what: "setup", text });
        })
        .await;
        if let Some(best) = v["best"].as_str() {
            e.update_cfg(|c| c.planner = best.to_string());
            e.cfg().save(&["planner"])?;
        }
        Ok(v)
    };
    answer_json(r.await)
}

async fn google_state(State(s): State<AppState>, h: HeaderMap, Query(q): Query<TokenQuery>) -> Response {
    auth!(s, h, q);
    Json(crate::google::state()).into_response()
}

#[derive(Deserialize)]
struct GoogleBody {
    #[serde(rename = "do")]
    what: String,
    #[serde(default)]
    id: String,
    #[serde(default)]
    secret: String,
}

/// `keys` saves the app's own client ID, `connect` gives the page to sign in on, `off` forgets it.
async fn google_do(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<TokenQuery>,
    Json(b): Json<GoogleBody>,
) -> Response {
    auth!(s, h, q);
    let r = async {
        match b.what.as_str() {
            "keys" => crate::google::set_client(&b.id, &b.secret)?,
            "off" => crate::google::forget().await?,
            "connect" => return Ok(json!({"url": crate::google::connect().await?})),
            _ => bail!("use keys, connect or off"),
        }
        Ok(crate::google::state())
    };
    answer_json(r.await)
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RunSkill {
    values: std::collections::BTreeMap<String, String>,
    /// Let the AI do a taught skill from the start, instead of repeating the steps exactly.
    ai: bool,
    read_aloud: bool,
}

async fn run_skill(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<TokenQuery>,
    Path(id): Path<String>,
    Json(b): Json<RunSkill>,
) -> Response {
    auth!(s, h, q);
    let e = s.engine().clone();
    let r = (|| -> Result<Value> {
        let k = crate::skills::get(&id)?;
        let task = k.as_task(&b.values)?;
        let taught = !k.steps.is_empty();
        let replay = (taught && !b.ai).then(|| k.filled(&b.values)).transpose()?;
        // Repeating shown steps needs no AI, so a missing one is no error here.
        let planners = match crate::provider::chain(&e.cfg(), None) {
            Ok(p) => p,
            Err(_) if replay.is_some() => Vec::new(),
            Err(e) => return Err(e),
        };
        let alongside = k.background && !taught;
        let o =
            RunOpts { alongside, replay, skill: Some(k.id.clone()), read_aloud: b.read_aloud, ..Default::default() };
        let id = if k.split && !taught {
            crate::team::spawn(e.clone(), planners, task.clone(), o)
        } else {
            crate::mcp::spawn_task(e.clone(), planners, None, task.clone(), o)
        };
        Ok(json!({"task_id": id, "task": if taught { k.name } else { task }, "alongside": alongside}))
    })();
    answer_json(r)
}

#[derive(Deserialize)]
struct Do {
    #[serde(rename = "do")]
    what: String,
}

async fn teach(State(s): State<AppState>, h: HeaderMap, Query(q): Query<TokenQuery>, Json(b): Json<Do>) -> Response {
    auth!(s, h, q);
    let e = s.engine();
    answer_json(match b.what.as_str() {
        "start" => {
            // The size of the screen is needed for clicks on things without a name.
            let _ = e.observe(ObserveOpts { elements: false, marks: false }).await;
            e.teacher.start(e).map(|_| json!({"on": true}))
        }
        "finish" => Ok(json!({"on": false, "steps": e.teacher.finish()})),
        _ => Ok(json!({"on": e.teacher.is_on(), "count": e.teacher.count()})),
    })
}

#[derive(Deserialize, Default)]
struct UndoBody {
    task_id: Option<String>,
    /// Only this one change of the task.
    n: Option<usize>,
}

async fn undo(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<TokenQuery>,
    Json(b): Json<UndoBody>,
) -> Response {
    auth!(s, h, q);
    let e = s.engine();
    let r = async {
        let id = b.task_id.or_else(crate::undo::latest).ok_or_else(|| anyhow::anyhow!("there is nothing to undo"))?;
        let busy =
            |t: &crate::engine::TaskRecord| t.ended_ms.is_none() && (t.id == id || t.parent.as_ref() == Some(&id));
        if e.runs(&id).is_some() || e.tasks.lock().unwrap().values().any(busy) {
            bail!("stop the task first");
        }
        let id2 = id.clone();
        let said = tokio::task::spawn_blocking(move || match b.n {
            Some(n) => crate::undo::undo_one(&id2, n),
            None => crate::undo::undo(&id2),
        })
        .await??;
        e.audit.record("undo", json!({"task": id, "result": said}));
        Ok(json!({"said": said}))
    };
    answer_json(r.await)
}

#[derive(Deserialize)]
struct TalkBody {
    text: String,
    #[serde(default)]
    history: Vec<crate::talk::Turn>,
}

async fn timeline(State(s): State<AppState>, h: HeaderMap, Query(q): Query<TokenQuery>) -> Response {
    auth!(s, h, q);
    let mut l = crate::undo::timeline();
    let tasks = s.engine().tasks.lock().unwrap();
    for t in &mut l {
        let name = t["id"].as_str().and_then(|id| tasks.get(id)).map(|r| r.task.clone());
        t["task"] = json!(name);
    }
    Json(json!({"tasks": l})).into_response()
}

async fn film(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<TokenQuery>,
    Path(id): Path<String>,
) -> Response {
    auth!(s, h, q);
    match crate::film::index(&id) {
        Some(v) => Json(v).into_response(),
        None => (StatusCode::NOT_FOUND, Json(json!({"error": "this film is gone; only the last jobs are kept"})))
            .into_response(),
    }
}

async fn film_picture(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<TokenQuery>,
    Path((id, n)): Path<(String, usize)>,
) -> Response {
    auth!(s, h, q);
    match crate::film::picture(&id, n) {
        Some(j) => ([(header::CONTENT_TYPE, "image/jpeg"), (header::CACHE_CONTROL, "no-store")], j).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn connections(State(s): State<AppState>, h: HeaderMap, Query(q): Query<TokenQuery>) -> Response {
    auth!(s, h, q);
    Json(json!({"clients": crate::connect::clients()})).into_response()
}

#[derive(Deserialize)]
struct ConnectBody {
    id: String,
    on: bool,
}

async fn connect(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<TokenQuery>,
    Json(b): Json<ConnectBody>,
) -> Response {
    auth!(s, h, q);
    let r = tokio::task::spawn_blocking(move || match b.on {
        true => crate::connect::on(&b.id),
        false => crate::connect::off(&b.id),
    });
    answer_json(
        r.await
            .map_err(anyhow::Error::from)
            .and_then(|r| r)
            .map(|said| json!({"said": said, "clients": crate::connect::clients()})),
    )
}

/// One turn of the live conversation. Starts the work the person asked for.
async fn talk(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<TokenQuery>,
    Json(b): Json<TalkBody>,
) -> Response {
    auth!(s, h, q);
    let e = s.engine().clone();
    let r = async {
        let r = crate::talk::answer(&e, &b.history, &b.text)
            .await
            .map_err(|x| anyhow::anyhow!("{}", crate::brains::advise(&format!("{x:#}"))))?;
        if r.stop {
            e.guard.request_stop();
        }
        let mut started = Value::Null;
        if let Some((task, alongside)) = r.task.clone() {
            let planners = crate::provider::chain(&e.cfg(), None)?;
            let o = RunOpts { alongside, read_aloud: true, ..Default::default() };
            let id = crate::mcp::spawn_task(e.clone(), planners, None, task.clone(), o);
            started = json!({"task_id": id, "task": task, "alongside": alongside});
        }
        let (tone, say) = crate::voice::split_tone(&r.say);
        Ok(json!({"say": say, "tone": tone, "stop": r.stop, "started": started}))
    };
    answer_json(r.await)
}

/// Real-time voice: sound both ways over one socket.
async fn live(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<TokenQuery>,
    ws: axum::extract::ws::WebSocketUpgrade,
) -> Response {
    auth!(s, h, q);
    let e = s.engine().clone();
    ws.max_message_size(1 << 20).on_upgrade(move |w| crate::live::talk(e, w))
}

/// Phone alerts: `new` makes an address and sends a first alert, `test` sends one, `off` ends them.
async fn phone(State(s): State<AppState>, h: HeaderMap, Query(q): Query<TokenQuery>, Json(b): Json<Do>) -> Response {
    auth!(s, h, q);
    let e = s.engine();
    let r = async {
        match b.what.as_str() {
            "new" => e.update_cfg(|c| c.phone_alerts = Some(crate::notify::new_address())),
            "off" => e.update_cfg(|c| {
                c.phone_alerts = None;
                c.phone_answers = false;
            }),
            _ => {}
        }
        if b.what != "test" {
            e.cfg().save(&["phone_alerts", "phone_answers"])?;
        }
        let to = e.cfg().phone_alerts;
        if let (Some(a), "test") = (&to, b.what.as_str()) {
            crate::notify::test(a).await?;
        }
        Ok(json!({"phone_alerts": to}))
    };
    answer_json(r.await)
}

async fn update(State(s): State<AppState>, h: HeaderMap, Query(q): Query<TokenQuery>, Json(b): Json<Do>) -> Response {
    auth!(s, h, q);
    let e = s.engine();
    let r = async {
        if b.what == "install" {
            let v = crate::update::install(&std::env::current_exe()?).await?;
            *e.new_version.lock().unwrap() = None;
            return Ok(json!({"installed": v}));
        }
        let v = crate::update::check().await?;
        *e.new_version.lock().unwrap() = v.clone();
        Ok(json!({"new_version": v}))
    };
    answer_json(r.await)
}

#[derive(Deserialize)]
struct SignInBody {
    url: String,
}

/// Opens the hidden browser's profile in a window, for signing in once for all background tasks.
async fn sign_in(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<TokenQuery>,
    Json(b): Json<SignInBody>,
) -> Response {
    auth!(s, h, q);
    reply(s.engine().sign_in(&b.url).await)
}

async fn voices(State(s): State<AppState>, h: HeaderMap, Query(q): Query<TokenQuery>) -> Response {
    auth!(s, h, q);
    let v = tokio::task::spawn_blocking(crate::voice::catalog).await.unwrap_or_default();
    Json(json!({"voices": v})).into_response()
}

/// The sound of a text, for a phone to play. 204 when only this computer can speak it.
async fn voice_wav(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<TokenQuery>,
    Json(b): Json<SpeakBody>,
) -> Response {
    auth!(s, h, q);
    match s.engine().speaker.wav(&b.text, b.style(s.engine())).await {
        Ok(Some(w)) => ([(header::CONTENT_TYPE, "audio/wav")], w).into_response(),
        Ok(None) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => (StatusCode::BAD_GATEWAY, Json(json!({"error": format!("{err:#}")}))).into_response(),
    }
}

#[derive(Deserialize)]
struct SpeakBody {
    text: String,
    /// For trying a voice before choosing it.
    voice: Option<String>,
    tone: Option<String>,
    accent: Option<String>,
    speed: Option<f32>,
}

impl SpeakBody {
    fn style(&self, e: &Engine) -> crate::voice::Style {
        let mut s = e.speaker.style();
        if let Some(v) = self.voice.as_ref().filter(|v| !v.is_empty()) {
            s.engine = v.clone();
            s.urdu = None;
        }
        if let Some(t) = &self.tone {
            s.tone = t.clone();
        }
        if let Some(a) = &self.accent {
            s.accent = a.clone();
        }
        if let Some(v) = self.speed {
            s.speed = v.clamp(0.5, 2.0);
        }
        s
    }
}

async fn speak(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<TokenQuery>,
    Json(b): Json<SpeakBody>,
) -> Response {
    auth!(s, h, q);
    match s.engine().speaker.say_as(&b.text, b.style(s.engine())).await {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(err) => (StatusCode::BAD_REQUEST, Json(json!({"error": err.to_string()}))).into_response(),
    }
}

async fn stt(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<TokenQuery>,
    body: axum::body::Bytes,
) -> Response {
    auth!(s, h, q);
    let Some(spec) = crate::voice::stt_spec(&s.engine().cfg()) else {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "no speech-to-text server set (stt in the config)"})))
            .into_response();
    };
    let ext = if body.starts_with(b"RIFF") { "wav" } else { "webm" };
    let path = std::env::temp_dir().join(format!("seadive-mic-{}.{ext}", uuid::Uuid::new_v4().simple()));
    if let Err(err) = std::fs::write(&path, &body) {
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": err.to_string()}))).into_response();
    }
    let r = crate::voice::transcribe(&spec, &path, None).await;
    let _ = std::fs::remove_file(&path);
    match r {
        Ok(text) => Json(json!({"text": text})).into_response(),
        Err(err) => (StatusCode::BAD_GATEWAY, Json(json!({"error": err.to_string()}))).into_response(),
    }
}

async fn tools(State(s): State<AppState>, h: HeaderMap, Query(q): Query<TokenQuery>) -> Response {
    auth!(s, h, q);
    Json(json!({"tools": crate::mcp::tools()})).into_response()
}

async fn tool(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<TokenQuery>,
    Path(name): Path<String>,
    body: Option<Json<Value>>,
) -> Response {
    auth!(s, h, q);
    let args = body.map(|b| b.0).unwrap_or_else(|| json!({}));
    match s.server.call(&name, &args).await {
        Ok(content) => Json(json!({"content": content})).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error": format!("{e:#}")}))).into_response(),
    }
}

async fn mcp(State(s): State<AppState>, h: HeaderMap, Query(q): Query<TokenQuery>, Json(msg): Json<Value>) -> Response {
    auth!(s, h, q);
    match s.server.handle(&msg).await {
        Some(r) => Json(r).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

pub fn router(engine: Arc<Engine>, token: String) -> Router {
    let state = AppState { server: Arc::new(Server { engine }), token: Arc::new(token) };
    Router::new()
        .route("/", get(index))
        .route("/urdu.js", get(urdu))
        .route("/sea.js", get(sea))
        .route("/icon.svg", get(icon_svg))
        .route("/icon-192.png", get(icon_192))
        .route("/icon-512.png", get(icon_512))
        .route("/manifest.webmanifest", get(manifest))
        .route("/v1/health", get(health))
        .route("/v1/events", get(events))
        .route("/v1/screen.jpg", get(screen))
        .route("/v1/tasks", post(start_task))
        .route("/v1/stop", post(stop))
        .route("/v1/answer", post(answer))
        .route("/v1/settings", get(get_settings).post(set_settings))
        .route("/v1/brains", get(brains))
        .route("/v1/brains/test", post(test_brain))
        .route("/v1/skills", get(list_skills).post(save_skill))
        .route("/v1/skills/{id}", axum::routing::delete(delete_skill))
        .route("/v1/skills/{id}/run", post(run_skill))
        .route("/v1/skills/{id}/file", get(skill_file))
        .route("/v1/skills/add", post(add_skill))
        .route("/v1/report", get(report))
        .route("/v1/code", post(code))
        .route("/v1/enter", post(enter))
        .route("/v1/quit", post(quit_app))
        .route("/v1/restart", post(restart))
        .route("/v1/device", post(device))
        .route("/v1/setup", post(setup))
        .route("/v1/google", get(google_state).post(google_do))
        .route("/v1/teach", post(teach))
        .route("/v1/undo", get(timeline).post(undo))
        .route("/v1/film/{id}", get(film))
        .route("/v1/film/{id}/{n}", get(film_picture))
        .route("/v1/connect", get(connections).post(connect))
        .route("/v1/talk", post(talk))
        .route("/v1/live", get(live))
        .route("/v1/phone", post(phone))
        .route("/v1/update", post(update))
        .route("/v1/signin", post(sign_in))
        .route("/v1/keys", post(set_key))
        .route("/v1/open", post(open_window))
        .route("/v1/download", post(download))
        .route("/v1/voices", get(voices))
        .route("/v1/voice.wav", post(voice_wav))
        .route("/v1/speak", post(speak))
        .route("/v1/stt", post(stt))
        .route("/v1/tools", get(tools))
        .route("/v1/tools/{name}", post(tool))
        .route("/v1/schedules", get(list_schedules).post(add_schedule))
        .route("/v1/schedules/{id}", axum::routing::delete(delete_schedule))
        .route("/v1/memory", get(memory_view).post(memory_add))
        .route("/mcp", post(mcp))
        .layer(axum::extract::DefaultBodyLimit::max(25 * 1024 * 1024))
        .with_state(state)
}

async fn list_schedules(State(s): State<AppState>, h: HeaderMap, Query(q): Query<TokenQuery>) -> Response {
    auth!(s, h, q);
    Json(json!({"schedules": crate::schedule::load()})).into_response()
}

#[derive(Deserialize)]
struct NewSchedule {
    when: String,
    task: String,
    #[serde(default)]
    speak: bool,
}

async fn add_schedule(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<TokenQuery>,
    Json(b): Json<NewSchedule>,
) -> Response {
    auth!(s, h, q);
    match crate::schedule::add(&b.when, &b.task, b.speak) {
        Ok(sc) => Json(json!({"schedule": sc})).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error": e.to_string()}))).into_response(),
    }
}

async fn delete_schedule(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<TokenQuery>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Response {
    auth!(s, h, q);
    match crate::schedule::remove(&id) {
        Ok(found) => Json(json!({"removed": found})).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))).into_response(),
    }
}

#[derive(Deserialize)]
struct MemoryQuery {
    token: Option<String>,
    q: Option<String>,
}

async fn memory_view(State(s): State<AppState>, h: HeaderMap, Query(mq): Query<MemoryQuery>) -> Response {
    let q = TokenQuery { token: mq.token };
    auth!(s, h, q);
    let cfg = s.engine().cfg();
    match crate::memory::Memory::load(&cfg.memory_dir()) {
        Ok(m) => {
            let notes: Vec<_> = match mq.q.as_deref().filter(|x| !x.trim().is_empty()) {
                Some(query) => m.search(query, 20).into_iter().cloned().collect(),
                None => m.notes.iter().rev().take(20).cloned().collect(),
            };
            Json(json!({"stats": m.stats(), "notes": notes})).into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))).into_response(),
    }
}

#[derive(Deserialize)]
struct MemoryAdd {
    text: String,
}

async fn memory_add(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<TokenQuery>,
    Json(b): Json<MemoryAdd>,
) -> Response {
    auth!(s, h, q);
    let cfg = s.engine().cfg();
    let r = crate::memory::Memory::load(&cfg.memory_dir()).and_then(|mut m| {
        let added = m.add(&b.text, "you");
        m.save().map(|_| added)
    });
    s.engine().reload_memory().await;
    match r {
        Ok(added) => Json(json!({"added": added})).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e.to_string()}))).into_response(),
    }
}

/// Addresses this computer can be reached at on the local network, for the phone link.
pub fn lan_addresses() -> Vec<String> {
    // A UDP "connect" picks the outgoing interface without sending anything.
    let mut out = Vec::new();
    if let Ok(sock) = std::net::UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("192.168.0.1:9").is_ok() || sock.connect("10.0.0.1:9").is_ok() {
            if let Ok(a) = sock.local_addr() {
                if !a.ip().is_loopback() && !a.ip().is_unspecified() {
                    out.push(a.ip().to_string());
                }
            }
        }
    }
    out
}

#[derive(Deserialize)]
struct DeviceBody {
    #[serde(rename = "do")]
    what: String,
    #[serde(default)]
    address: String,
    #[serde(default)]
    code: String,
}

/// `pair` tries a phone with the helper app and keeps it; `phone` and `desktop` choose
/// what SeaDive uses from its next start; `forget` removes the phone.
async fn device(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<TokenQuery>,
    Json(b): Json<DeviceBody>,
) -> Response {
    auth!(s, h, q);
    let r = async {
        let mut name = String::new();
        match b.what.as_str() {
            "pair" => name = tokio::task::spawn_blocking(move || crate::phone::pair(&b.address, &b.code)).await??,
            "forget" => crate::phone::forget()?,
            "phone" | "desktop" => {}
            _ => bail!("use pair, phone, desktop or forget"),
        }
        let to = if matches!(b.what.as_str(), "pair" | "phone") { "phone" } else { "desktop" };
        if b.what != "pair" {
            let e = s.engine();
            let mut c = e.cfg();
            c.device = to.into();
            c.save(&["device"])?;
        }
        Ok(json!({"phone": name, "next": to}))
    };
    answer_json(r.await)
}

/// Ends SeaDive tidily: tasks stop, browsers close, the vault is dropped.
pub async fn quit(engine: &Arc<Engine>) {
    engine.guard.request_stop();
    engine.speaker.stop();
    crate::line::close_all().await;
    std::process::exit(0);
}

async fn quit_app(State(s): State<AppState>, h: HeaderMap, Query(q): Query<TokenQuery>) -> Response {
    auth!(s, h, q);
    let e = s.engine().clone();
    tokio::spawn(async move {
        // The answer goes out first.
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        quit(&e).await
    });
    Json(json!({"ok": true})).into_response()
}

/// Starts SeaDive again: after an update, or to work on the phone. The new one waits
/// for this one to let go of its address, and opens no second window.
async fn restart(State(s): State<AppState>, h: HeaderMap, Query(q): Query<TokenQuery>) -> Response {
    auth!(s, h, q);
    let r = (|| {
        let exe = std::env::current_exe()?;
        // An update has renamed the program that is running.
        let name = exe.display().to_string();
        let name = name.trim_end_matches(" (deleted)").trim_end_matches(".old");
        let mut c = std::process::Command::new(name);
        c.args(std::env::args_os().skip(1)).env("SEADIVE_RESTART", "1");
        c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        crate::brains::hide_window(&mut c);
        c.spawn()?;
        Ok(json!({"ok": true}))
    })();
    if r.is_ok() {
        let e = s.engine().clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            quit(&e).await
        });
    }
    answer_json(r)
}

fn proof(token: &str, ask: &str) -> String {
    use sha2::Digest;
    let h = sha2::Sha256::digest(format!("seadive {token} {ask}"));
    h.iter().map(|b| format!("{b:02x}")).collect()
}

/// The address of a SeaDive of yours that already runs there.
/// Words that open the app once, within a minute. A window is started with these and
/// not with the token: everybody on the computer can read how a program was started.
static CODES: std::sync::Mutex<Vec<(String, std::time::Instant)>> = std::sync::Mutex::new(Vec::new());

pub fn one_time() -> String {
    let c = uuid::Uuid::new_v4().simple().to_string();
    let mut l = CODES.lock().unwrap();
    l.retain(|x| x.1.elapsed().as_secs() < 60);
    l.push((c.clone(), std::time::Instant::now()));
    c
}

async fn code(State(s): State<AppState>, h: HeaderMap, Query(q): Query<TokenQuery>) -> Response {
    auth!(s, h, q);
    Json(json!({"code": one_time()})).into_response()
}

#[derive(Deserialize)]
struct Enter {
    code: String,
}

/// The window swaps its code for the token.
async fn enter(State(s): State<AppState>, Json(b): Json<Enter>) -> Response {
    let mut l = CODES.lock().unwrap();
    l.retain(|x| x.1.elapsed().as_secs() < 60);
    match l.iter().position(|x| x.0 == b.code) {
        Some(i) => {
            l.remove(i);
            Json(json!({"token": *s.token})).into_response()
        }
        None => (StatusCode::UNAUTHORIZED, Json(json!({"error": "open SeaDive again"}))).into_response(),
    }
}

pub async fn already_open(bind: &str, token: &str) -> Option<String> {
    let port = bind.parse::<SocketAddr>().ok()?.port();
    let http = reqwest::Client::builder().no_proxy().timeout(std::time::Duration::from_secs(3)).build().ok()?;
    let at = format!("http://127.0.0.1:{port}");
    // It has to show that it knows the token before it is given one.
    let ask = uuid::Uuid::new_v4().simple().to_string();
    let r: Value = http.get(format!("{at}/v1/health?ask={ask}")).send().await.ok()?.json().await.ok()?;
    if r["proof"] != proof(token, &ask) {
        return None;
    }
    let r: Value = http.post(format!("{at}/v1/code")).bearer_auth(token).send().await.ok()?.json().await.ok()?;
    Some(match r["code"].as_str() {
        Some(c) => format!("{at}/#code={c}"),
        None => format!("{at}/"),
    })
}

pub async fn serve(
    engine: Arc<Engine>,
    bind: &str,
    token: String,
    allow_remote: bool,
    open_browser: bool,
) -> Result<()> {
    let addr: SocketAddr = bind.parse()?;
    if !addr.ip().is_loopback() && !allow_remote {
        bail!("{addr} is reachable from other machines; pass --allow-remote if you mean it");
    }
    if token.len() < 16 {
        bail!("the token must be at least 16 characters");
    }
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let port = listener.local_addr()?.port();
    let local = format!("http://127.0.0.1:{port}/#token={token}");
    eprintln!("SeaDive is running. Open the app:\n  {local}");
    if !addr.ip().is_loopback() {
        for ip in lan_addresses() {
            eprintln!("  on your phone (same Wi-Fi): http://{ip}:{port}/#token={token}");
        }
    }
    if open_browser {
        let local = format!("http://127.0.0.1:{port}/#code={}", one_time());
        // `seadive app` has a window of its own, `seadive ui` a tab in your browser.
        if std::env::args().nth(1).is_some_and(|a| a == "app") {
            crate::app::open_window(&local, engine.cfg().browser_path.as_deref());
        } else {
            let _ = crate::desk::open_with_os(&local);
        }
    }
    axum::serve(listener, router(engine, token)).await?;
    Ok(())
}
