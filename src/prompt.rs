//! Questions only the person at the computer can answer: "Are you sure?" and
//! "Type your password / PIN / one-time code". They go to the SeaDive web app
//! when it is open, otherwise to the terminal or a native dialog. MCP clients,
//! HTTP tool calls and text on the screen can never answer them.
//!
//! Secrets travel from the person straight to the keyboard. They never reach
//! the model, the history, the logs or the timeline.

use std::collections::HashMap;
use std::io::{IsTerminal, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use tokio::sync::{broadcast, oneshot};

use crate::guard::Guard;
use crate::safety::Confirmer;

/// A secret string whose Debug and Display never show the value.
pub struct Secret(String);

impl Secret {
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Secret(***)")
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        // Overwrite before the memory is freed.
        let bytes = unsafe { self.0.as_bytes_mut() };
        for b in bytes.iter_mut() {
            *b = 0;
        }
    }
}

/// Everything the web app shows live.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UiEvent {
    Agent {
        task_id: String,
        event: crate::agent::Event,
    },
    TaskState {
        task_id: String,
        task: String,
        state: String,
        result: String,
        alongside: bool,
        /// The split job this task is a part of.
        #[serde(skip_serializing_if = "Option::is_none")]
        parent: Option<String>,
    },
    Prompt {
        id: String,
        kind: &'static str,
        text: String,
    },
    PromptClosed {
        id: String,
    },
    Suggestion {
        text: String,
    },
    /// SeaDive starts or stops talking; `levels` is the loudness, 0-100 every 50 ms, when known.
    Voice {
        on: bool,
        levels: Vec<u8>,
    },
    /// A newer SeaDive is out.
    Update {
        version: String,
    },
    /// What was done today.
    Report {
        text: String,
    },
    /// The live voice: what was heard, said or changed.
    Live {
        what: &'static str,
        text: String,
    },
    /// A download started in the app: a local model or a voice.
    Download {
        name: String,
        done: f32,
        error: Option<String>,
    },
}

pub enum Answer {
    Confirm(bool),
    Secret(Option<String>),
    Text(Option<String>),
    /// The time was up.
    Nobody,
}

/// An open question: its kind, its text and who waits for the answer.
type Open = (&'static str, String, oneshot::Sender<Answer>);

pub struct PromptHub {
    pub fallback: Confirmer,
    pub events: broadcast::Sender<UiEvent>,
    pending: Mutex<HashMap<String, Open>>,
    ui_clients: AtomicUsize,
    /// Listening for answers from the phone, which may not answer everything.
    phone: AtomicUsize,
    /// A stop closes the open question, as if it was answered with no.
    guard: Option<Arc<Guard>>,
    /// Tasks run side by side, but you get one question at a time.
    one: tokio::sync::Mutex<()>,
    /// The open plan that somebody is changing.
    held: Mutex<String>,
}

pub struct UiClient<'a>(&'a PromptHub);
impl Drop for UiClient<'_> {
    fn drop(&mut self) {
        self.0.ui_clients.fetch_sub(1, Ordering::SeqCst);
    }
}

impl PromptHub {
    pub fn new(fallback: Confirmer) -> Self {
        let (events, _) = broadcast::channel(512);
        Self {
            fallback,
            events,
            pending: Mutex::new(HashMap::new()),
            ui_clients: AtomicUsize::new(0),
            phone: AtomicUsize::new(0),
            guard: None,
            one: Default::default(),
            held: Default::default(),
        }
    }

    pub fn with_guard(mut self, guard: Arc<Guard>) -> Self {
        self.guard = Some(guard);
        self
    }

    /// Waits for `f`, or gives `None` as soon as somebody stops SeaDive.
    async fn unless_stopped<T>(&self, f: impl std::future::Future<Output = T>) -> Option<T> {
        let Some(g) = &self.guard else { return Some(f.await) };
        let before = g.stops.load(Ordering::SeqCst);
        let mine = crate::guard::CURRENT.try_with(|g| g.clone()).ok();
        let stopped = async {
            while g.stops.load(Ordering::SeqCst) == before && !mine.as_ref().is_some_and(|m| m.is_stopped()) {
                tokio::time::sleep(Duration::from_millis(60)).await;
            }
        };
        tokio::select! {
            v = f => Some(v),
            _ = stopped => None,
        }
    }

    pub fn emit(&self, e: UiEvent) {
        let _ = self.events.send(e);
    }

