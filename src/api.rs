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

async fn health(State(s): State<AppState>) -> Json<Value> {
    let e = s.engine();
    Json(json!({
        "ok": true,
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
    Sse::new(stream).keep_alive(KeepAlive::default()).into_response()
}

#[derive(Deserialize, Default)]
struct ScreenQuery {
    token: Option<String>,
    fresh: Option<u8>,
}

async fn screen(State(s): State<AppState>, h: HeaderMap, Query(q): Query<ScreenQuery>) -> Response {
    auth!(s, h, TokenQuery { token: q.token.clone() });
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
    let planners = match crate::provider::chain(&cfg, b.planner.as_deref()) {
        Ok(p) => p,
        Err(err) => return (StatusCode::BAD_REQUEST, Json(json!({"error": err.to_string()}))).into_response(),
    };
    let decider = cfg.decider.as_deref().and_then(|d| Provider::parse(d, 30).ok()).map(|provider| Decider { provider });
    let id = crate::mcp::spawn_task(e, planners, decider, b.task, RunOpts { speak: b.speak, max_steps: b.max_steps });
    Json(json!({"task_id": id})).into_response()
}

async fn stop(State(s): State<AppState>, h: HeaderMap, Query(q): Query<TokenQuery>) -> Response {
    auth!(s, h, q);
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
}

async fn answer(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<TokenQuery>,
    Json(b): Json<AnswerBody>,
) -> Response {
    auth!(s, h, q);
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
            .map(|r| json!({"id": r.id, "task": r.task, "state": r.state, "result": r.result, "steps": r.steps}))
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
        "stt": c.stt.is_some(),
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
}

async fn set_settings(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<TokenQuery>,
    Json(b): Json<SettingsBody>,
) -> Response {
    auth!(s, h, q);
    if let Some(p) = &b.planner {
        if let Err(err) = Provider::parse(p, 5) {
            return (StatusCode::BAD_REQUEST, Json(json!({"error": err.to_string()}))).into_response();
        }
    }
    for f in b.fallbacks.iter().flatten() {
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
    });
    Json(settings_json(s.engine())).into_response()
}

#[derive(Deserialize)]
struct SpeakBody {
    text: String,
}

async fn speak(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<TokenQuery>,
    Json(b): Json<SpeakBody>,
) -> Response {
    auth!(s, h, q);
    match s.engine().speaker.say(&b.text).await {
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
    let Some(spec) = s.engine().cfg().stt else {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "no speech-to-text server set (stt in the config)"})))
            .into_response();
    };
    let path = std::env::temp_dir().join(format!("seadive-mic-{}.webm", uuid::Uuid::new_v4().simple()));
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
        let _ = crate::desk::open_with_os(&local);
    }
    axum::serve(listener, router(engine, token)).await?;
    Ok(())
}
