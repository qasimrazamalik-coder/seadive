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
