//! "Choose your AI": finds what is already on this computer and helps to set
//! up the rest. A local model, a ChatGPT plan through OpenAI's Codex, free API
//! tiers, or a Claude plan through Claude Code.
//!
//! A Claude plan works the other way round. Anthropic does not let other
//! programs send their own requests through a Claude plan, so SeaDive never
//! does. Instead you open Claude Code yourself and it uses SeaDive's tools.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

use crate::config::Config;

/// Finds a program on the PATH. On Windows, tools installed with npm are `.cmd` files.
pub fn program(name: &str) -> Option<PathBuf> {
    let exts: &[&str] = if cfg!(windows) { &["exe", "cmd", "bat"] } else { &[""] };
    let mut dirs: Vec<PathBuf> =
        std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    let home = crate::tools::home();
    dirs.extend([home.join(".local/bin"), home.join(".npm-global/bin"), "/opt/homebrew/bin".into()]);
    if let Some(a) = std::env::var_os("APPDATA") {
        dirs.push(Path::new(&a).join("npm"));
    }
    dirs.iter().flat_map(|d| exts.iter().map(move |e| d.join(name).with_extension(e))).find(|p| p.is_file())
}

/// No black window flashing up for helper programs on Windows.
pub fn hide_window(c: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    let _ = c;
}

pub async fn codex_status() -> Result<&'static str> {
    let exe = program("codex").context("Codex is not installed")?;
    let mut c = tokio::process::Command::new(exe);
    c.args(["login", "status"]).stdin(std::process::Stdio::null()).kill_on_drop(true);
    hide_window(c.as_std_mut());
    let out = tokio::time::timeout(Duration::from_secs(15), c.output()).await.context("Codex did not answer")??;
    if !out.status.success() {
        bail!("Codex is not signed in");
    }
    Ok("signed in")
}

fn ollama_url() -> String {
    let v = std::env::var("OLLAMA_BASE_URL").ok().filter(|v| !v.is_empty());
    let v = v.unwrap_or_else(|| "http://127.0.0.1:11434/v1".into());
    v.trim_end_matches('/').trim_end_matches("/v1").to_string()
}

fn http() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().connect_timeout(Duration::from_millis(900)).build().unwrap_or_default()
}

/// The models Ollama has, when it runs.
pub async fn ollama_models() -> Result<Vec<String>> {
    let v: Value = http()
        .get(format!("{}/api/tags", ollama_url()))
        .timeout(Duration::from_secs(4))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(v["models"].as_array().into_iter().flatten().filter_map(|m| m["name"].as_str().map(String::from)).collect())
}

/// Downloads a model into Ollama. `progress` gets the share that is done, 0 to 1.
pub async fn ollama_pull(model: &str, progress: impl Fn(f32)) -> Result<()> {
    use futures_util::StreamExt;
    let ok = |c: char| c.is_ascii_alphanumeric() || "._-:/".contains(c);
    if model.is_empty() || !model.chars().all(ok) {
        bail!("{model:?} is not a model name");
    }
    let r = http().post(format!("{}/api/pull", ollama_url())).json(&json!({"model": model})).send().await;
    let mut body = r.context("Ollama is not running")?.error_for_status()?.bytes_stream();
    let mut buf = Vec::new();
    while let Some(chunk) = body.next().await {
        buf.extend_from_slice(&chunk?);
        while let Some(i) = buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = buf.drain(..=i).collect();
            let Ok(v) = serde_json::from_slice::<Value>(&line) else { continue };
            if let Some(e) = v["error"].as_str() {
                bail!("{e}");
            }
            if let (Some(done), Some(total)) = (v["completed"].as_f64(), v["total"].as_f64()) {
                // The small files after the model itself would make the bar jump back.
                if total > 1e8 {
                    progress((done / total) as f32);
                }
            }
            if v["status"] == "success" {
                return Ok(());
            }
        }
    }
    bail!("the download stopped early")
}

