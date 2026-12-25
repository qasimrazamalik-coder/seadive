//! Model providers as thin HTTP clients. One `vendor:model` string picks one:
//!
//! | string | server |
//! |---|---|
//! | `ollama:qwen3-vl:8b` | Ollama on 127.0.0.1:11434 (your GPU) |
//! | `llamacpp:<model>` | llama.cpp `llama-server` on 127.0.0.1:8080 |
//! | `vllm:<model>` | vLLM on 127.0.0.1:8000 |
//! | `lmstudio:<model>` | LM Studio on 127.0.0.1:1234 |
//! | `openai:<model>` | OpenAI |
//! | `openrouter:<vendor/model>` | OpenRouter |
//! | `anthropic:<model>` | Anthropic Messages API |
//! | `gemini:<model>` | Gemini's OpenAI-compatible endpoint |
//! | `qwen:<model>` | Alibaba DashScope (international) |
//! | `deepseek:<model>` | DeepSeek |
//! | `groq:<model>` | Groq |
//! | `xai:<model>` | xAI Grok |
//! | `mistral:<model>` | Mistral |
//! | `together:<model>` | Together AI |
//! | `compat:<model>@<base url>` | any OpenAI-compatible server |
//! | `codex:<model>` or `codex:default` | your ChatGPT plan, through OpenAI's own Codex CLI |
//! | `free` | the free tiers below, one after the other |
//! | `mock:` | scripted replies, for tests and the demo |
//!
//! Keys come from the environment, or from the ones saved in the app (`keys.rs`).

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use base64::Engine as _;
use futures_util::StreamExt;
use serde_json::{json, Value};
use tokio::sync::mpsc;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    OpenAiCompat,
    Anthropic,
    /// `codex exec`, signed in with a ChatGPT plan.
    Codex,
    Mock,
}

/// What `free` stands for: models with a free tier that can see images. Each
/// has its own daily limit, so when one runs out the next one goes on.
pub const FREE: &[&str] = &[
    "gemini:gemini-3.8-flash",
    "gemini:gemini-3.6-flash",
    "gemini:gemini-3.5-flash-lite",
    "openrouter:google/gemma-4-31b-it:free",
];

/// Models that hit a limit, and when they may be tried again.
static RESTING: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Default::default);

/// Error text of a limit, so the agent moves on instead of retrying.
pub const LIMIT: &str = "limit reached";

#[derive(Clone)]
pub struct Provider {
    pub kind: Kind,
    pub vendor: String,
    pub model: String,
    pub base_url: String,
    key_env: Option<&'static str>,
    client: reqwest::Client,
    mock: Arc<Mutex<VecDeque<String>>>,
    pub temperature: f32,
    pub max_tokens: u32,
}

impl std::fmt::Debug for Provider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.vendor, self.model)
    }
}

pub struct Request<'a> {
    pub system: &'a str,
    pub text: &'a str,
    pub jpeg: Option<&'a [u8]>,
}

#[derive(Debug, Default, Clone, serde::Serialize)]
pub struct Usage {
    pub first_token_ms: Option<u64>,
    pub total_ms: u64,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
}

