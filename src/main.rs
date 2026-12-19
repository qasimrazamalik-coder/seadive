use std::io::IsTerminal;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use tokio::sync::mpsc;

use seadive::agent::{self, Event, RunOpts, State};
use seadive::config::Config;
use seadive::decider::Decider;
use seadive::desk::{fake::Fake, native::Native, DeskHandle, Desktop};
use seadive::engine::{Engine, ObserveOpts, Status};
use seadive::provider::{Provider, Request};
use seadive::safety::{Autonomy, Confirmer, Mode};
use seadive::timing::{percentile, Log};

#[derive(Parser)]
#[command(name = "seadive", version, about = "Fast, local-first computer-use agent. Any model, MCP and HTTP APIs.")]
struct Cli {
    /// Config file (default: the platform config folder, seadive/config.toml).
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    /// Use the built-in simulated app instead of the real screen.
    #[arg(long, global = true)]
    fake: bool,
    /// What to control: desktop, android or android:<serial>. Overrides the config.
    #[arg(long, global = true)]
    device: Option<String>,
    #[command(subcommand)]
    cmd: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Carry out a task: `seadive run "open github.com and search for rust"`.
    Run {
        task: Vec<String>,
        /// Model as vendor:model, e.g. ollama:qwen3-vl:8b or anthropic:claude-sonnet-5-5.
        #[arg(long, short)]
        planner: Option<String>,
        /// Optional yes/no verifier model with logprobs.
        #[arg(long)]
        decider: Option<String>,
        /// drive, guide or dry-run.
        #[arg(long, short)]
        mode: Option<Mode>,
        /// careful, balanced or full.
        #[arg(long, short)]
        autonomy: Option<Autonomy>,
        /// Speak answers and the final summary out loud.
        #[arg(long, short)]
        speak: bool,
        #[arg(long)]
        max_steps: Option<u32>,
    },
    /// Save a screenshot as the model sees it and list the controls.
    Observe {
        #[arg(long, default_value = "seadive-screen.jpg")]
        out: PathBuf,
        #[arg(long)]
        no_marks: bool,
        /// Print JSON instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Run command lines directly: `seadive act "press ctrl+t" "type \"hi\""`.
    Act { lines: Vec<String> },
    /// Speak text out loud.
    Say { text: Vec<String> },
    /// Turn an audio file into text with the configured speech-to-text server.
    Transcribe { file: PathBuf },
    /// MCP server on stdio, for Claude Code, Claude Desktop, Codex, Cursor...
    Mcp,
    /// Open the SeaDive app in your browser (starts the local server).
    Ui {
        #[arg(long)]
        bind: Option<String>,
        /// Also listen on your Wi-Fi so your phone can use it.
        #[arg(long)]
        phone: bool,
    },
    /// Local HTTP server: the web app, tools and MCP over HTTP.
    Serve {
        #[arg(long)]
        bind: Option<String>,
        /// Bearer token; generated and printed when not set.
        #[arg(long, env = "SEADIVE_TOKEN", hide_env_values = true)]
        token: Option<String>,
        #[arg(long)]
        allow_remote: bool,
    },
    /// Check capture, input guard, models and voice.
    Doctor,
    /// Measure capture, encoding and model latency.
    Bench {
        #[arg(long, default_value_t = 30)]
        n: usize,
        /// Also time the planner's first token on the current screen.
        #[arg(long)]
        model: bool,
    },
    /// Show or apply the MCP setup for a client.
    Connect {
        /// claude-code, codex, claude-desktop, cursor, windsurf, gemini, vscode or lmstudio.
        client: String,
        /// Make the change instead of printing it.
        #[arg(long)]
        apply: bool,
    },
    /// Install the SeaDive skill for Claude Code or Codex, or print it to paste into any AI.
    Skill {
        /// claude-code, codex or all.
        #[arg(long)]
        install: Option<String>,
        /// Install into this skills folder instead.
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Watch the agent solve a task in the built-in simulated app, no model needed.
    Demo,
    /// Print the config path, or write a starter config with `--init`.
    Config {
        #[arg(long)]
        init: bool,
    },
}

fn start_desk(device: &str) -> Result<DeskHandle> {
    let device = device.trim().to_string();
    if device == "fake" {
        DeskHandle::spawn(|| Ok(Box::new(Fake::default()) as Box<dyn Desktop>))
    } else if let Some(rest) = device.strip_prefix("android") {
        let serial = rest.strip_prefix(':').filter(|s| !s.is_empty()).map(String::from);
        DeskHandle::spawn(move || Ok(Box::new(seadive::android::Android::new(serial)?) as Box<dyn Desktop>))
    } else if device.is_empty() || device == "desktop" {
        DeskHandle::spawn(|| Ok(Box::new(Native::new()?) as Box<dyn Desktop>))
    } else {
        bail!("unknown device {device:?}: use desktop, android or android:<serial>")
    }
}

fn engine(cfg: Config, confirmer: Confirmer, log: bool) -> Result<Arc<Engine>> {
    let desk = start_desk(&cfg.device).context("starting screen and input")?;
    let log = if log { Log::open(cfg.log_dir()) } else { Log::none() };
    Ok(Engine::new(cfg, desk, confirmer, log))
}

fn planner(cfg: &Config, over: Option<&str>) -> Result<Provider> {
    Ok(seadive::provider::chain(cfg, over)?.remove(0))
}

fn color() -> bool {
    std::io::stderr().is_terminal()
}

fn paint(code: &str, s: &str) -> String {
    if color() {
        format!("\x1b[{code}m{s}\x1b[0m")
    } else {
        s.to_string()
    }
}

async fn print_events(mut rx: mpsc::UnboundedReceiver<Event>) {
    while let Some(ev) = rx.recv().await {
        match ev {
            Event::Status { text } => eprintln!("{}", paint("2", &format!("· {text}"))),
            Event::Line { text } => eprintln!("{} {}", paint("36", "›"), text),
            Event::Action { outcome } => {
                let c = match outcome.status {
                    Status::Done | Status::Pointed => "32",
                    Status::Skipped => "33",
                    _ => "31",
                };
                eprintln!(
                    "  {} {} {}",
                    paint(c, &format!("{:?}", outcome.status).to_lowercase()),
                    outcome.message,
                    paint("2", &format!("({} ms + settle {} ms)", outcome.exec_ms, outcome.settle_ms))
                );
            }
            Event::Answer { text } => println!("{text}"),
        }
    }
}

async fn run_task(e: Arc<Engine>, p: Vec<Provider>, d: Option<Decider>, task: &str, opts: RunOpts) -> Result<State> {
    let (tx, rx) = mpsc::unbounded_channel();
    let printer = tokio::spawn(print_events(rx));
    let e2 = e.clone();
    // Ctrl+C stops the task cleanly, releasing held keys.
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            e2.guard.request_stop();
            e2.speaker.stop();
        }
    });
    let out = agent::run(&e, &p, d.as_ref(), task, opts, "cli", &tx).await;
    drop(tx);
    let _ = printer.await;
    let colour = if out.state == State::Done { "1;32" } else { "1;33" };
    eprintln!(
        "{} {} {}",
        paint(colour, &format!("{:?}", out.state).to_lowercase()),
        out.summary,
        paint("2", &format!("({} steps, {:.1} s)", out.steps, out.ms as f64 / 1000.0))
    );
    if out.state == State::Done && !out.summary.is_empty() && out.answers.is_empty() {
        println!("{}", out.summary);
    }
    if let Some(p) = &e.log.path {
        eprintln!("{}", paint("2", &format!("timings: {}", p.display())));
    }
    Ok(out.state)
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let quiet = matches!(cli.cmd, Command::Mcp);
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_env("SEADIVE_LOG").unwrap_or_else(|_| {
            tracing_subscriber::EnvFilter::new(if quiet { "seadive=warn" } else { "seadive=info" })
        }))
        .with_target(false)
        .init();
    let mut cfg = Config::load(cli.config.as_ref())?;
    if cli.fake {
        cfg.device = "fake".into();
    } else if let Some(d) = &cli.device {
        cfg.device = d.clone();
    }

    match cli.cmd {
        Command::Run { task, planner: p, decider, mode, autonomy, speak, max_steps } => {
            let task = task.join(" ");
            if task.trim().is_empty() {
                bail!("give a task, e.g. seadive run \"open notepad and type hello\"");
            }
            if let Some(m) = mode {
                cfg.mode = m;
            }
            if let Some(a) = autonomy {
                cfg.autonomy = a;
            }
            if decider.is_some() {
                cfg.decider = decider;
            }
            let chain = seadive::provider::chain(&cfg, p.as_deref())?;
            let pl = chain[0].clone();
            let dec = match &cfg.decider {
                Some(d) => Some(Decider { provider: Provider::parse(d, 30)? }),
                None => None,
            };
            eprintln!(
                "{}",
                paint(
                    "1",
                    &format!(
                        "seadive · {} · {} · {:?} · {:?}{}",
                        cfg.device,
                        pl.vendor.clone() + ":" + &pl.model,
                        cfg.mode,
                        cfg.autonomy,
                        if pl.is_local() { " · local model" } else { " · screenshots go to this API" }
                    )
                )
            );
            if chain.len() > 1 {
                eprintln!(
                    "{}",
                    paint(
                        "2",
                        &format!(
                            "fallbacks: {}",
                            chain[1..].iter().map(|p| format!("{p:?}")).collect::<Vec<_>>().join(", ")
                        )
                    )
                );
            }
            eprintln!("{}", paint("2", "Esc twice or Ctrl+C stops it. Touching the mouse pauses it until you let go."));
            let e = engine(cfg, Confirmer::Terminal, true)?;
            let st = run_task(e, chain, dec, &task, RunOpts { speak, max_steps }).await?;
            if !matches!(st, State::Done | State::NeedsInput) {
                std::process::exit(2);
            }
        }
        Command::Observe { out, no_marks, json } => {
            let e = engine(cfg, Confirmer::Deny, false)?;
            let o = e.observe(ObserveOpts { elements: true, marks: !no_marks }).await?;
            std::fs::write(&out, &o.jpeg)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&*o)?);
            } else {
                print!("{}", seadive::mcp::describe_observation(&o));
                eprintln!(
                    "saved {} (capture {} ms, controls {} ms, encode {} ms)",
                    out.display(),
                    o.capture_ms,
                    o.elements_ms,
                    o.encode_ms
                );
            }
        }
        Command::Act { lines } => {
            let e = engine(cfg, Confirmer::Terminal, false)?;
            e.observe(ObserveOpts { elements: true, marks: false }).await?;
            e.guard.begin_task();
            for raw in lines.iter().flat_map(|l| l.lines()) {
                match seadive::command::parse_line(raw)? {
                    None => eprintln!("skipped (not a command): {raw}"),
                    Some(c) => {
                        let o = e.execute(&c, None, true).await;
                        eprintln!("{} -> {:?}: {}", o.line, o.status, o.message);
                        if let Some(out) = &o.output {
                            println!("{out}");
                        }
                        if matches!(o.status, Status::Interrupted | Status::Denied | Status::Failed) {
                            std::process::exit(2);
                        }
                    }
                }
            }
            e.speaker.say_and_wait("").await.ok();
        }
        Command::Say { text } => {
            let s = seadive::voice::Speaker::new(if cfg.tts == "off" { "system" } else { &cfg.tts });
            s.say_and_wait(&text.join(" ")).await?;
        }
        Command::Transcribe { file } => {
            let spec = cfg
                .stt
                .clone()
                .context("set stt in the config, e.g. compat:Systran/faster-whisper-small@http://127.0.0.1:8000/v1")?;
            println!("{}", seadive::voice::transcribe(&spec, &file, None).await?);
        }
        Command::Mcp => {
            let e = engine(cfg, Confirmer::Dialog, true)?;
            seadive::mcp::serve_stdio(e).await?;
        }
        Command::Ui { bind, phone } => {
            let bind = bind.unwrap_or_else(|| if phone { "0.0.0.0:8770".into() } else { cfg.api_bind.clone() });
            let token = saved_token()?;
            let e = engine(cfg, Confirmer::Dialog, true)?;
            seadive::api::serve(e, &bind, token, phone, true).await?;
        }
        Command::Serve { bind, token, allow_remote } => {
            let bind = bind.unwrap_or_else(|| cfg.api_bind.clone());
            let token = match token {
                Some(t) => t,
                None => saved_token()?,
            };
            let e = engine(cfg, Confirmer::Dialog, true)?;
            seadive::api::serve(e, &bind, token, allow_remote, false).await?;
        }
        Command::Doctor => doctor(cfg).await?,
        Command::Bench { n, model } => bench(cfg, n, model).await?,
        Command::Connect { client, apply } => connect(&client, apply)?,
        Command::Skill { install, dir } => skill(install.as_deref(), dir.as_deref())?,
        Command::Demo => demo(cfg).await?,
        Command::Config { init } => {
            let path = cli.config.unwrap_or_else(Config::default_path);
            if init {
                if path.exists() {
                    bail!("{} already exists", path.display());
                }
                std::fs::create_dir_all(path.parent().unwrap_or(std::path::Path::new(".")))?;
                std::fs::write(&path, Config::default().to_toml())?;
                eprintln!("wrote {}", path.display());
            } else {
                println!("{}", path.display());
                print!("{}", cfg.to_toml());
            }
        }
    }
    Ok(())
}