/// Memory a program can still get, in bytes. On Windows that is the "commit" limit,
/// which also covers what the graphics driver asks for; it can run out while the
/// graphics card is empty.
pub fn free_memory() -> Option<u64> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        return (unsafe { GlobalMemoryStatusEx(&mut m) } != 0).then_some(m.ullAvailPageFile);
    }
    #[cfg(target_os = "linux")]
    {
        let t = std::fs::read_to_string("/proc/meminfo").ok()?;
        let kb = |k: &str| t.lines().find(|l| l.starts_with(k))?.split_whitespace().nth(1)?.parse::<u64>().ok();
        return Some((kb("MemAvailable:")? + kb("SwapFree:").unwrap_or(0)) * 1024);
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    None
}

/// Local models that see well enough, best first, with their download size.
pub const LOCAL: &[(&str, u64)] =
    &[("qwen3-vl:8b", 6_190_000_000), ("qwen3-vl:4b", 3_300_000_000), ("qwen3-vl:2b", 1_900_000_000)];

/// Loading needs the model itself, and some room to work in.
fn needs(size: u64) -> u64 {
    size + size / 8 + 500_000_000
}

fn gb(b: u64) -> String {
    format!("{:.1} GB", b as f64 / 1e9)
}

/// The best local model for the memory that is free right now.
pub fn best_local() -> &'static str {
    let free = free_memory().unwrap_or(u64::MAX);
    LOCAL.iter().find(|m| needs(m.1) <= free).unwrap_or(&LOCAL[LOCAL.len() - 1]).0
}

/// Why this model cannot start now, when that is certain: it is not running yet
/// and the free memory is smaller than the model alone. Trying would only make
/// the computer slow or close other programs.
pub async fn no_room(p: &crate::provider::Provider) -> Option<String> {
    if p.vendor != "ollama" {
        return None;
    }
    // Ollama on another computer uses that one's memory.
    let here = ["127.0.0.1", "localhost", "[::1]", "0.0.0.0"].iter().any(|h| ollama_url().contains(h));
    // On Linux the graphics card's memory is not part of this number.
    if !here
        || cfg!(target_os = "linux")
            && (std::path::Path::new("/dev/nvidia0").exists() || std::path::Path::new("/dev/dri").exists())
    {
        return None;
    }
    let free = free_memory()?;
    let get = async |path: &str| -> Option<Value> {
        let r = http().get(format!("{}/api/{path}", ollama_url())).timeout(Duration::from_secs(4)).send().await.ok()?;
        r.json().await.ok()
    };
    let named = |v: &Value| {
        let l = v["models"].as_array()?;
        l.iter().find(|m| m["name"] == p.model.as_str() || m["name"] == format!("{}:latest", p.model)).cloned()
    };
    if named(&get("ps").await?).is_some() {
        return None;
    }
    let size = named(&get("tags").await?)?["size"].as_u64()?;
    (free < size).then(|| {
        format!(
            "{} needs about {} of memory and only {} is free. Close some programs or browser tabs{}, or press ✨ and choose {} or the free online AI",
            p.model,
            gb(needs(size)),
            gb(free),
            if cfg!(windows) { " and keep space free on drive C" } else { "" },
            best_local()
        )
    })
}

/// Turns an error into what to do about it. The error itself stays, for reports.
pub fn advise(error: &str) -> String {
    let low = error.to_lowercase();
    let has = |w: &[&str]| w.iter().any(|w| low.contains(w));
    let tip = if low.contains("what to do:") || low.contains("press ✨") {
        return error.into();
    } else if has(&["11434", "error sending request", "connection refused", "tcp connect", "dns error"])
        && low.contains("11434")
    {
        "start Ollama, or press ✨ and choose another AI"
    } else if has(&["no key for", "401", "invalid api key", "api key not valid", "unauthorized"]) {
        "press ✨ and paste a key, or choose another AI"
    } else if has(&[crate::provider::LIMIT, "429", "quota"]) {
        "the free limit is used up for now; press ✨ and add a second free key or use a model on your computer"
    } else if has(&["not signed in", "not logged in"]) {
        "press ✨ and sign in"
    } else if has(&["not found", "404"]) && low.contains("model") {
        "press ✨ and download the model or pick another one"
    } else if has(&["out of memory", "free memory"]) {
        "close some programs, or press ✨ and choose a smaller model"
    } else if has(&["error sending request", "dns error", "timed out", "connecting to"]) {
        "check your internet connection and try again"
    } else if has(&["no chrome, edge"]) {
        "install Chrome or Edge and try again"
    } else if has(&["did not write valid commands"]) {
        "this AI is too small for the task; press ✨ and choose a stronger one"
    } else {
        return error.into();
    };
    format!("{error}\nWhat to do: {tip}.")
}

