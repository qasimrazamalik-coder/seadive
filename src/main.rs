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
    /// What to control: desktop, phone (helper app, Wi-Fi), android or android:<serial> (cable). Overrides the config.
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
        /// Show the plan first; you can change it before it starts.
        #[arg(long)]
        plan: bool,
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
    /// Stop every running task, whichever SeaDive window, app or client started it.
    Stop,
    /// Speak text out loud.
    Say { text: Vec<String> },
    /// Turn an audio file into text with the configured speech-to-text server.
    Transcribe { file: PathBuf },
    /// Open Claude Code or Codex with SeaDive's tools, using the plan you signed in with there:
    /// `seadive with claude-code "rename the photos on my desktop by date"`.
    With { assistant: String, task: Vec<String> },
    /// Which AIs can run SeaDive on this computer right now.
    Brains,
    /// Put back what the last task changed in your files (or the task with this id).
    Undo { task: Option<String> },
    /// Ready-made and your own jobs: `seadive skills`, or `seadive skills sort-files folder=~/Downloads`.
    Skills { id: Option<String>, values: Vec<String> },
    /// Sign in to a website once for all background tasks: `seadive signin mail.google.com`.
    Signin { site: String },
    /// Install the newest version, checked against its published checksum.
    Update,
    /// Voices: list them, or download an offline one (`seadive voice get urdu`).
    Voice {
        #[command(subcommand)]
        cmd: VoiceCmd,
    },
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
    /// The SeaDive app in its own window, with an icon next to the clock on Windows.
    App {
        #[arg(long)]
        bind: Option<String>,
    },
    /// Try the AIs that are ready on this computer and choose the first one that works and can see.
    Setup,
    /// What was done on a day, how long it took and where the time goes: `seadive report 2026-12-25`.
    Report { day: Option<String> },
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
    /// Runs in the background: scheduled tasks, the app and the APIs. `seadive schedule startup` starts it with your computer.
    Daemon {
        #[arg(long)]
        bind: Option<String>,
    },
    /// Tasks on a timetable: `seadive schedule add "daily 09:00" "check my email and summarise it"`.
    Schedule {
        #[command(subcommand)]
        action: ScheduleCmd,
    },
    /// What SeaDive knows about you and how it did tasks before.
    Memory {
        #[command(subcommand)]
        action: MemoryCmd,
    },
    /// Always-on voice: say "Hey SeaDive, ..." and your task. Uses your microphone and the stt server.
    Listen {
        /// Listen to a WAV file instead of the microphone (for testing).
        #[arg(long)]
        file: Option<PathBuf>,
    },
    /// Look at the screen once and suggest something SeaDive could do.
    Suggest,
    /// Film the screen to a video: `seadive record --seconds 30`.
    Record {
        #[arg(long, default_value_t = 10.0)]
        seconds: f64,
        #[arg(long, default_value_t = 15)]
        fps: u32,
        /// Defaults to the recordings folder in the data folder.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Every action SeaDive took. Saved values never appear in it.
    Audit {
        /// Day to show, YYYY-MM-DD. Default today.
        #[arg(long)]
        day: Option<String>,
        /// Check that no record was changed or removed.
        #[arg(long)]
        verify: bool,
        /// Show only the last N records.
        #[arg(long, default_value_t = 50)]
        last: usize,
    },
    /// Your encrypted vault of passwords, PINs and authenticator keys.
    Vault {
        #[command(subcommand)]
        action: VaultCmd,
    },
    /// Watch the agent solve a task in the built-in simulated app, no model needed.
    Demo,
    /// Print the config path, or write a starter config with `--init`.
    Config {
        #[arg(long)]
        init: bool,
    },
}

#[derive(Subcommand)]
enum VoiceCmd {
    List,
    /// urdu, english or english-male.
    Get {
        name: String,
    },
}

#[derive(Subcommand)]
enum ScheduleCmd {
    /// When: every 30m | every 2h | daily 09:00 | weekdays 08:30 | mon,fri 18:00 | once 2026-12-21 10:00
    /// or when something new comes: file ~/Downloads *.pdf | email from:boss@example.com
    Add {
        when: String,
        task: Vec<String>,
        /// Read the result out loud.
        #[arg(long)]
        speak: bool,
    },
    List,
    Remove {
        id: String,
    },
    Pause {
        id: String,
    },
    Resume {
        id: String,
    },
    /// Start `seadive daemon` when you sign in to this computer.
    Startup,
}