/// SEADIVE_TOKEN, or a random token kept in the data folder so links keep working.
fn saved_token() -> Result<String> {
    if let Ok(t) = std::env::var("SEADIVE_TOKEN") {
        if t.len() >= 16 {
            return Ok(t);
        }
    }
    let path = Config::data_dir().join("token");
    if let Ok(t) = std::fs::read_to_string(&path) {
        if t.trim().len() >= 16 {
            return Ok(t.trim().to_string());
        }
    }
    std::fs::create_dir_all(Config::data_dir())?;
    let t = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
    std::fs::write(&path, &t)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(t)
}

async fn doctor(cfg: Config) -> Result<()> {
    let fake = cfg.device == "fake";
    let ok = |b: bool| if b { paint("32", "ok ") } else { paint("31", "no ") };
    println!("seadive {} on {} {}", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH);
    let e = match engine(cfg.clone(), Confirmer::Deny, false) {
        Ok(e) => e,
        Err(err) => {
            println!("{} screen and input: {err:#}", ok(false));
            return Ok(());
        }
    };
    println!("{} desktop backend: {}", ok(true), e.desk.backend);
    let t = Instant::now();
    match e.observe(ObserveOpts { elements: true, marks: false }).await {
        Ok(o) => {
            println!("{} capture: {}x{} in {} ms", ok(true), o.phys_w, o.phys_h, o.capture_ms);
            println!(
                "{} accessibility: {} controls in {} ms{}",
                ok(!o.elements.is_empty()),
                o.elements.len(),
                o.elements_ms,
                if o.elements.is_empty() { " (pixel targets only on this platform for now)" } else { "" }
            );
            println!(
                "{} model image: {}x{}, {} KB JPEG in {} ms",
                ok(true),
                o.model_w,
                o.model_h,
                o.jpeg.len() / 1024,
                o.encode_ms
            );
        }
        Err(err) => println!("{} capture failed after {} ms: {err:#}", ok(false), t.elapsed().as_millis()),
    }
    let cur = e.desk.run(|d| d.cursor()).await;
    println!("{} input: pointer at {:?}", ok(cur.is_ok()), cur.map_err(|x| x.to_string()));
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let g = e.guard.available.load(std::sync::atomic::Ordering::SeqCst);
    println!(
        "{} stop guard (Esc twice, takeover): {}",
        ok(g || fake),
        if fake {
            "off with --fake"
        } else if g {
            "watching"
        } else {
            "unavailable"
        }
    );
    for (name, spec) in [("planner", Some(cfg.planner.clone())), ("decider", cfg.decider.clone())] {
        let Some(spec) = spec else {
            println!("{} {name}: not set", paint("2", "-  "));
            continue;
        };
        match Provider::parse(&spec, 10) {
            Ok(p) => match p.ping().await {
                Ok(s) => println!("{} {name}: {spec} ({s}){}", ok(true), if p.is_local() { ", local" } else { "" }),
                Err(err) => println!("{} {name}: {spec}: {err:#}", ok(false)),
            },
            Err(err) => println!("{} {name}: {err:#}", ok(false)),
        }
    }
    println!("{} voice: tts {}, stt {}", ok(true), cfg.tts, cfg.stt.as_deref().unwrap_or("not set"));
    println!("{} timing logs: {}", ok(true), cfg.log_dir().display());
    Ok(())
}