/// Shows the AI a simple picture and checks the answer: does it work, does it see,
/// and how fast is it?
pub async fn try_it(cfg: &Config, planner: Option<&str>) -> Result<Value> {
    let mut img = image::RgbImage::from_pixel(320, 200, image::Rgb([250, 250, 250]));
    for (x, y, p) in img.enumerate_pixels_mut() {
        if (x as i32 - 160).pow(2) + (y as i32 - 100).pow(2) < 70 * 70 {
            *p = image::Rgb([225, 30, 30]);
        }
    }
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut jpeg).encode_image(&img)?;
    let p = crate::provider::chain(cfg, planner)?.remove(0);
    if let Some(why) = no_room(&p).await {
        bail!("{why}");
    }
    let t = std::time::Instant::now();
    let req = crate::provider::Request {
        system: "Answer with one word.",
        text: "What colour is the circle in the picture?",
        jpeg: Some(&jpeg),
    };
    let r = p.complete(&req).await.map_err(|e| anyhow::anyhow!("{}", advise(&format!("{e:#}"))))?;
    let low = r.to_lowercase();
    let sees = ["red", "surkh", "laal", "lal", "سرخ", "لال"].iter().any(|w| low.contains(w));
    Ok(
        json!({"ai": p.id(), "ms": t.elapsed().as_millis() as u64, "sees": sees, "said": crate::tools::clip(r.trim(), 80)}),
    )
}

/// Tries what is ready on this computer, best first, and says which one to use.
/// `best` is the first that answers and can see; without one, `next` says what to do.
pub async fn setup(cfg: &Config, say: impl Fn(String)) -> Value {
    let models = ollama_models().await.unwrap_or_default();
    let mut list: Vec<(String, String)> = Vec::new();
    let mut add = |spec: &str| {
        if !list.iter().any(|x| x.0 == spec) {
            // One name that works for `free`: the first model whose key is there.
            let one = crate::provider::expand(spec)
                .into_iter()
                .find(|s| crate::provider::Provider::parse(s, 5).is_ok_and(|p| p.ready()));
            if let Some(one) = one {
                list.push((spec.to_string(), one));
            }
        }
    };
    // What the person chose already comes first: setup never takes a working AI away.
    let chosen = cfg.planner.clone();
    let has = |spec: &str| match spec.split_once(':') {
        Some(("ollama", m)) => models.iter().any(|x| x == m || x.strip_suffix(":latest") == Some(m)),
        _ => true,
    };
    let codex = codex_status().await.is_ok();
    if has(&chosen) && (codex || !chosen.starts_with("codex")) {
        add(&chosen);
    }
    add("free");
    if codex {
        add("codex:default");
    }
    let free = free_memory().unwrap_or(u64::MAX);
    for (m, size) in LOCAL.iter().filter(|m| needs(m.1) <= free) {
        if *size > 0 && has(&format!("ollama:{m}")) {
            add(&format!("ollama:{m}"));
        }
    }
    let mut tried = Vec::new();
    for (spec, one) in list.into_iter().take(5) {
        say(format!("trying {one}"));
        let r = tokio::time::timeout(Duration::from_secs(120), try_it(cfg, Some(&one))).await;
        let v = match r {
            Ok(Ok(v)) => {
                json!({"ai": one, "ok": v["sees"], "ms": v["ms"], "why": if v["sees"] == true { "" } else { "it cannot see pictures" }})
            }
            Ok(Err(e)) => json!({"ai": one, "ok": false, "why": format!("{e:#}")}),
            Err(_) => json!({"ai": one, "ok": false, "why": "it did not answer in two minutes"}),
        };
        let ok = v["ok"] == true;
        tried.push(v);
        if ok {
            return json!({"best": spec, "tried": tried});
        }
    }
    let fits = LOCAL.iter().find(|m| needs(m.1) <= free);
    let next = match fits {
        Some((m, size)) if program("ollama").is_some() => json!({"do": "pull", "model": m, "size": gb(*size)}),
        _ => json!({"do": "key", "url": crate::keys::KNOWN.iter().find(|k| k.0 == "GEMINI_API_KEY").map(|k| k.1)}),
    };
    json!({"best": Value::Null, "tried": tried, "next": next})
}