#[derive(Subcommand)]
enum MemoryCmd {
    /// Remember something: `seadive memory add "my GitHub is qasimrazamalik-coder"`.
    Add { text: Vec<String> },
    /// Find notes.
    Search { query: Vec<String> },
    /// Forget notes by id or by words they contain.
    Forget { what: String },
    /// Import a ChatGPT or Claude data export (the zip, its folder or conversations.json),
    /// or Markdown / text notes (a file or folder, e.g. a cloned GitHub repo).
    Import {
        /// chatgpt, claude or notes.
        from: String,
        path: PathBuf,
        /// Most chats to import, newest first.
        #[arg(long, default_value_t = 500)]
        limit: usize,
    },
    /// Sync with a GitHub repository (keep it private): pull, then push.
    Sync {
        /// owner/name the first time, e.g. qasimrazamalik-coder/seadive-memory.
        #[arg(long)]
        repo: Option<String>,
    },
    /// Counts, size and where it lives.
    Stats,
}

#[derive(Subcommand)]
enum VaultCmd {
    /// Create the vault. Device unlock (Windows Hello, fingerprint, your face or
    /// voice check) is on unless you pass --passphrase-only.
    Init {
        #[arg(long)]
        passphrase_only: bool,
    },
    /// Save a password, PIN or other secret. The value is asked for hidden.
    Add {
        name: String,
        /// password, pin or text.
        #[arg(long, default_value = "password")]
        kind: String,
        /// Site it belongs to, e.g. github.com. Repeat for more.
        #[arg(long)]
        site: Vec<String>,
        /// Word in the window title of the app it belongs to. Repeat for more.
        #[arg(long)]
        app: Vec<String>,
        #[arg(long)]
        user: Option<String>,
        /// Make a strong random password of this length instead of asking.
        #[arg(long)]
        generate: Option<usize>,
    },
    /// Save an authenticator key (the text under the QR code, or an otpauth:// link).
    Totp {
        name: String,
        /// Leave out to type it hidden.
        key: Option<String>,
        #[arg(long)]
        site: Vec<String>,
    },
    /// Print the current authenticator code for an entry.
    Code {
        name: String,
    },
    /// List entry names (never values).
    List,
    Remove {
        name: String,
    },
    /// Run your unlock methods in order and say which one opened the vault.
    Test,
    /// Change the master passphrase.
    Passphrase,
    /// Turn device unlock on or off.
    DeviceUnlock {
        state: String,
    },
}

fn ask_hidden(prompt: &str) -> Result<String> {
    if std::io::stdin().is_terminal() {
        Ok(rpassword::prompt_password(prompt)?)
    } else {
        let mut s = String::new();
        std::io::stdin().read_line(&mut s)?;
        Ok(s.trim_end_matches(['\r', '\n']).to_string())
    }
}

fn open_vault_cli(cfg: &Config) -> Result<seadive::vault::Vault> {
    let mut v = seadive::vault::Vault::load(&cfg.vault_path()).context("no vault yet: run `seadive vault init`")?;
    v.unlock_with_passphrase(&ask_hidden("Vault passphrase: ")?, 0)?;
    Ok(v)
}