async fn bench(cfg: Config, n: usize, model: bool) -> Result<()> {
    let e = engine(cfg.clone(), Confirmer::Deny, false)?;
    let (mut cap, mut el, mut enc, mut total) = (vec![], vec![], vec![], vec![]);
    for _ in 0..n.max(1) {
        let t = Instant::now();
        let o = e.observe(ObserveOpts { elements: true, marks: true }).await?;
        total.push(t.elapsed().as_secs_f64() * 1000.0);
        cap.push(o.capture_ms as f64);
        el.push(o.elements_ms as f64);
        enc.push(o.encode_ms as f64);
    }
    let o = e.last_observation().unwrap();
    println!(
        "{} observations of a {}x{} screen ({}), model image {}x{}",
        n, o.phys_w, o.phys_h, e.desk.backend, o.model_w, o.model_h
    );
    println!("{:<34} {:>8} {:>8}", "", "p50 ms", "p95 ms");
    for (name, v) in [
        ("capture", &mut cap),
        ("accessibility tree", &mut el),
        ("change sig + resize + marks + JPEG", &mut enc),
        ("whole observation", &mut total),
    ] {
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        println!("{:<34} {:>8.1} {:>8.1}", name, percentile(v, 0.5), percentile(v, 0.95));
    }
    let _ = seadive::command::instant("warm up");
    let t = Instant::now();
    let instant = seadive::command::instant("scroll down a little");
    println!("instant command match: {:.3} ms ({})", t.elapsed().as_secs_f64() * 1000.0, instant.is_some());
    if model {
        let p = planner(&cfg, None)?;
        let sys = seadive::prompts::system(&cfg, o.model_w, o.model_h, !o.elements.is_empty());
        let (tx, mut rx) = mpsc::channel(256);
        let t = Instant::now();
        let p2 = p.clone();
        let jpeg = o.jpeg.clone();
        let h = tokio::spawn(async move {
            p2.stream(
                &Request {
                    system: &sys,
                    text: "TASK: move the pointer to the centre of the screen\nWrite the next commands.",
                    jpeg: Some(&jpeg),
                },
                tx,
            )
            .await
        });
        let mut first = None;
        let mut text = String::new();
        while let Some(c) = rx.recv().await {
            first.get_or_insert(t.elapsed().as_millis());
            text.push_str(&c);
        }
        let u = h.await??;
        println!(
            "{}: first token {} ms, whole reply {} ms: {:?}",
            p.vendor.clone() + ":" + &p.model,
            first.unwrap_or(0),
            u.total_ms,
            text.lines().next().unwrap_or("")
        );
    }
    Ok(())
}

