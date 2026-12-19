//! Local HTTP API with bearer-token auth. Two ways in:
//! - `POST /v1/tools/{name}` with the tool's JSON arguments (same tools as MCP);
//! - `POST /mcp` with one JSON-RPC message (MCP over HTTP, JSON responses).
//!
//! It binds to 127.0.0.1 unless told otherwise, and refuses to start on
//! another address without a token.

use std::net::SocketAddr;
use std::sync::Arc;

use anyhow::{bail, Result};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};

use crate::engine::Engine;
use crate::mcp::Server;

#[derive(Clone)]
struct AppState {
    server: Arc<Server>,
    token: Arc<String>,
}

fn authorized(h: &HeaderMap, token: &str) -> bool {
    let Some(v) = h.get("authorization").and_then(|v| v.to_str().ok()) else { return false };
    let Some(t) = v.strip_prefix("Bearer ") else { return false };
    // Constant-time comparison.
    t.len() == token.len() && t.bytes().zip(token.bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
}

fn deny() -> Response {
    (StatusCode::UNAUTHORIZED, Json(json!({"error": "missing or wrong bearer token"}))).into_response()
}

async fn health(State(s): State<AppState>) -> Json<Value> {
    let e = &s.server.engine;
    Json(json!({
        "ok": true,
        "version": env!("CARGO_PKG_VERSION"),
        "backend": e.desk.backend,
        "mode": e.cfg().mode,
        "guard": e.guard.available.load(std::sync::atomic::Ordering::SeqCst),
    }))
}

async fn tools(State(s): State<AppState>, h: HeaderMap) -> Response {
    if !authorized(&h, &s.token) {
        return deny();
    }
    Json(json!({"tools": crate::mcp::tools()})).into_response()
}

async fn tool(
    State(s): State<AppState>,
    h: HeaderMap,
    Path(name): Path<String>,
    body: Option<Json<Value>>,
) -> Response {
    if !authorized(&h, &s.token) {
        return deny();
    }
    let args = body.map(|b| b.0).unwrap_or_else(|| json!({}));
    match s.server.call(&name, &args).await {
        Ok(content) => Json(json!({"content": content})).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error": format!("{e:#}")}))).into_response(),
    }
}

async fn mcp(State(s): State<AppState>, h: HeaderMap, Json(msg): Json<Value>) -> Response {
    if !authorized(&h, &s.token) {
        return deny();
    }
    match s.server.handle(&msg).await {
        Some(r) => Json(r).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

pub fn router(engine: Arc<Engine>, token: String) -> Router {
    let state = AppState { server: Arc::new(Server { engine }), token: Arc::new(token) };
    Router::new()
        .route("/v1/health", get(health))
        .route("/v1/tools", get(tools))
        .route("/v1/tools/{name}", post(tool))
        .route("/mcp", post(mcp))
        .with_state(state)
}

pub async fn serve(engine: Arc<Engine>, bind: &str, token: String, allow_remote: bool) -> Result<()> {
    let addr: SocketAddr = bind.parse()?;
    if !addr.ip().is_loopback() && !allow_remote {
        bail!("{addr} is reachable from other machines; pass --allow-remote if you mean it");
    }
    if token.len() < 16 {
        bail!("the API token must be at least 16 characters");
    }
    let listener = tokio::net::TcpListener::bind(addr).await?;
    eprintln!("shaheen API on http://{addr} (send Authorization: Bearer <token>)");
    axum::serve(listener, router(engine, token)).await?;
    Ok(())
}