impl Provider {
    pub fn parse(spec: &str, timeout_s: u64) -> Result<Self> {
        let spec = spec.trim();
        let (vendor, rest) = spec
            .split_once(':')
            .ok_or_else(|| anyhow!("model {spec:?} must look like vendor:model, e.g. ollama:qwen3-vl:8b"))?;
        let vendor = vendor.to_ascii_lowercase();
        let env_url =
            |k: &str, d: &str| std::env::var(k).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| d.to_string());
        let (kind, base, key_env, model): (Kind, String, Option<&'static str>, String) = match vendor.as_str() {
            "ollama" => {
                (Kind::OpenAiCompat, env_url("OLLAMA_BASE_URL", "http://127.0.0.1:11434/v1"), None, rest.into())
            }
            "llamacpp" | "llama.cpp" | "llama" => {
                (Kind::OpenAiCompat, env_url("LLAMACPP_BASE_URL", "http://127.0.0.1:8080/v1"), None, rest.into())
            }
            "vllm" | "sglang" => {
                (Kind::OpenAiCompat, env_url("VLLM_BASE_URL", "http://127.0.0.1:8000/v1"), None, rest.into())
            }
            "lmstudio" => {
                (Kind::OpenAiCompat, env_url("LMSTUDIO_BASE_URL", "http://127.0.0.1:1234/v1"), None, rest.into())
            }
            "openai" => (
                Kind::OpenAiCompat,
                env_url("OPENAI_BASE_URL", "https://api.openai.com/v1"),
                Some("OPENAI_API_KEY"),
                rest.into(),
            ),
            "openrouter" => {
                (Kind::OpenAiCompat, "https://openrouter.ai/api/v1".into(), Some("OPENROUTER_API_KEY"), rest.into())
            }
            "gemini" | "google" => (
                Kind::OpenAiCompat,
                "https://generativelanguage.googleapis.com/v1beta/openai".into(),
                Some("GEMINI_API_KEY"),
                rest.into(),
            ),
            "qwen" | "dashscope" => (
                Kind::OpenAiCompat,
                env_url("DASHSCOPE_BASE_URL", "https://dashscope-intl.aliyuncs.com/compatible-mode/v1"),
                Some("DASHSCOPE_API_KEY"),
                rest.into(),
            ),
            "deepseek" => {
                (Kind::OpenAiCompat, "https://api.deepseek.com/v1".into(), Some("DEEPSEEK_API_KEY"), rest.into())
            }
            "groq" => (Kind::OpenAiCompat, "https://api.groq.com/openai/v1".into(), Some("GROQ_API_KEY"), rest.into()),
            "xai" | "grok" => (Kind::OpenAiCompat, "https://api.x.ai/v1".into(), Some("XAI_API_KEY"), rest.into()),
            "mistral" => (Kind::OpenAiCompat, "https://api.mistral.ai/v1".into(), Some("MISTRAL_API_KEY"), rest.into()),
            "together" => {
                (Kind::OpenAiCompat, "https://api.together.xyz/v1".into(), Some("TOGETHER_API_KEY"), rest.into())
            }
            "anthropic" | "claude" => (
                Kind::Anthropic,
                env_url("ANTHROPIC_BASE_URL", "https://api.anthropic.com"),
                Some("ANTHROPIC_API_KEY"),
                rest.into(),
            ),
            "compat" | "openai-compatible" => {
                let (m, url) = rest.rsplit_once('@').ok_or_else(|| {
                    anyhow!("use compat:<model>@<base url>, e.g. compat:qwen3-vl@http://127.0.0.1:9000/v1")
                })?;
                (Kind::OpenAiCompat, url.into(), Some("SEADIVE_API_KEY"), m.into())
            }
            "codex" | "chatgpt" => (Kind::Codex, String::new(), None, rest.into()),
            "mock" => (Kind::Mock, String::new(), None, rest.into()),
            v => bail!("unknown vendor {v:?}; see `seadive doctor` for the list"),
        };
        if model.is_empty() && kind != Kind::Mock {
            bail!("no model name in {spec:?}");
        }
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(timeout_s.max(5)))
            .connect_timeout(Duration::from_secs(5))
            .build()?;
        Ok(Self {
            kind,
            vendor,
            model,
            base_url: base.trim_end_matches('/').to_string(),
            key_env,
            client,
            mock: Arc::new(Mutex::new(VecDeque::new())),
            temperature: 0.1,
            max_tokens: 400,
        })
    }

    /// A scripted provider that answers with `replies` in order.
    pub fn mock(replies: Vec<String>) -> Self {
        let p = Self::parse("mock:", 10).expect("mock parses");
        *p.mock.lock().unwrap() = replies.into();
        p
    }

    pub fn is_local(&self) -> bool {
        self.kind == Kind::Mock
            || self.base_url.contains("127.0.0.1")
            || self.base_url.contains("localhost")
            || self.base_url.contains("[::1]")
    }

    fn key(&self) -> Result<Option<String>> {
        match self.key_env {
            None => Ok(None),
            Some(k) => match crate::keys::get(k) {
                Some(v) => Ok(Some(v)),
                // Self-hosted compat servers often need no key.
                None if k == "SEADIVE_API_KEY" => Ok(None),
                None => bail!("no key for {}: add it in the app under Choose your AI, or set {k}", self.vendor),
            },
        }
    }

    pub fn id(&self) -> String {
        format!("{}:{}", self.vendor, self.model)
    }

    /// Whether it hit a limit a moment ago.
    pub fn resting(&self) -> bool {
        RESTING.lock().unwrap().get(&self.id()).is_some_and(|t| *t > Instant::now())
    }

    /// Whether it can be used at all: a key is there, or none is needed.
    pub fn ready(&self) -> bool {
        self.key().is_ok()
    }

    /// Notes a limit and says when to come back.
    fn limited(&self, retry_after: Option<u64>, detail: &str) -> anyhow::Error {
        let d = detail.to_lowercase();
        let daily = d.contains("perday") || d.contains("per day") || d.contains("per-day") || d.contains("daily");
        let wait = if daily { 3600 } else { retry_after.unwrap_or(60).clamp(5, 3600) };
        RESTING.lock().unwrap().insert(self.id(), Instant::now() + Duration::from_secs(wait));
        anyhow!("{} {LIMIT}: {}", self.id(), truncate(detail.trim(), 160))
    }

    /// How this model writes positions. Several families answer on a 0-1000
    /// scale whatever the picture's size is.
    pub fn coords(&self) -> crate::config::CoordSpace {
        let m = self.model.to_ascii_lowercase();
        let per_mille = ["qwen3", "gemini", "gemma", "glm-4", "glm-5", "internvl"];
        if per_mille.iter().any(|f| m.contains(f)) {
            crate::config::CoordSpace::Norm1000
        } else {
            crate::config::CoordSpace::Pixels
        }
    }

    fn openai_messages(req: &Request) -> Value {
        let mut user = vec![json!({"type": "text", "text": req.text})];
        if let Some(j) = req.jpeg {
            let b64 = base64::engine::general_purpose::STANDARD.encode(j);
            user.push(json!({"type": "image_url", "image_url": {"url": format!("data:image/jpeg;base64,{b64}")}}));
        }
        json!([{"role": "system", "content": req.system}, {"role": "user", "content": user}])
    }

    /// Streams the reply. Text chunks go to `tx` as they arrive.
    pub async fn stream(&self, req: &Request<'_>, tx: mpsc::Sender<String>) -> Result<Usage> {
        let t0 = Instant::now();
        let mut usage = Usage::default();
        match self.kind {
            Kind::Mock => {
                let reply =
                    self.mock.lock().unwrap().pop_front().unwrap_or_else(|| "done \"no more scripted replies\"".into());
                for chunk in reply.split_inclusive(['\n', ' ']) {
                    usage.first_token_ms.get_or_insert(t0.elapsed().as_millis() as u64);
                    if tx.send(chunk.to_string()).await.is_err() {
                        break;
                    }
                }
            }
            Kind::Codex => {
                let text = self.codex(req).await?;
                usage.first_token_ms = Some(t0.elapsed().as_millis() as u64);
                let _ = tx.send(text).await;
            }
            Kind::OpenAiCompat => {
                let body = json!({
                    "model": self.model,
                    "messages": Self::openai_messages(req),
                    "stream": true,
                    "temperature": self.temperature,
                    "max_tokens": self.max_tokens,
                });
                let mut rb = self.client.post(format!("{}/chat/completions", self.base_url)).json(&body);
                if let Some(k) = self.key()? {
                    rb = rb.bearer_auth(k);
                }
                let resp = rb.send().await.with_context(|| format!("connecting to {}", self.base_url))?;
                let status = resp.status();
                if !status.is_success() {
                    let after = retry_after(resp.headers());
                    let text = resp.text().await.unwrap_or_default();
                    if status.as_u16() == 429 {
                        return Err(self.limited(after, &text));
                    }
                    if self.is_local() && text.to_lowercase().contains("out of memory") {
                        bail!("{} does not fit in this computer's free memory: close some programs or tabs, or use a smaller model such as qwen3-vl:4b", self.model);
                    }
                    bail!("{} returned {status}: {}", self.vendor, truncate(&text, 400));
                }
                let mut sse = Sse::default();
                let mut body = resp.bytes_stream();
                'outer: while let Some(chunk) = body.next().await {
                    for data in sse.push(&chunk?) {
                        if data == "[DONE]" {
                            break 'outer;
                        }
                        let Ok(v) = serde_json::from_str::<Value>(&data) else { continue };
                        if let Some(u) = v.get("usage").filter(|u| !u.is_null()) {
                            usage.input_tokens = u["prompt_tokens"].as_u64();
                            usage.output_tokens = u["completion_tokens"].as_u64();
                        }
                        if let Some(t) = v["choices"][0]["delta"]["content"].as_str() {
                            if !t.is_empty() {
                                usage.first_token_ms.get_or_insert(t0.elapsed().as_millis() as u64);
                                if tx.send(t.to_string()).await.is_err() {
                                    break 'outer;
                                }
                            }
                        }
                    }
                }
            }
            Kind::Anthropic => {
                let mut content = Vec::new();
                if let Some(j) = req.jpeg {
                    let b64 = base64::engine::general_purpose::STANDARD.encode(j);
                    content.push(
                        json!({"type": "image", "source": {"type": "base64", "media_type": "image/jpeg", "data": b64}}),
                    );
                }
                content.push(json!({"type": "text", "text": req.text}));
                let body = json!({
                    "model": self.model,
                    // The rules are the same every step: the API keeps them ready instead of reading them again.
                    "system": [{"type": "text", "text": req.system, "cache_control": {"type": "ephemeral"}}],
                    "max_tokens": self.max_tokens,
                    "temperature": self.temperature,
                    "stream": true,
                    "messages": [{"role": "user", "content": content}],
                });
                let key = self.key()?.unwrap_or_default();
                let resp = self
                    .client
                    .post(format!("{}/v1/messages", self.base_url))
                    .header("x-api-key", key)
                    .header("anthropic-version", "2023-06-01")
                    .json(&body)
                    .send()
                    .await
                    .context("connecting to Anthropic")?;
                let status = resp.status();
                if !status.is_success() {
                    let after = retry_after(resp.headers());
                    let text = resp.text().await.unwrap_or_default();
                    if status.as_u16() == 429 {
                        return Err(self.limited(after, &text));
                    }
                    bail!("anthropic returned {status}: {}", truncate(&text, 400));
                }
                let mut sse = Sse::default();
                let mut body = resp.bytes_stream();
                'outer2: while let Some(chunk) = body.next().await {
                    for data in sse.push(&chunk?) {
                        let Ok(v) = serde_json::from_str::<Value>(&data) else { continue };
                        match v["type"].as_str() {
                            Some("content_block_delta") => {
                                if let Some(t) = v["delta"]["text"].as_str() {
                                    usage.first_token_ms.get_or_insert(t0.elapsed().as_millis() as u64);
                                    if tx.send(t.to_string()).await.is_err() {
                                        break 'outer2;
                                    }
                                }
                            }
                            Some("message_start") => {
                                usage.input_tokens = v["message"]["usage"]["input_tokens"].as_u64()
                            }
                            Some("message_delta") => usage.output_tokens = v["usage"]["output_tokens"].as_u64(),
                            Some("message_stop") => break 'outer2,
                            Some("error") => bail!("anthropic error: {}", v["error"]["message"]),
                            _ => {}
                        }
                    }
                }
            }
        }
        usage.total_ms = t0.elapsed().as_millis() as u64;
        Ok(usage)
    }

    /// One question to OpenAI's Codex CLI, which is signed in with the person's
    /// ChatGPT plan. It only answers: no shell, no files, no web, no saved session.
    async fn codex(&self, req: &Request<'_>) -> Result<String> {
        use tokio::io::AsyncWriteExt;
        let exe = crate::brains::program("codex").context("Codex is not installed: see Choose your AI in the app")?;
        let dir = std::env::temp_dir().join(format!("seadive-codex-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir)?;
        struct Tidy(std::path::PathBuf);
        impl Drop for Tidy {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _tidy = Tidy(dir.clone());
        let out = dir.join("reply.txt");
        let mut c = tokio::process::Command::new(exe);
        c.args(["exec", "--ephemeral", "--skip-git-repo-check", "--ignore-user-config", "--ignore-rules"]);
        c.args(["--sandbox", "read-only", "--web-search", "disabled", "--no-subagents", "--effort", "low"]);
        for f in ["shell_tool", "unified_exec", "apps", "plugins", "browser_use", "computer_use", "image_generation"] {
            c.args(["--disable", f]);
        }
        c.arg("--cd").arg(&dir).arg("--output-last-message").arg(&out);
        if !matches!(self.model.as_str(), "default" | "auto") {
            c.args(["--model", &self.model]);
        }
        if let Some(j) = req.jpeg {
            let p = dir.join("screen.jpg");
            std::fs::write(&p, j)?;
            c.arg(format!("--image={}", p.display()));
        }
        c.arg("-");
        c.stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        crate::brains::hide_window(c.as_std_mut());
        let mut child = c.spawn().context("starting Codex")?;
        let prompt = format!(
            "{}\n\nAnswer with the commands only. Do not use any tools of your own.\n\n{}",
            req.system, req.text
        );
        if let Some(mut i) = child.stdin.take() {
            i.write_all(prompt.as_bytes()).await?;
        }
        let r = child.wait_with_output().await?;
        let err = String::from_utf8_lossy(&r.stderr);
        if !r.status.success() {
            let low = err.to_lowercase();
            if low.contains("not logged in") || low.contains("codex login") {
                bail!("Codex is not signed in: press Sign in with ChatGPT under Choose your AI");
            }
            if low.contains("usage limit") || low.contains("rate limit") || low.contains("429") {
                return Err(self.limited(None, err.lines().last().unwrap_or("")));
            }
            bail!("Codex: {}", truncate(err.trim().lines().last().unwrap_or("failed"), 300));
        }
        std::fs::read_to_string(&out).context("Codex gave no reply")
    }

    /// Whole reply as one string.
    pub async fn complete(&self, req: &Request<'_>) -> Result<String> {
        let (tx, mut rx) = mpsc::channel(256);
        let this = self.clone();
        let (system, text, jpeg) = (req.system.to_string(), req.text.to_string(), req.jpeg.map(|j| j.to_vec()));
        let h = tokio::spawn(async move {
            this.stream(&Request { system: &system, text: &text, jpeg: jpeg.as_deref() }, tx).await
        });
        let mut out = String::new();
        while let Some(t) = rx.recv().await {
            out.push_str(&t);
        }
        h.await??;
        Ok(out)
    }

    /// Probability of each choice from the first generated token, in one
    /// forward pass. Errors when the server returns no logprobs.
    pub async fn first_token_probs(&self, req: &Request<'_>, choices: &[&str]) -> Result<Vec<f32>> {
        if self.kind != Kind::OpenAiCompat {
            bail!("logprobs need an OpenAI-compatible server");
        }
        let body = json!({
            "model": self.model,
            "messages": Self::openai_messages(req),
            "max_tokens": 1,
            "temperature": 0,
            "logprobs": true,
            "top_logprobs": 10,
        });
        let mut rb = self.client.post(format!("{}/chat/completions", self.base_url)).json(&body);
        if let Some(k) = self.key()? {
            rb = rb.bearer_auth(k);
        }
        let v: Value = rb.send().await?.error_for_status()?.json().await?;
        let tops = v["choices"][0]["logprobs"]["content"][0]["top_logprobs"]
            .as_array()
            .ok_or_else(|| anyhow!("no logprobs in reply"))?;
        let mut probs = vec![0f32; choices.len()];
        for t in tops {
            let tok = t["token"].as_str().unwrap_or("").trim().to_ascii_lowercase();
            let lp = t["logprob"].as_f64().unwrap_or(f64::NEG_INFINITY);
            if tok.is_empty() {
                continue;
            }
            for (i, c) in choices.iter().enumerate() {
                let c = c.to_ascii_lowercase();
                if c.starts_with(&tok) || tok.starts_with(&c) {
                    probs[i] += lp.exp() as f32;
                    break;
                }
            }
        }
        let sum: f32 = probs.iter().sum();
        if sum <= 0.0 {
            bail!("no choice among the top tokens");
        }
        Ok(probs.iter().map(|p| p / sum).collect())
    }

    /// Fetches the server's model list. Used by `doctor`.
    pub async fn ping(&self) -> Result<String> {
        match self.kind {
            Kind::Mock => Ok("mock".into()),
            Kind::Codex => crate::brains::codex_status().await.map(|s| s.to_string()),
            Kind::Anthropic => {
                self.key()?;
                Ok("key present".into())
            }
            Kind::OpenAiCompat => {
                let mut rb = self.client.get(format!("{}/models", self.base_url));
                if let Some(k) = self.key()? {
                    rb = rb.bearer_auth(k);
                }
                let v: Value = rb.send().await?.error_for_status()?.json().await?;
                let ids: Vec<String> = v["data"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|m| m["id"].as_str().map(String::from)).collect())
                    .unwrap_or_default();
                let found = ids.iter().any(|i| i == &self.model);
                Ok(format!("{} models{}", ids.len(), if found { ", model found" } else { ", model NOT in the list" }))
            }
        }
    }
}

/// The planner followed by its fallbacks, with the config's sampling settings.
pub fn chain(cfg: &crate::config::Config, primary: Option<&str>) -> Result<Vec<Provider>> {
    let mut specs: Vec<String> = Vec::new();
    for s in std::iter::once(primary.unwrap_or(&cfg.planner)).chain(cfg.fallbacks.iter().map(String::as_str)) {
        for s in expand(s) {
            if !specs.contains(&s) {
                specs.push(s);
            }
        }
    }
    let all: Vec<Provider> = specs.iter().map(|s| tuned(cfg, s)).collect::<Result<_>>()?;
    // Models without a key would only slow the switch down. With none ready, keep
    // them all so the error says which key is missing.
    let ready: Vec<Provider> = all.iter().filter(|p| p.ready()).cloned().collect();
    Ok(if ready.is_empty() { all } else { ready })
}

/// `free` becomes the list of free models; anything else stays as it is.
pub fn expand(spec: &str) -> Vec<String> {
    match spec.trim() {
        "free" => FREE.iter().map(|s| s.to_string()).collect(),
        s => vec![s.to_string()],
    }
}

/// A provider with the config's sampling settings.
pub fn tuned(cfg: &crate::config::Config, spec: &str) -> Result<Provider> {
    let mut p = Provider::parse(spec, cfg.request_timeout_s)?;
    p.temperature = cfg.temperature as f32;
    p.max_tokens = cfg.max_tokens;
    Ok(p)
}

fn retry_after(h: &reqwest::header::HeaderMap) -> Option<u64> {
    h.get("retry-after")?.to_str().ok()?.trim().parse::<f64>().ok().map(|s| s.ceil() as u64)
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        s.chars().take(n).collect::<String>() + "..."
    }
}