const SKILL_MD: &str = include_str!("../skills/seadive/SKILL.md");

/// Merges `"seadive": {...}` into a JSON config under `key`, keeping a backup.
fn merge_json(path: &std::path::Path, key: &str, entry: serde_json::Value) -> Result<()> {
    let mut root: serde_json::Value = match std::fs::read_to_string(path) {
        Ok(t) if !t.trim().is_empty() => serde_json::from_str(&t)
            .with_context(|| format!("{} is not valid JSON; not touching it", path.display()))?,
        _ => serde_json::json!({}),
    };
    if path.exists() {
        std::fs::copy(path, path.with_extension("json.bak"))?;
    }
    let obj = root.as_object_mut().context("the config is not a JSON object")?;
    let servers = obj.entry(key).or_insert_with(|| serde_json::json!({}));
    servers.as_object_mut().context("servers entry is not an object")?.insert("seadive".into(), entry);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, serde_json::to_string_pretty(&root)? + "\n")?;
    eprintln!("added seadive to {} (backup: .json.bak)", path.display());
    Ok(())
}

fn connect(client: &str, apply: bool) -> Result<()> {
    let exe = std::env::current_exe()?.display().to_string();
    let home = dirs::home_dir().context("no home folder")?;
    let entry = serde_json::json!({"command": exe, "args": ["mcp"]});
    let json_client = |path: std::path::PathBuf, key: &str| -> Result<()> {
        if apply {
            merge_json(&path, key, entry.clone())
        } else {
            println!(
                "// add to {}\n{}",
                path.display(),
                serde_json::to_string_pretty(&serde_json::json!({ key: {"seadive": entry} }))?
            );
            eprintln!("(run again with --apply to do it for you)");
            Ok(())
        }
    };
    match client {
        "claude-code" | "claude" => {
            println!("claude mcp add --scope user seadive -- \"{exe}\" mcp");
            if apply {
                let st = std::process::Command::new("claude")
                    .args(["mcp", "add", "--scope", "user", "seadive", "--", &exe, "mcp"])
                    .status()
                    .context("running the claude CLI (is Claude Code installed?)")?;
                if !st.success() {
                    bail!("claude mcp add failed");
                }
                eprintln!("added; restart Claude Code and run /mcp to check");
            }
        }
        "codex" => {
            let snippet = format!("\n[mcp_servers.seadive]\ncommand = {exe:?}\nargs = [\"mcp\"]\nstartup_timeout_sec = 20\n");
            let path = home.join(".codex").join("config.toml");
            if apply {
                let cur = std::fs::read_to_string(&path).unwrap_or_default();
                if cur.contains("[mcp_servers.seadive]") {
                    eprintln!("{} already has seadive", path.display());
                } else {
                    std::fs::create_dir_all(path.parent().unwrap())?;
                    std::fs::write(&path, cur + &snippet)?;
                    eprintln!("added to {}", path.display());
                }
            } else {
                println!("# add to {}{snippet}", path.display());
            }
        }
        "claude-desktop" => {
            #[cfg(target_os = "windows")]
            let dir = dirs::config_dir().context("no config folder")?.join("Claude");
            #[cfg(target_os = "macos")]
            let dir = home.join("Library/Application Support/Claude");
            #[cfg(not(any(target_os = "windows", target_os = "macos")))]
            let dir = dirs::config_dir().context("no config folder")?.join("Claude");
            json_client(dir.join("claude_desktop_config.json"), "mcpServers")?;
        }
        "cursor" => json_client(home.join(".cursor").join("mcp.json"), "mcpServers")?,
        "windsurf" => json_client(home.join(".codeium").join("windsurf").join("mcp_config.json"), "mcpServers")?,
        "gemini" | "gemini-cli" => json_client(home.join(".gemini").join("settings.json"), "mcpServers")?,
        "vscode" | "copilot" => json_client(std::env::current_dir()?.join(".vscode").join("mcp.json"), "servers")?,
        "lmstudio" => json_client(home.join(".lmstudio").join("mcp.json"), "mcpServers")?,
        other => bail!("unknown client {other:?}: use claude-code, codex, claude-desktop, cursor, windsurf, gemini, vscode or lmstudio"),
    }
    Ok(())
}