    /// Counts an open web app; prompts go there while it is counted.
    pub fn ui_connected(&self) -> usize {
        self.ui_clients.fetch_add(1, Ordering::SeqCst) + 1
    }
    pub fn ui_disconnected(&self) {
        self.ui_clients.fetch_sub(1, Ordering::SeqCst);
    }
    pub fn phone_listens(&self, on: bool) {
        self.phone.store(on as usize, Ordering::SeqCst);
    }
    /// The open questions as events, for an app that opens in the middle of one.
    pub fn open_events(&self) -> Vec<UiEvent> {
        let p = self.pending.lock().unwrap();
        p.iter().map(|(id, q)| UiEvent::Prompt { id: id.clone(), kind: q.0, text: q.1.clone() }).collect()
    }
    /// How many apps and listeners can answer.
    pub fn ui_count(&self) -> usize {
        self.ui_clients.load(Ordering::SeqCst)
    }
    pub fn has_ui(&self) -> bool {
        self.ui_clients.load(Ordering::SeqCst) > 0
    }

    /// The questions waiting for an answer: id and kind.
    pub fn open_questions(&self) -> Vec<(String, &'static str)> {
        self.pending.lock().unwrap().iter().map(|(id, p)| (id.clone(), p.0)).collect()
    }

    /// Delivers an answer from the web app. `false` when no such question is open.
    pub fn answer(&self, id: &str, a: Answer) -> bool {
        let tx = self.pending.lock().unwrap().remove(id);
        match tx {
            Some((_, _, tx)) => {
                self.emit(UiEvent::PromptClosed { id: id.to_string() });
                tx.send(a).is_ok()
            }
            None => false,
        }
    }

    /// Somebody started to change the open plan: it waits for them, up to half an hour.
    pub fn hold(&self, id: &str) {
        *self.held.lock().unwrap() = id.to_string();
    }

    async fn via_ui(&self, kind: &'static str, text: &str) -> Option<Answer> {
        let phone = self.phone.load(Ordering::SeqCst) > 0 && matches!(kind, "confirm" | "text");
        if !self.has_ui() && !phone {
            // A window on the computer asks; the phone alert should still say so.
            self.emit(UiEvent::Prompt { id: String::new(), kind, text: text.to_string() });
            return None;
        }
        let id = uuid::Uuid::new_v4().simple().to_string()[..10].to_string();
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id.clone(), (kind, text.to_string(), tx));
        self.emit(UiEvent::Prompt { id: id.clone(), kind, text: text.to_string() });
        let t = std::time::Instant::now();
        let end = async {
            loop {
                let wait = match kind {
                    "plan" if *self.held.lock().unwrap() == id => 1800,
                    "plan" => 90,
                    _ => 180,
                };
                if t.elapsed() >= Duration::from_secs(wait) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        };
        let answer = async {
            tokio::select! {
                a = rx => a.ok(),
                _ = end => None,
            }
        };
        let r = self.unless_stopped(answer).await;
        let stopped = r.is_none();
        self.pending.lock().unwrap().remove(&id);
        self.emit(UiEvent::PromptClosed { id });
        match r {
            Some(Some(a)) => Some(a),
            _ if stopped && kind == "plan" => Some(Answer::Text(None)),
            _ => Some(match kind {
                "secret" => Answer::Secret(None),
                "text" => Answer::Text(None),
                "plan" => Answer::Nobody,
                _ => Answer::Confirm(false),
            }),
        }
    }

    /// "Are you sure?" `false` on no, timeout or when nobody can be asked.
    pub async fn confirm(&self, summary: &str) -> bool {
        self.sure("confirm", summary).await
    }

    /// The same for payments and wipes: never answered from the phone alerts.
    pub async fn confirm_here(&self, summary: &str) -> bool {
        self.sure("confirm_here", summary).await
    }

    async fn sure(&self, kind: &'static str, summary: &str) -> bool {
        let Some(_one) = self.unless_stopped(self.one.lock()).await else { return false };
        if let Some(Answer::Confirm(ok)) = self.via_ui(kind, summary).await {
            return ok;
        }
        let c = self.fallback;
        let s = summary.to_string();
        let local = tokio::task::spawn_blocking(move || c.ask(&s));
        self.unless_stopped(local).await.is_some_and(|r| r.unwrap_or(false))
    }