async fn vault_cmd(cfg: Config, action: VaultCmd) -> Result<()> {
    use seadive::vault::{self, Entry, Kind, Vault};
    match action {
        VaultCmd::Init { passphrase_only } => {
            let path = cfg.vault_path();
            eprintln!("A passphrase of a few words is easy to say out loud, e.g. \"blue river morning tea\".");
            let p = ask_hidden("New vault passphrase: ")?;
            if ask_hidden("Again: ")? != p {
                bail!("the two passphrases differ");
            }
            Vault::create(&path, &p, !passphrase_only)?;
            println!("Vault created at {}", path.display());
            if !passphrase_only {
                println!(
                    "Device unlock is on: SeaDive tries {} before asking for the passphrase.",
                    cfg.vault_unlock.join(", ")
                );
            }
            println!(
                "Next: seadive vault add github --site github.com   |   seadive vault totp github --site github.com"
            );
        }
        VaultCmd::Add { name, kind, site, app, user, generate } => {
            let mut v = open_vault_cli(&cfg)?;
            let kind: Kind = kind.parse()?;
            let secret = match generate {
                Some(n) => vault::generate_password(n),
                None => {
                    let a = ask_hidden(&format!("Value for {name} (hidden): "))?;
                    if a.is_empty() {
                        bail!("nothing typed");
                    }
                    a
                }
            };
            let shown = generate.is_some().then(|| secret.clone());
            v.upsert(Entry { name: name.clone(), kind, secret, username: user, sites: site, apps: app })?;
            println!("Saved {name}.");
            if let Some(p) = shown {
                println!("Generated password (shown once, for setting it on the site yourself): {p}");
            }
        }
        VaultCmd::Totp { name, key, site } => {
            let key = match key {
                Some(k) if k != "-" => k,
                _ => ask_hidden("Authenticator key or otpauth:// link (hidden): ")?,
            };
            let spec = vault::parse_totp(&key)?;
            let mut v = open_vault_cli(&cfg)?;
            v.upsert(Entry {
                name: name.clone(),
                kind: Kind::Totp,
                secret: key,
                username: None,
                sites: site,
                apps: vec![],
            })?;
            let (code, left) = vault::totp_now(&spec)?;
            println!(
                "Saved the {name} authenticator. Current code {code} ({left} s left), to finish setup on the site."
            );
        }
        VaultCmd::Code { name } => {
            let mut v = open_vault_cli(&cfg)?;
            let e =
                v.find(&name, Some(Kind::Totp))?.ok_or_else(|| anyhow::anyhow!("no authenticator called {name}"))?;
            let (code, left) = vault::totp_now(&vault::parse_totp(&e.secret)?)?;
            println!("{code}  ({left} s left)");
        }
        VaultCmd::List => {
            let mut v = open_vault_cli(&cfg)?;
            for e in v.list()? {
                let mut bound: Vec<String> = e.sites.clone();
                bound.extend(e.apps.iter().map(|a| format!("app:{a}")));
                println!(
                    "{:<24} {:<9} {}",
                    e.name,
                    format!("{:?}", e.kind).to_lowercase(),
                    if bound.is_empty() { "(not tied to a site yet)".into() } else { bound.join(", ") }
                );
            }
        }
        VaultCmd::Remove { name } => {
            let mut v = open_vault_cli(&cfg)?;
            println!("{}", if v.remove(&name)? { "Removed." } else { "No entry by that name." });
        }
        VaultCmd::Test => {
            let mut v = Vault::load(&cfg.vault_path()).context("no vault yet: run `seadive vault init`")?;
            for m in &cfg.vault_unlock {
                if m == "passphrase" {
                    match v.unlock_with_passphrase(&ask_hidden("Vault passphrase: ")?, 1) {
                        Ok(()) => {
                            println!("passphrase: opened the vault");
                            return Ok(());
                        }
                        Err(e) => println!("passphrase: {e}"),
                    }
                    continue;
                }
                if !v.has_device_unlock() {
                    println!("{m}: skipped, device unlock is off");
                    continue;
                }
                match seadive::unlock::check(m, &cfg).await {
                    seadive::unlock::Verdict::Yes => {
                        v.unlock_with_device(1)?;
                        println!("{m}: opened the vault, no hands");
                        return Ok(());
                    }
                    other => println!("{m}: {other:?}"),
                }
            }
            bail!("no method opened the vault");
        }
        VaultCmd::Passphrase => {
            let mut v = open_vault_cli(&cfg)?;
            let p = ask_hidden("New passphrase: ")?;
            if ask_hidden("Again: ")? != p {
                bail!("the two passphrases differ");
            }
            v.change_passphrase(&p)?;
            println!("Passphrase changed.");
        }
        VaultCmd::DeviceUnlock { state } => {
            let mut v = open_vault_cli(&cfg)?;
            let on = matches!(state.as_str(), "on" | "true" | "yes" | "1");
            v.set_device_unlock(on)?;
            println!("Device unlock is {}.", if on { "on" } else { "off" });
        }
    }
    Ok(())
}

fn schedule_cmd(action: ScheduleCmd) -> Result<()> {
    use seadive::schedule;
    match action {
        ScheduleCmd::Add { when, task, speak } => {
            let s = schedule::add(&when, &task.join(" "), speak)?;
            println!("Scheduled {} ({}): {}", s.id, s.when, s.task);
            match s.next {
                Some(n) => println!("Next run: {n}"),
                None => println!("It starts when something new comes."),
            }
            println!("It runs while `seadive daemon`, `seadive ui` or `seadive serve` is running; `seadive schedule startup` starts the daemon with your computer.");
        }
        ScheduleCmd::List => {
            let list = schedule::load();
            if list.is_empty() {
                println!("No scheduled tasks.");
            }
            for s in list {
                println!(
                    "{}  {:<18} {}  {}\n          next: {}  last: {}",
                    s.id,
                    s.when,
                    if s.enabled { "on " } else { "off" },
                    s.task,
                    s.next.as_deref().unwrap_or("-"),
                    s.last_result.as_deref().map(|r| r.lines().next().unwrap_or("")).unwrap_or("-")
                );
            }
        }
        ScheduleCmd::Remove { id } => {
            println!("{}", if schedule::remove(&id)? { "Removed." } else { "No such schedule." })
        }
        ScheduleCmd::Pause { id } => {
            println!("{}", if schedule::set_enabled(&id, false)? { "Paused." } else { "No such schedule." })
        }
        ScheduleCmd::Resume { id } => {
            println!("{}", if schedule::set_enabled(&id, true)? { "Resumed." } else { "No such schedule." })
        }
        ScheduleCmd::Startup => println!("{}", schedule::install_startup(&std::env::current_exe()?)?),
    }
    Ok(())
}