/// Installs SKILL.md where agents look for skills, or prints it.
fn skill(install: Option<&str>, dir: Option<&std::path::Path>) -> Result<()> {
    let home = dirs::home_dir().context("no home folder")?;
    let mut targets: Vec<std::path::PathBuf> = Vec::new();
    match (install, dir) {
        (_, Some(d)) => targets.push(d.join("seadive")),
        (Some("claude-code") | Some("claude"), None) => targets.push(home.join(".claude/skills/seadive")),
        (Some("codex"), None) => targets.push(home.join(".codex/skills/seadive")),
        (Some("all"), None) => {
            targets.push(home.join(".claude/skills/seadive"));
            targets.push(home.join(".codex/skills/seadive"));
        }
        (Some(o), None) => bail!("unknown target {o:?}: use claude-code, codex, all, or --dir <skills folder>"),
        (None, None) => {
            // For chat apps without skills (ChatGPT, Grok, ...): paste this into the instructions.
            print!("{SKILL_MD}");
            return Ok(());
        }
    }
    for t in targets {
        std::fs::create_dir_all(&t)?;
        std::fs::write(t.join("SKILL.md"), SKILL_MD)?;
        eprintln!("installed {}", t.join("SKILL.md").display());
    }
    Ok(())
}

async fn demo(mut cfg: Config) -> Result<()> {
    cfg.max_steps = 6;
    cfg.settle_timeout_ms = 200;
    cfg.device = "fake".into();
    eprintln!("{}", paint("1", "demo: a simulated app and a scripted model, nothing touches your real screen"));
    let e = engine(cfg, Confirmer::Terminal, false)?;
    let script = vec![
        "click #1 \"Search\"\ntype \"seadive computer use\" enter".to_string(),
        "answer \"Results for seadive computer use are on screen.\"\ndone \"searched for seadive computer use\""
            .to_string(),
    ];
    let p = Provider::mock(script);
    run_task(e, vec![p], None, "search for seadive computer use", RunOpts::default()).await?;
    Ok(())
}