/// A reply without the model's `<think>` part.
pub fn no_thoughts(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("<think>") {
        out.push_str(&rest[..i]);
        rest = rest[i..].find("</think>").map(|j| &rest[i + j + 8..]).unwrap_or("");
    }
    out.push_str(rest);
    // Some servers leave out the first tag.
    match out.rsplit_once("</think>") {
        Some((_, r)) => r.to_string(),
        None => out,
    }
}

/// Server-sent events: yields the `data:` payloads of complete events.
#[derive(Default)]
pub struct Sse {
    // Bytes, because a letter can arrive in two pieces.
    buf: Vec<u8>,
}

impl Sse {
    pub fn push(&mut self, bytes: &[u8]) -> Vec<String> {
        self.buf.extend_from_slice(bytes);
        let mut out = Vec::new();
        while let Some(pos) = self.buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&line);
            let line = line.trim_end_matches(['\r', '\n']);
            if let Some(d) = line.strip_prefix("data:") {
                out.push(d.trim_start().to_string());
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_provider_strings() {
        let p = Provider::parse("ollama:qwen3-vl:8b", 30).unwrap();
        assert_eq!((p.model.as_str(), p.base_url.as_str()), ("qwen3-vl:8b", "http://127.0.0.1:11434/v1"));
        assert!(p.is_local());
        let c = Provider::parse("compat:my-model@http://10.0.0.5:9000/v1/", 30).unwrap();
        assert_eq!((c.model.as_str(), c.base_url.as_str()), ("my-model", "http://10.0.0.5:9000/v1"));
        assert_eq!(Provider::parse("anthropic:claude-haiku-5-5", 30).unwrap().kind, Kind::Anthropic);
        assert!(Provider::parse("nope", 30).is_err());
        assert!(Provider::parse("whatever:x", 30).is_err());
        assert_eq!(Provider::parse("codex:default", 30).unwrap().kind, Kind::Codex);
        assert!(expand("free").len() > 2 && expand("ollama:x") == ["ollama:x"]);
        assert!(FREE.iter().all(|f| Provider::parse(f, 5).is_ok()));
    }

    #[test]
    fn letters_and_thoughts() {
        let text = "data: یہ اردو ہے 🐳\n";
        for n in 1..9 {
            let mut sse = Sse::default();
            let got: Vec<String> = text.as_bytes().chunks(n).flat_map(|c| sse.push(c)).collect();
            assert_eq!(got, ["یہ اردو ہے 🐳"], "pieces of {n}");
        }
        assert_eq!(no_thoughts("<think>part: a</think>single"), "single");
        assert_eq!(no_thoughts("hmm</think>ok <think>more"), "ok ");
        assert_eq!(no_thoughts("plain"), "plain");
    }

    #[test]
    fn knows_who_answers_in_thousandths() {
        use crate::config::CoordSpace::*;
        for (s, c) in [
            ("ollama:qwen3-vl:8b", Norm1000),
            ("gemini:gemini-3.8-flash", Norm1000),
            ("openrouter:google/gemma-4-31b-it:free", Norm1000),
            ("anthropic:claude-sonnet-5-6", Pixels),
            ("codex:default", Pixels),
        ] {
            assert_eq!(Provider::parse(s, 5).unwrap().coords(), c, "{s}");
        }
    }

    #[test]
    fn a_limit_rests_the_model() {
        let p = Provider::parse("ollama:rest-test", 5).unwrap();
        assert!(!p.resting());
        assert!(p.limited(Some(20), "Too many requests").to_string().contains(LIMIT));
        assert!(p.resting());
    }

    #[test]
    fn sse_splits_across_chunks() {
        let mut s = Sse::default();
        assert!(s.push(b"data: {\"a\":").is_empty());
        assert_eq!(s.push(b"1}\n\nevent: x\ndata: [DONE]\n"), vec!["{\"a\":1}", "[DONE]"]);
    }

    #[tokio::test]
    async fn mock_streams_in_order() {
        let p = Provider::mock(vec!["click #1\ntype \"hi\"".into(), "done".into()]);
        let r = Request { system: "", text: "", jpeg: None };
        assert_eq!(p.complete(&r).await.unwrap(), "click #1\ntype \"hi\"");
        assert_eq!(p.complete(&r).await.unwrap(), "done");
    }
}