fn memory_cmd(cfg: &Config, action: MemoryCmd) -> Result<()> {
    use seadive::memory::{sync_github, Memory};
    let mut m = Memory::load(&cfg.memory_dir())?;
    match action {
        MemoryCmd::Add { text } => {
            let t = text.join(" ");
            println!("{}", if m.add(&t, "you") { "Remembered." } else { "Already known." });
            m.save()?;
        }
        MemoryCmd::Search { query } => {
            for n in m.search(&query.join(" "), 10) {
                println!("{}  [{}] {}", n.id, n.source, n.text);
            }
        }
        MemoryCmd::Forget { what } => {
            let n = m.remove(&what);
            m.save()?;
            println!("Forgot {n} note(s).");
        }
        MemoryCmd::Import { from, path, limit } => {
            let n = match from.to_lowercase().as_str() {
                "chatgpt" | "gpt" | "openai" => m.import_chatgpt(&path, limit)?,
                "claude" | "anthropic" => m.import_claude(&path, limit)?,
                "notes" | "markdown" | "md" | "github" | "files" => m.import_notes(&path, "notes")?,
                o => bail!("import from chatgpt, claude or notes, not {o:?}"),
            };
            println!("Imported {n} notes. {}", m.stats());
        }
        MemoryCmd::Sync { repo } => {
            m.save()?;
            println!("{}", sync_github(m.dir(), repo.as_deref().or(cfg.memory_github.as_deref()))?);
            println!("{}", Memory::load(m.dir())?.stats());
        }
        MemoryCmd::Stats => println!("{}", m.stats()),
    }
    Ok(())
}

fn audit_cmd(cfg: &Config, day: Option<String>, verify: bool, last: usize) -> Result<()> {
    use seadive::audit::{read_day, verify_day, Audit};
    let dir = cfg.audit_dir.clone().unwrap_or_else(Audit::default_dir);
    let day = day.unwrap_or_else(|| chrono::Local::now().format("%Y-%m-%d").to_string());
    if verify {
        if !dir.join(format!("{day}.jsonl")).exists() {
            bail!("no audit log for {day} in {}", dir.display());
        }
        match verify_day(&dir, &day) {
            Ok(n) => println!("{day}: {n} records, none changed or removed."),
            Err(e) => bail!("{day}: the log was tampered with: {e}"),
        }
        return Ok(());
    }
    let recs = read_day(&dir, &day)?;
    for r in recs.iter().skip(recs.len().saturating_sub(last)) {
        let time = r["time"].as_str().unwrap_or("").get(11..19).unwrap_or("");
        let what = r["line"].as_str().or(r["task"].as_str()).or(r["event"].as_str()).unwrap_or("");
        let status = r["status"].as_str().or(r["state"].as_str()).or(r["by"].as_str()).unwrap_or("");
        println!(
            "{time}  {:<8} {:<8} {what}  {}",
            r["kind"].as_str().unwrap_or(""),
            status,
            r["message"].as_str().unwrap_or("")
        );
    }
    Ok(())
}

fn start_desk(device: &str) -> Result<DeskHandle> {
    let device = device.trim().to_string();
    if device == "fake" {
        DeskHandle::spawn(|| Ok(Box::new(Fake::default()) as Box<dyn Desktop>))
    } else if device == "phone" {
        DeskHandle::spawn(|| Ok(Box::new(seadive::phone::Phone::new()?) as Box<dyn Desktop>))
    } else if let Some(rest) = device.strip_prefix("android") {
        let serial = rest.strip_prefix(':').filter(|s| !s.is_empty()).map(String::from);
        DeskHandle::spawn(move || Ok(Box::new(seadive::android::Android::new(serial)?) as Box<dyn Desktop>))
    } else if device.is_empty() || device == "desktop" {
        DeskHandle::spawn(|| Ok(Box::new(Native::new()?) as Box<dyn Desktop>))
    } else {
        bail!("unknown device {device:?}: use desktop, phone, android or android:<serial>")
    }
}

fn engine(cfg: Config, confirmer: Confirmer, log: bool) -> Result<Arc<Engine>> {
    // The capture backend reads the monitor choice when it starts.
    std::env::set_var("SEADIVE_MONITOR", &cfg.monitor);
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
            Event::Answer { text, .. } => println!("{text}"),
        }
    }
}

/// What runs beside the app: the timetable, phone alerts and the look for a new version.
fn helpers(e: &Arc<Engine>) {
    tokio::spawn(seadive::schedule::run_forever(e.clone()));
    tokio::spawn(seadive::notify::run_forever(e.clone()));
    tokio::spawn(seadive::update::run_forever(e.clone()));
}