/// Everything the "Choose your AI" panel shows.
pub async fn status(cfg: &Config) -> Value {
    let (ollama, codex) = tokio::join!(ollama_models(), codex_status());
    let local = match &ollama {
        Ok(m) => json!({"state": if m.is_empty() { "empty" } else { "ready" }, "models": m}),
        Err(_) => json!({"state": if program("ollama").is_some() { "stopped" } else { "missing" }, "models": []}),
    };
    let codex = match (&codex, program("codex").is_some()) {
        (Ok(_), _) => "ready",
        (_, true) => "signed_out",
        _ => "missing",
    };
    let keys: serde_json::Map<String, Value> = crate::keys::KNOWN
        .iter()
        .map(|(k, url)| (k.to_string(), json!({"set": crate::keys::get(k).is_some(), "url": url})))
        .collect();
    // Whether the chosen AI can answer right now.
    let models = ollama.unwrap_or_default();
    let ready = crate::provider::expand(&cfg.planner).iter().chain(&cfg.fallbacks).any(|s| match s.split_once(':') {
        Some(("ollama", m)) => models.iter().any(|x| x == m || x.strip_suffix(":latest") == Some(m)),
        Some(("codex" | "chatgpt", _)) => codex == "ready",
        _ => crate::provider::Provider::parse(s, 5).is_ok_and(|p| p.ready()),
    });
    let resting: Vec<String> = crate::provider::chain(cfg, None)
        .map(|c| c.iter().filter(|p| p.resting()).map(|p| p.id()).collect())
        .unwrap_or_default();
    json!({
        "planner": cfg.planner,
        "ready": ready,
        "local": local,
        "codex": codex,
        "claude": if program("claude").is_some() { "ready" } else { "missing" },
        "free": crate::provider::FREE,
        "keys": keys,
        "resting": resting,
        "free_memory": free_memory(),
        "best_local": best_local(),
        "local_sizes": LOCAL.iter().map(|(m, s)| json!({"name": m, "size": s, "fits": free_memory().is_none_or(|f| f >= needs(*s))})).collect::<Vec<_>>(),
    })
}

const HINT: &str =
    "The seadive tools let you see and control this computer. Call screen_observe first, then screen_act. \
SeaDive asks the user itself before risky actions.";

fn mcp_file() -> Result<PathBuf> {
    let exe = std::env::current_exe()?.display().to_string();
    let p = Config::data_dir().join("claude-mcp.json");
    std::fs::create_dir_all(Config::data_dir())?;
    std::fs::write(&p, json!({"mcpServers": {"seadive": {"command": exe, "args": ["mcp"]}}}).to_string())?;
    Ok(p)
}

/// The command that opens an assistant with SeaDive's tools connected.
pub fn assistant(name: &str, task: Option<&str>) -> Result<Command> {
    let mut c = match name {
        "claude-code" | "claude" => {
            let exe = program("claude").context("Claude Code is not installed: https://claude.com/claude-code")?;
            let mut c = Command::new(exe);
            c.arg("--mcp-config").arg(mcp_file()?);
            c.args(["--append-system-prompt", HINT, "--allowedTools", "mcp__seadive"]);
            c
        }
        "codex" => {
            let exe = program("codex").context("Codex is not installed: npm install -g @openai/codex")?;
            let me = std::env::current_exe()?.display().to_string().replace('\\', "/");
            let mut c = Command::new(exe);
            c.arg("-c").arg(format!("mcp_servers.seadive.command='{me}'"));
            c.args(["-c", "mcp_servers.seadive.args=['mcp']"]);
            c
        }
        _ => bail!("choose claude-code or codex"),
    };
    if let Some(t) = task.filter(|t| !t.trim().is_empty()) {
        // "--" first: --allowedTools takes everything up to it.
        c.arg("--").arg(t);
    }
    Ok(c)
}

