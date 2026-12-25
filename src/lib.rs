//! SeaDive: a fast, local-first, any-model computer-use agent.
//!
//! Layers, from the screen up:
//! - [`desk`]: one thread that owns screen capture, accessibility and input.
//! - [`frame`] and [`marks`]: change detection, downscaling, numbered element marks.
//! - [`command`]: the one-line command grammar models write, plus instant commands
//!   that need no model at all.
//! - [`safety`] and [`guard`]: a local policy outside the model, local-only
//!   confirmation, double-Escape stop and physical takeover.
//! - [`provider`] and [`decider`]: thin HTTP clients for any OpenAI-compatible
//!   server (Ollama, llama.cpp, vLLM, LM Studio, OpenRouter, Qwen, DeepSeek...)
//!   and Anthropic, plus a one-token logprob decider.
//! - [`agent`]: the observe, stream, act, verify loop.
//! - [`mcp`] and [`api`]: the same engine for Claude Code, Codex, Cursor and any
//!   HTTP client.

pub mod agent;
pub mod android;
pub mod api;
pub mod app;
pub mod audit;
// The Mac has no bar yet, so most of it waits there unused.
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
pub mod bar;
pub mod brains;
pub mod browser;
pub mod command;
pub mod config;
pub mod connect;
pub mod decider;
pub mod desk;
pub mod engine;
pub mod film;
pub mod frame;
pub mod google;
pub mod guard;
pub mod keys;
pub mod line;
pub mod listen;
pub mod live;
pub mod locked;
pub mod marks;
pub mod mcp;
pub mod memory;
pub mod notify;
pub mod ocr;
pub mod overlay;
pub mod phone;
pub mod plain;
pub mod privacy;
pub mod prompt;
pub mod prompts;
pub mod provider;
pub mod record;
pub mod report;
pub mod safety;
pub mod schedule;
pub mod skills;
pub mod suggest;
pub mod talk;
pub mod teach;
pub mod team;
pub mod timing;
pub mod tools;
pub mod triggers;
pub mod undo;
pub mod unlock;
pub mod update;
pub mod vault;
pub mod voice;

/// Milliseconds since the Unix epoch.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}