    /// Asks the person a question in the middle of a task. `None` when nobody answers.
    pub async fn ask(&self, question: &str) -> Option<String> {
        let _one = self.unless_stopped(self.one.lock()).await?;
        if let Some(a) = self.via_ui("text", question).await {
            return match a {
                Answer::Text(t) => t.map(|t| t.trim().to_string()).filter(|t| !t.is_empty()),
                _ => None,
            };
        }
        if self.fallback != Confirmer::Terminal || !std::io::stdin().is_terminal() {
            return None;
        }
        let q = question.to_string();
        let local = tokio::task::spawn_blocking(move || {
            eprint!("\n\x1b[1;36m? {q}\x1b[0m\n> ");
            let _ = std::io::stderr().flush();
            let mut s = String::new();
            std::io::stdin().read_line(&mut s).ok()?;
            Some(s.trim().to_string()).filter(|s| !s.is_empty())
        });
        self.unless_stopped(local).await?.ok().flatten()
    }

    /// Shows the plan before a job starts. Gives it back as the person left it, or
    /// `None` when they said no. With nobody there the job goes on with the plan as it is,
    /// and the second part is `false`: it was asked for, but nobody said yes to the plan.
    pub async fn plan(&self, plan: &str) -> Option<(String, bool)> {
        let _one = self.unless_stopped(self.one.lock()).await?;
        self.held.lock().unwrap().clear();
        if self.has_ui() {
            return match self.via_ui("plan", plan).await {
                Some(Answer::Text(Some(t))) => Some((t.trim().to_string(), true)).filter(|t| !t.0.is_empty()),
                // Somebody was changing it and left: it was not right yet.
                Some(Answer::Nobody) if self.held.lock().unwrap().is_empty() => Some((plan.to_string(), false)),
                _ => None,
            };
        }
        if self.fallback != Confirmer::Terminal || !std::io::stdin().is_terminal() {
            return Some((plan.to_string(), false));
        }
        let p = plan.to_string();
        let local = tokio::task::spawn_blocking(move || {
            eprint!("\n\x1b[1;36mThe plan\x1b[0m\n{p}\nEnter starts it, no stops it, or write what to change: ");
            let _ = std::io::stderr().flush();
            let mut s = String::new();
            // The end of the input is no answer, so nothing starts.
            if std::io::stdin().read_line(&mut s).ok()? == 0 {
                return None;
            }
            plan_answer(&p, &s).map(|p| (p, true))
        });
        self.unless_stopped(local).await?.ok().flatten()
    }

    /// Asks for a password, PIN or code. `None` when refused or nobody can be asked.
    pub async fn secret(&self, label: &str) -> Option<Secret> {
        let _one = self.unless_stopped(self.one.lock()).await?;
        if let Some(Answer::Secret(s)) = self.via_ui("secret", label).await {
            return s.filter(|s| !s.is_empty()).map(Secret);
        }
        let c = self.fallback;
        let l = label.to_string();
        let local = tokio::task::spawn_blocking(move || ask_secret_locally(c, &l));
        self.unless_stopped(local).await?.ok().flatten().map(Secret)
    }
}

fn ask_secret_locally(c: Confirmer, label: &str) -> Option<String> {
    match c {
        Confirmer::Deny => None,
        Confirmer::Terminal if std::io::stdin().is_terminal() => {
            eprint!("\n\x1b[1;33m? SeaDive needs your {label}. It is typed straight into the field and never sent to the model.\x1b[0m\n");
            let _ = std::io::stderr().flush();
            rpassword::prompt_password(format!("{label} (Enter to cancel): ")).ok().filter(|s| !s.is_empty())
        }
        _ => secret_dialog(label),
    }
}

