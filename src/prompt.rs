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
use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use tokio::sync::{broadcast, oneshot};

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
    Agent { task_id: String, event: crate::agent::Event },
    TaskState { task_id: String, task: String, state: String, result: String },
    Prompt { id: String, kind: &'static str, text: String },
    PromptClosed { id: String },
    Suggestion { text: String },
}

pub enum Answer {
    Confirm(bool),
    Secret(Option<String>),
}

pub struct PromptHub {
    pub fallback: Confirmer,
    pub events: broadcast::Sender<UiEvent>,
    pending: Mutex<HashMap<String, oneshot::Sender<Answer>>>,
    ui_clients: AtomicUsize,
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
        Self { fallback, events, pending: Mutex::new(HashMap::new()), ui_clients: AtomicUsize::new(0) }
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
    pub fn has_ui(&self) -> bool {
        self.ui_clients.load(Ordering::SeqCst) > 0
    }

    /// Delivers an answer from the web app. `false` when no such question is open.
    pub fn answer(&self, id: &str, a: Answer) -> bool {
        let tx = self.pending.lock().unwrap().remove(id);
        match tx {
            Some(tx) => {
                self.emit(UiEvent::PromptClosed { id: id.to_string() });
                tx.send(a).is_ok()
            }
            None => false,
        }
    }

    async fn via_ui(&self, kind: &'static str, text: &str) -> Option<Answer> {
        if !self.has_ui() {
            return None;
        }
        let id = uuid::Uuid::new_v4().simple().to_string()[..10].to_string();
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id.clone(), tx);
        self.emit(UiEvent::Prompt { id: id.clone(), kind, text: text.to_string() });
        let r = tokio::time::timeout(Duration::from_secs(180), rx).await;
        self.pending.lock().unwrap().remove(&id);
        self.emit(UiEvent::PromptClosed { id });
        match r {
            Ok(Ok(a)) => Some(a),
            _ => Some(match kind {
                "secret" => Answer::Secret(None),
                _ => Answer::Confirm(false),
            }),
        }
    }

    /// "Are you sure?" `false` on no, timeout or when nobody can be asked.
    pub async fn confirm(&self, summary: &str) -> bool {
        if let Some(Answer::Confirm(ok)) = self.via_ui("confirm", summary).await {
            return ok;
        }
        let c = self.fallback;
        let s = summary.to_string();
        tokio::task::spawn_blocking(move || c.ask(&s)).await.unwrap_or(false)
    }

    /// Asks for a password, PIN or code. `None` when refused or nobody can be asked.
    pub async fn secret(&self, label: &str) -> Option<Secret> {
        if let Some(Answer::Secret(s)) = self.via_ui("secret", label).await {
            return s.filter(|s| !s.is_empty()).map(Secret);
        }
        let c = self.fallback;
        let l = label.to_string();
        tokio::task::spawn_blocking(move || ask_secret_locally(c, &l)).await.ok().flatten().map(Secret)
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