/// Opens a terminal window for something only the person can do: signing in, or
/// talking to an assistant. `what` is one of a few fixed names, never free text.
pub fn open_terminal(what: &str) -> Result<()> {
    let (prog, args): (PathBuf, Vec<String>) = match what {
        "codex-login" => (program("codex").context("Codex is not installed")?, vec!["login".into()]),
        "codex-install" => {
            let npm = program("npm").context("installing Codex needs Node.js: https://nodejs.org")?;
            (npm, vec!["install".into(), "-g".into(), "@openai/codex".into()])
        }
        "claude" | "codex" => {
            let c = assistant(what, None)?;
            (c.get_program().into(), c.get_args().map(|a| a.to_string_lossy().into_owned()).collect())
        }
        _ => bail!("unknown window {what:?}"),
    };
    terminal(&prog, &args)
}

fn terminal(prog: &Path, args: &[String]) -> Result<()> {
    let dir = Config::data_dir();
    std::fs::create_dir_all(&dir)?;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // In a batch file % starts a variable; quotes cannot be part of these fixed arguments.
        let q = |s: &str| format!("\"{}\"", s.replace('%', "%%").replace('"', "'"));
        let line = std::iter::once(prog.display().to_string()).chain(args.iter().cloned());
        let line = line.map(|a| q(&a)).collect::<Vec<_>>().join(" ");
        let f = dir.join("open.cmd");
        std::fs::write(
            &f,
            format!(
                "@echo off\r\nchcp 65001 >nul\r\ntitle SeaDive\r\ncd /d \"%USERPROFILE%\"\r\ncall {line}\r\npause\r\n"
            ),
        )?;
        Command::new(&f).creation_flags(0x10).spawn().context("opening a terminal window")?;
        Ok(())
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let q = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
        let line = std::iter::once(prog.display().to_string()).chain(args.iter().cloned());
        let line = line.map(|a| q(&a)).collect::<Vec<_>>().join(" ");
        let f = dir.join("open.command");
        std::fs::write(&f, format!("#!/bin/sh\ncd \"$HOME\"\n{line}\nprintf 'Press Enter to close. '\nread _\n"))?;
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o700))?;
        if cfg!(target_os = "macos") {
            Command::new("open").arg(&f).spawn()?;
            return Ok(());
        }
        for t in ["x-terminal-emulator", "gnome-terminal", "konsole", "foot", "xterm"] {
            let sep = if t == "gnome-terminal" { "--" } else { "-e" };
            if let Some(p) = program(t) {
                Command::new(p).arg(sep).arg(&f).spawn()?;
                return Ok(());
            }
        }
        bail!("no terminal program found; run this yourself: {line}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_say_what_to_do() {
        for (e, w) in [
            ("no key for gemini", "paste a key"),
            ("gemini:x limit reached: slow down", "second free key"),
            ("error sending request for url (http://127.0.0.1:11434/v1)", "start Ollama"),
            ("Codex is not signed in", "sign in"),
        ] {
            let a = advise(e);
            assert!(a.starts_with(e) && a.contains(w), "{a}");
            assert_eq!(advise(&a), a, "said once");
        }
        assert_eq!(advise("stopped by you"), "stopped by you");
    }

    #[test]
    fn picks_a_local_model() {
        assert!(LOCAL.iter().any(|m| m.0 == best_local()));
        assert!(needs(6_190_000_000) > 7_000_000_000);
    }

    #[test]
    fn only_known_windows_open() {
        assert!(open_terminal("rm -rf /").is_err());
        assert!(assistant("bash", None).is_err());
    }

    #[test]
    fn finds_programs() {
        assert!(program(if cfg!(windows) { "cmd" } else { "sh" }).is_some());
        assert!(program("no-such-program-here").is_none());
    }
}