/// A native masked input box. The label travels in an environment variable.
fn secret_dialog(label: &str) -> Option<String> {
    use std::process::Command;
    let text =
        format!("SeaDive needs your {label}.\nIt is typed straight into the field and never sent to the AI model.");
    #[cfg(target_os = "windows")]
    {
        let script = r#"Add-Type -AssemblyName System.Windows.Forms
$f = New-Object Windows.Forms.Form; $f.Text = 'SeaDive'; $f.Width = 420; $f.Height = 190; $f.TopMost = $true; $f.StartPosition = 'CenterScreen'
$l = New-Object Windows.Forms.Label; $l.Text = $env:SEADIVE_ASK; $l.SetBounds(12, 10, 390, 44)
$t = New-Object Windows.Forms.TextBox; $t.UseSystemPasswordChar = $true; $t.SetBounds(12, 60, 380, 24)
$ok = New-Object Windows.Forms.Button; $ok.Text = 'Type it'; $ok.DialogResult = 'OK'; $ok.SetBounds(220, 100, 80, 28)
$no = New-Object Windows.Forms.Button; $no.Text = 'Cancel'; $no.DialogResult = 'Cancel'; $no.SetBounds(312, 100, 80, 28)
$f.Controls.AddRange(@($l, $t, $ok, $no)); $f.AcceptButton = $ok; $f.CancelButton = $no
if ($f.ShowDialog() -eq 'OK') { [Console]::Out.Write($t.Text) }"#;
        let out = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-STA", "-Command", script])
            .env("SEADIVE_ASK", &text)
            .output()
            .ok()?;
        let s = String::from_utf8_lossy(&out.stdout).to_string();
        return (!s.is_empty()).then_some(s);
    }
    #[cfg(target_os = "macos")]
    {
        let out = Command::new("osascript")
            .args(["-e", "text returned of (display dialog (system attribute \"SEADIVE_ASK\") default answer \"\" with hidden answer with title \"SeaDive\" buttons {\"Cancel\", \"Type it\"} default button \"Type it\")"])
            .env("SEADIVE_ASK", &text)
            .output()
            .ok()?;
        let s = String::from_utf8_lossy(&out.stdout).trim_end_matches('\n').to_string();
        return (out.status.success() && !s.is_empty()).then_some(s);
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let out = Command::new("zenity").args(["--password", "--title=SeaDive"]).output().ok()?;
        let s = String::from_utf8_lossy(&out.stdout).trim_end_matches('\n').to_string();
        let _ = text;
        (out.status.success() && !s.is_empty()).then_some(s)
    }
}

/// What was typed under a plan: go, stop, or what to change.
fn plan_answer(plan: &str, said: &str) -> Option<String> {
    let low = said.trim().trim_end_matches(['.', '!', '۔']).to_lowercase();
    match low.as_str() {
        "" | "yes" | "y" | "haan" | "han" | "ok" | "okay" | "start" | "ہاں" | "جی" | "ٹھیک ہے" => {
            Some(plan.to_string())
        }
        "no" | "n" | "nope" | "nah" | "nahi" | "nahin" | "na" | "stop" | "cancel" | "quit" | "exit" | "ruko"
        | "نہیں" | "نہ" | "رکو" | "منسوخ" | "بند کرو" => None,
        _ => Some(format!("{plan}\nThe user changed this: {}", said.trim())),
    }
}

#[test]
fn a_no_stops_the_plan() {
    for no in ["No", "NO\n", "nope", "Cancel.", "نہیں", "نہ۔", "stop"] {
        assert!(plan_answer("1. x", no).is_none(), "{no}");
    }
    assert_eq!(plan_answer("1. x", "\n").as_deref(), Some("1. x"));
    assert!(plan_answer("1. x", "no sugar in step 1").unwrap().contains("no sugar"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_do_not_print() {
        let s = Secret("hunter2".into());
        assert_eq!(format!("{s:?}"), "Secret(***)");
        assert_eq!(s.expose(), "hunter2");
    }

    #[tokio::test]
    async fn a_stop_closes_the_open_question() {
        let g = Guard::new();
        let hub = Arc::new(PromptHub::new(Confirmer::Deny).with_guard(g.clone()));
        hub.ui_connected();
        let mut ev = hub.events.subscribe();
        let h = hub.clone();
        let t = tokio::spawn(async move { h.confirm("send it").await });
        assert!(matches!(ev.recv().await.unwrap(), UiEvent::Prompt { .. }));
        g.request_stop();
        let ok = tokio::time::timeout(Duration::from_secs(2), t).await.expect("still open after a stop").unwrap();
        assert!(!ok);
        assert!(matches!(ev.recv().await.unwrap(), UiEvent::PromptClosed { .. }));
    }

    #[tokio::test]
    async fn the_web_app_answers_prompts() {
        let hub = std::sync::Arc::new(PromptHub::new(Confirmer::Deny));
        assert!(!hub.confirm("anything").await, "no app and Deny means no");
        hub.ui_connected();
        let mut rx = hub.events.subscribe();
        let h2 = hub.clone();
        let answerer = tokio::spawn(async move {
            let mut n = 0;
            while let Ok(ev) = rx.recv().await {
                if let UiEvent::Prompt { id, kind, .. } = ev {
                    let a = if kind == "secret" { Answer::Secret(Some("1234".into())) } else { Answer::Confirm(true) };
                    assert!(h2.answer(&id, a));
                    n += 1;
                    if n == 2 {
                        break;
                    }
                }
            }
        });
        assert!(hub.confirm("send the email").await);
        assert_eq!(hub.secret("PIN").await.unwrap().expose(), "1234");
        answerer.await.unwrap();
        assert!(!hub.answer("nope", Answer::Confirm(true)));
    }
}