async fn run_task(e: Arc<Engine>, p: Vec<Provider>, d: Option<Decider>, task: &str, opts: RunOpts) -> Result<State> {
    let (tx, rx) = mpsc::unbounded_channel();
    let printer = tokio::spawn(print_events(rx));
    let e3 = e.clone();
    let e2 = e.clone();
    // Ctrl+C stops the task cleanly, releasing held keys.
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            e2.guard.request_stop();
            e2.speaker.stop();
        }
    });
    let out = agent::run(&e, &p, d.as_ref(), task, opts, &format!("cli-{}", seadive::now_ms()), &tx).await;
    drop(tx);
    let _ = printer.await;
    e3.speaker.finish().await;
    e3.close().await;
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

/// Windows hands our output to every program we start, so a browser that stays open
/// would keep a script waiting that reads what SeaDive printed.
#[cfg(windows)]
fn keep_handles_private() {
    use windows_sys::Win32::Foundation::{SetHandleInformation, HANDLE_FLAG_INHERIT};
    use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
    for h in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // Failing only means the old behaviour.
        unsafe { SetHandleInformation(GetStdHandle(h), HANDLE_FLAG_INHERIT, 0) };
    }
}

/// Whether the app started this one in its own place; then it waits for the old one to end.
async fn after_restart(bind: &str, token: &str) -> bool {
    if std::env::var_os("SEADIVE_RESTART").is_none() {
        return false;
    }
    std::env::remove_var("SEADIVE_RESTART");
    let t = std::time::Instant::now();
    while t.elapsed().as_secs() < 20 && seadive::api::already_open(bind, token).await.is_some() {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    true
}

/// The app opens also when the phone it should work on is away: the way back to
/// this computer is in its settings.
fn app_engine(mut cfg: Config) -> Result<std::sync::Arc<Engine>> {
    let phone = cfg.device == "phone";
    match engine(cfg.clone(), Confirmer::Dialog, true) {
        Err(e) if phone => {
            seadive::phone::AWAY.store(true, std::sync::atomic::Ordering::SeqCst);
            eprintln!("{e:#}\nSeaDive works on this computer until you start it again with the phone there. Jobs on a timetable wait until then.");
            cfg.device = "desktop".into();
            engine(cfg, Confirmer::Dialog, true)
        }
        r => r,
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    #[cfg(windows)]
    keep_handles_private();
    let cli = Cli::parse();
    if matches!(
        cli.cmd,
        Command::Mcp
            | Command::Ui { .. }
            | Command::App { .. }
            | Command::Serve { .. }
            | Command::Daemon { .. }
            | Command::Listen { .. }
    ) {
        seadive::line::program_stays();
    }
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
        Command::Run { task, planner: p, decider, mode, autonomy, speak, max_steps, plan } => {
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
            let st = run_task(e, chain, dec, &task, RunOpts { speak, max_steps, plan, ..Default::default() }).await?;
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
            let undo_id = format!("act-{}", seadive::now_ms());
            for raw in lines.iter().flat_map(|l| l.lines()) {
                match seadive::command::parse_line(raw)? {
                    None => eprintln!("skipped (not a command): {raw}"),
                    Some(c) => {
                        let act = e.execute(&c, None, true);
                        let o = seadive::undo::TASK.scope(undo_id.clone(), act).await;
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
            e.speaker.finish().await;
        }
        Command::Stop => {
            seadive::guard::Guard::stop_all()?;
            println!("told every running SeaDive to stop");
        }
        Command::Say { text } => {
            if cfg.tts == "off" {
                cfg.tts = "system".into();
            }
            let s = seadive::voice::Speaker::new(seadive::voice::Style::of(&cfg));
            s.say_and_wait(&text.join(" ")).await?;
        }
        Command::Transcribe { file } => {
            let spec = seadive::voice::stt_spec(&cfg)
                .context("nothing to hear with: add a free Gemini or Groq key in the app, or set stt in the config")?;
            println!("{}", seadive::voice::transcribe(&spec, &file, None).await?);
        }
        Command::With { assistant, task } => {
            let st = seadive::brains::assistant(&assistant, Some(&task.join(" ")))?.status()?;
            std::process::exit(st.code().unwrap_or(1));
        }
        Command::Brains => {
            let v = seadive::brains::status(&cfg).await;
            println!("in use now: {}", cfg.planner);
            println!(
                "on this computer (Ollama): {} {}",
                v["local"]["state"].as_str().unwrap_or(""),
                v["local"]["models"]
                    .as_array()
                    .map(|m| m.iter().filter_map(|m| m.as_str()).collect::<Vec<_>>().join(", "))
                    .unwrap_or_default()
            );
            println!("ChatGPT plan (Codex): {}", v["codex"].as_str().unwrap_or("").replace('_', " "));
            println!("Claude plan (Claude Code): {}", v["claude"].as_str().unwrap_or(""));
            for (k, i) in v["keys"].as_object().into_iter().flatten() {
                println!("{k}: {}", if i["set"] == true { "set" } else { i["url"].as_str().unwrap_or("") });
            }
        }
        Command::Undo { task } => {
            // The open app knows which tasks still run.
            let token = saved_token()?;
            if let Some(url) = seadive::api::already_open(&cfg.api_bind, &token).await {
                let at = url.split("/#").next().unwrap_or_default().to_string() + "/v1/undo";
                let r = reqwest::Client::new().post(at).bearer_auth(token).json(&serde_json::json!({"task_id": task}));
                let v: serde_json::Value = r.send().await?.json().await?;
                match v["said"].as_str() {
                    Some(s) => println!("{s}"),
                    None => bail!("{}", v["error"].as_str().unwrap_or("it did not work")),
                }
                return Ok(());
            }
            let id = task.or_else(seadive::undo::latest).context("there is nothing to undo")?;
            println!("{}", seadive::undo::undo(&id)?);
        }
        Command::Skills { id: None, .. } => {
            for s in seadive::skills::all() {
                let f: Vec<String> = s.fields.iter().map(|f| format!("{}={}", f.key, f.default)).collect();
                println!("{} {:<20} {}\n   {}", s.icon, s.id, s.about, paint("2", &f.join("  ")));
            }
        }
        Command::Skills { id: Some(id), values } => {
            let k = seadive::skills::get(&id)?;
            let values = values
                .iter()
                .map(|v| {
                    v.split_once('=').map(|(a, b)| (a.to_string(), b.to_string())).context("write fields as name=value")
                })
                .collect::<Result<_>>()?;
            let task = k.as_task(&values)?;
            let taught = !k.steps.is_empty();
            cfg.background |= k.background && !taught;
            let replay = taught.then(|| k.filled(&values)).transpose()?;
            let chain = seadive::provider::chain(&cfg, None)?;
            let e = engine(cfg, Confirmer::Terminal, true)?;
            let st = run_task(e, chain, None, &task, RunOpts { replay, skill: Some(id.clone()), ..Default::default() })
                .await?;
            if st != State::Done {
                std::process::exit(2);
            }
        }
        Command::Signin { site } => {
            let e = engine(cfg, Confirmer::Terminal, true)?;
            e.sign_in(&site).await?;
            println!("Sign in in the window that opened, then close it. Background tasks stay signed in.");
        }
        Command::Update => {
            println!(
                "installed SeaDive {}; it runs from the next start",
                seadive::update::install(&std::env::current_exe()?).await?
            );
        }
        Command::Voice { cmd } => match cmd {
            VoiceCmd::List => {
                for v in seadive::voice::catalog().as_array().into_iter().flatten() {
                    let t = |k: &str| v[k].as_str().unwrap_or("").to_string();
                    println!(
                        "{:<44} {} {}{}",
                        t("id"),
                        t("name"),
                        t("about"),
                        if v["ready"] == true { "" } else { "  (not set up)" }
                    );
                }
            }
            VoiceCmd::Get { name } => {
                let last = std::sync::atomic::AtomicU32::new(0);
                let id = seadive::voice::get_piper(&name, move |p| {
                    let n = (p * 10.0) as u32;
                    if last.swap(n, std::sync::atomic::Ordering::Relaxed) != n {
                        eprintln!("{}%", n * 10);
                    }
                })
                .await?;
                println!("ready: {id}");
                if name == "urdu" {
                    println!("SeaDive now uses it by itself for Urdu text.");
                } else {
                    println!("to use it: tts = {id:?} in the config, or pick it in the app under Voice");
                }
            }
        },
        Command::Mcp => {
            let e = engine(cfg, Confirmer::Dialog, true)?;
            seadive::mcp::serve_stdio(e).await?;
        }
        Command::Ui { bind, phone } => {
            let bind = bind.unwrap_or_else(|| if phone { "0.0.0.0:8770".into() } else { cfg.api_bind.clone() });
            let token = saved_token()?;
            let again = after_restart(&bind, &token).await;
            if let Some(url) = seadive::api::already_open(&bind, &token).await {
                eprintln!("SeaDive is already running.");
                let _ = seadive::desk::open_with_os(&url);
                return Ok(());
            }
            let e = app_engine(cfg)?;
            helpers(&e);
            tokio::spawn(seadive::suggest::run_forever(e.clone()));
            seadive::api::serve(e, &bind, token, phone, !again).await?;
        }
        Command::App { bind } => {
            let bind = bind.unwrap_or_else(|| cfg.api_bind.clone());
            let token = saved_token()?;
            let browser = cfg.browser_path.clone();
            let again = after_restart(&bind, &token).await;
            if let Some(url) = seadive::api::already_open(&bind, &token).await {
                seadive::app::open_window(&url, browser.as_deref());
                return Ok(());
            }
            let e = app_engine(cfg)?;
            helpers(&e);
            tokio::spawn(seadive::suggest::run_forever(e.clone()));
            let port = bind.parse::<std::net::SocketAddr>()?.port();
            let url = move || format!("http://127.0.0.1:{port}/#code={}", seadive::api::one_time());
            let (e2, rt) = (e.clone(), tokio::runtime::Handle::current());
            seadive::app::tray(move |d| match d {
                seadive::app::Do::Open => seadive::app::open_window(&url(), browser.as_deref()),
                seadive::app::Do::Stop => {
                    e2.guard.request_stop();
                    e2.speaker.stop();
                }
                seadive::app::Do::Quit => {
                    let e = e2.clone();
                    rt.spawn(async move { seadive::api::quit(&e).await });
                }
            });
            seadive::api::serve(e, &bind, token, false, !again).await?;
        }
        Command::Setup => {
            let v = seadive::brains::setup(&cfg, |t| eprintln!("{t}")).await;
            for t in v["tried"].as_array().into_iter().flatten() {
                let s = |k: &str| t[k].as_str().unwrap_or("").to_string();
                let how = if t["ok"] == true { format!("works, {} ms", t["ms"]) } else { s("why") };
                println!("{}: {how}", s("ai"));
            }
            match (v["best"].as_str(), v["next"]["do"].as_str()) {
                (Some(b), _) => {
                    cfg.planner = b.into();
                    cfg.save(&["planner"])?;
                    println!("SeaDive now uses {b}.");
                }
                (None, Some("pull")) => {
                    println!(
                        "Get the model for this computer with: ollama pull {}",
                        v["next"]["model"].as_str().unwrap_or("")
                    )
                }
                _ => bail!(
                    "no AI works yet. Get a free key at {} and paste it in the app: seadive app",
                    v["next"]["url"].as_str().unwrap_or("")
                ),
            }
        }
        Command::Report { day } => {
            let day = day.unwrap_or_else(|| chrono::Local::now().format("%Y-%m-%d").to_string());
            if chrono::NaiveDate::parse_from_str(&day, "%Y-%m-%d").is_err() {
                bail!("write the day like 2026-12-25");
            }
            let r = seadive::report::day(&cfg, &day);
            println!("{}", r["text"].as_str().unwrap_or(""));
            if let Some(slow) = r["speed"]["slowest"].as_str() {
                let n = |k: &str| r["speed"][k].as_u64().unwrap_or(0);
                println!(
                    "\nOne step, middle of the last {}: looking {} ms, AI starts {} ms, AI writes {} ms, acting {} ms, settling {} ms.",
                    n("steps"), n("look_ms"), n("first_token_ms"), n("write_ms"), n("act_ms"), n("settle_ms")
                );
                println!("Slowest: {slow}. To make it faster: {}.", r["speed"]["tip"].as_str().unwrap_or(""));
            }
        }
        Command::Serve { bind, token, allow_remote } => {
            let bind = bind.unwrap_or_else(|| cfg.api_bind.clone());
            let token = match token {
                Some(t) => t,
                None => saved_token()?,
            };
            let e = app_engine(cfg)?;
            helpers(&e);
            seadive::api::serve(e, &bind, token, allow_remote, false).await?;
        }
        Command::Daemon { bind } => {
            let bind = bind.unwrap_or_else(|| cfg.api_bind.clone());
            let token = saved_token()?;
            let e = app_engine(cfg)?;
            eprintln!("SeaDive daemon: {} scheduled task(s).", seadive::schedule::load().len());
            helpers(&e);
            tokio::spawn(seadive::suggest::run_forever(e.clone()));
            seadive::api::serve(e, &bind, token, false, false).await?;
        }
        Command::Schedule { action } => schedule_cmd(action)?,
        Command::Memory { action } => memory_cmd(&cfg, action)?,
        Command::Audit { day, verify, last } => audit_cmd(&cfg, day, verify, last)?,
        Command::Listen { file } => {
            let e = engine(cfg, Confirmer::Dialog, true)?;
            if file.is_none() {
                eprintln!("Listening. Say \"Hey SeaDive\" and your task; say \"stop\" to stop a task. Ctrl+C quits.");
            }
            let e2 = e.clone();
            tokio::spawn(async move {
                if tokio::signal::ctrl_c().await.is_ok() {
                    e2.guard.request_stop();
                    std::process::exit(0);
                }
            });
            seadive::listen::run(e, file, |t| eprintln!("heard: {t}")).await?;
        }
        Command::Suggest => {
            let p = planner(&cfg, None)?;
            let e = engine(cfg, Confirmer::Deny, false)?;
            match seadive::suggest::once(&e, &p).await? {
                Some(s) => println!("{s}"),
                None => println!("Nothing to suggest right now."),
            }
        }
        Command::Record { seconds, fps, out } => {
            let out = out.unwrap_or_else(|| {
                seadive::record::dir().join(format!("screen-{}.mp4", chrono::Local::now().format("%Y%m%d-%H%M%S")))
            });
            let e = engine(cfg, Confirmer::Deny, false)?;
            eprintln!("Recording {seconds} s at {fps} fps... (Esc twice or Ctrl+C stops)");
            let p = seadive::record::record_screen(&e, seconds, fps, &out).await?;
            println!("{}", p.display());
        }
        Command::Doctor => doctor(cfg).await?,
        Command::Bench { n, model } => bench(cfg, n, model).await?,
        Command::Connect { client, apply } => connect(&client, apply)?,
        Command::Skill { install, dir } => skill(install.as_deref(), dir.as_deref())?,
        Command::Vault { action } => vault_cmd(cfg, action).await?,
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
    let lock = if cfg.locked_space { seadive::locked::how().await } else { seadive::locked::How::None };
    let said = if cfg.locked_space { lock.describe() } else { "off in the settings" };
    println!("{} locked space for commands: {said}", ok(lock != seadive::locked::How::None));
    if cfg.browser_port != 0 {
        println!(
            "{} browser line: port {} is open, so other programs on this computer can use SeaDive's browser; set browser_port = 0 to close it",
            ok(false),
            cfg.browser_port
        );
    }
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
    match &cur {
        Ok((x, y)) => println!("{} input: pointer at {x},{y}", ok(true)),
        Err(_) if e.desk.backend == "wayland" => {
            println!("{} input: ready (Wayland does not tell where the pointer is)", ok(true))
        }
        Err(e) => println!("{} input: {e}", ok(false)),
    }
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
    let specs = if cfg.planner == "free" {
        let c = seadive::provider::chain(&cfg, None)?;
        c.iter().map(|p| ("free model", Some(p.id()))).collect()
    } else {
        vec![("planner", Some(cfg.planner.clone()))]
    };
    for (name, spec) in specs.into_iter().chain([("decider", cfg.decider.clone())]) {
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
    println!(
        "{} voice: tts {}, stt {}",
        ok(true),
        cfg.tts,
        seadive::voice::stt_spec(&cfg).as_deref().unwrap_or("not set")
    );
    println!("{} timing logs: {}", ok(true), cfg.log_dir().display());
    println!("{} data folder: {}", ok(true), Config::data_dir().display());
    let vault = cfg.vault_path();
    match seadive::vault::Vault::load(&vault) {
        Ok(v) => println!(
            "{} vault: {} (unlock: {}{})",
            ok(true),
            vault.display(),
            cfg.vault_unlock.join(", "),
            if v.has_device_unlock() { "" } else { "; device unlock off" }
        ),
        Err(_) => println!("-   vault: none yet (seadive vault init)"),
    }
    match seadive::memory::Memory::load(&cfg.memory_dir()) {
        Ok(m) => println!("{} memory: {}", ok(true), m.stats()),
        Err(e) => println!("{} memory: {e}", ok(false)),
    }
    println!("{} schedules: {}", ok(true), seadive::schedule::load().len());
    println!(
        "{} screen text (OCR): {}",
        ok(true),
        if which("tesseract") {
            "tesseract"
        } else if cfg!(windows) {
            "Windows OCR"
        } else if cfg!(target_os = "macos") {
            "Apple Vision"
        } else {
            "missing: install tesseract-ocr"
        }
    );
    println!(
        "{} video: {}",
        ok(seadive::record::has_ffmpeg()),
        if seadive::record::has_ffmpeg() {
            "ffmpeg found"
        } else {
            "ffmpeg missing (recordings are saved as pictures)"
        }
    );
    {
        use cpal::traits::HostTrait;
        let mic = cpal::default_host().default_input_device().is_some();
        println!(
            "{} microphone: {}",
            if mic { ok(true) } else { "-  ".to_string() },
            if mic { "found" } else { "none (seadive listen needs one)" }
        );
    }
    Ok(())
}

fn which(exe: &str) -> bool {
    let sep = if cfg!(windows) { ';' } else { ':' };
    std::env::var("PATH").unwrap_or_default().split(sep).any(|d| {
        let p = std::path::Path::new(d);
        p.join(exe).is_file() || p.join(format!("{exe}.exe")).is_file()
    })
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
        let sys = seadive::prompts::system(&cfg, p.coords(), o.model_w, o.model_h, !o.elements.is_empty(), false);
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
                let claude = seadive::brains::program("claude").context("Claude Code is not installed")?;
                let st = std::process::Command::new(claude)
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
    // The demo teaches nothing and leaves no trace in your memory.
    cfg.memory = false;
    cfg.record_tasks = false;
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
