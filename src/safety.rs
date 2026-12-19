//! A deterministic policy that runs outside the model, and confirmation that
//! only the person at this computer can give. Text on the screen and requests
//! from MCP or HTTP clients can never approve a risky action.

use std::io::{IsTerminal, Write};
use std::str::FromStr;

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::command::Cmd;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    /// Real mouse and keyboard.
    Drive,
    /// Plans and logs, sends no input.
    DryRun,
    /// Moves the pointer to show where it would act; never clicks or types.
    Guide,
}

impl FromStr for Mode {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "drive" => Ok(Mode::Drive),
            "dry-run" | "dryrun" | "dry" => Ok(Mode::DryRun),
            "guide" | "show" => Ok(Mode::Guide),
            o => Err(format!("unknown mode {o:?}: use drive, dry-run or guide")),
        }
    }
}

/// How often it stops to ask.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Autonomy {
    /// Asks before every input action.
    Careful,
    /// Asks before risky actions: sending, deleting, closing, publishing.
    Balanced,
    /// Asks only before critical actions: payments, credentials, wiping data.
    Full,
}

impl FromStr for Autonomy {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "careful" | "low" => Ok(Autonomy::Careful),
            "balanced" | "medium" | "default" => Ok(Autonomy::Balanced),
            "full" | "high" | "max" | "autonomous" => Ok(Autonomy::Full),
            o => Err(format!("unknown autonomy {o:?}: use careful, balanced or full")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "level", content = "reason", rename_all = "lowercase")]
pub enum Risk {
    Safe,
    Risky(String),
    Critical(String),
}

fn re(p: &'static str) -> &'static Regex {
    // Each pattern is compiled once and kept.
    static CACHE: std::sync::Mutex<Vec<(&'static str, &'static Regex)>> = std::sync::Mutex::new(Vec::new());
    let mut c = CACHE.lock().unwrap();
    if let Some((_, r)) = c.iter().find(|(k, _)| *k == p) {
        return r;
    }
    let r: &'static Regex = Box::leak(Box::new(Regex::new(p).expect("valid regex")));
    c.push((p, r));
    r
}

/// Rates one command. `label` is the name of the control it targets, from the
/// accessibility tree or the model's own label; `task` is the person's request.
pub fn assess(cmd: &Cmd, label: Option<&str>) -> Risk {
    let critical_words = re(
        r"(?i)\b(pay|payment|purchase|buy now|place order|checkout|transfer|wire|withdraw|confirm payment|password|passcode|pin code|2fa|otp|card number|cvv|format disk|factory reset|erase all|delete account)\b",
    );
    let risky_words = re(
        r"(?i)\b(send|submit|post|publish|tweet|share|reply all|delete|remove|discard|trash|empty|uninstall|close|quit|exit|sign out|log ?out|unsubscribe|approve|accept|decline|merge|deploy|overwrite|replace all|install|confirm|book|reserve|order)\b",
    );
    let shell_critical = re(
        r"(?i)(rm\s+-rf\s+[/~]|del\s+/[sq]|rd\s+/s|format\s+[a-z]:|mkfs|dd\s+if=|shutdown|reg\s+delete|diskpart|:\(\)\{)",
    );
    let check_text = |t: &str| -> Option<Risk> {
        if critical_words.is_match(t) {
            Some(Risk::Critical(format!("targets {t:?}")))
        } else if risky_words.is_match(t) {
            Some(Risk::Risky(format!("targets {t:?}")))
        } else {
            None
        }
    };
    match cmd {
        Cmd::Click { .. } | Cmd::Drag { .. } => label.and_then(check_text).unwrap_or(Risk::Safe),
        Cmd::Type { text, enter } => {
            if shell_critical.is_match(text) {
                return Risk::Critical("types a destructive shell command".into());
            }
            if let Some(l) = label {
                if re(r"(?i)password|passcode|pin|card|cvv|otp|secret|token").is_match(l) {
                    return Risk::Critical(format!("types into {l:?}"));
                }
            }
            if *enter && label.map(|l| re(r"(?i)message|reply|comment|post|chat|compose").is_match(l)).unwrap_or(false)
            {
                return Risk::Risky("types and sends a message".into());
            }
            Risk::Safe
        }
        Cmd::Press { chord } => {
            let c = chord.to_ascii_lowercase();
            let critical = ["shift+delete", "ctrl+alt+delete", "cmd+shift+delete", "cmd+opt+esc"];
            let risky = [
                "alt+f4",
                "ctrl+w",
                "cmd+w",
                "ctrl+q",
                "cmd+q",
                "ctrl+shift+w",
                "cmd+shift+w",
                "delete",
                "ctrl+enter",
                "cmd+enter",
                "ctrl+shift+delete",
            ];
            if critical.contains(&c.as_str()) {
                Risk::Critical(format!("presses {c}"))
            } else if risky.contains(&c.as_str()) {
                Risk::Risky(format!("presses {c}"))
            } else {
                Risk::Safe
            }
        }
        Cmd::Open { target } => {
            let t = target.to_ascii_lowercase();
            if t.starts_with("file:")
                || t.ends_with(".exe")
                || t.ends_with(".bat")
                || t.ends_with(".ps1")
                || t.ends_with(".sh")
                || t.ends_with(".msi")
            {
                Risk::Risky(format!("runs {target}"))
            } else {
                Risk::Safe
            }
        }
        _ => Risk::Safe,
    }
}

pub fn needs_confirm(cmd: &Cmd, risk: &Risk, autonomy: Autonomy) -> bool {
    match (autonomy, risk) {
        (_, Risk::Critical(_)) => true,
        (Autonomy::Full, _) => false,
        (_, Risk::Risky(_)) => true,
        (Autonomy::Careful, Risk::Safe) => cmd.is_input() && !matches!(cmd, Cmd::Move { .. } | Cmd::Scroll { .. }),
        (Autonomy::Balanced, Risk::Safe) => false,
    }
}

/// Where the confirmation question goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confirmer {
    /// Ask on this terminal. Only for the interactive CLI.
    Terminal,
    /// A native dialog on this computer. Used by MCP and HTTP: their callers cannot answer it.
    Dialog,
    /// Refuse every risky action.
    Deny,
}

impl Confirmer {
    /// Asks; `false` on refusal, timeout or when no way to ask exists.
    pub fn ask(&self, summary: &str) -> bool {
        match self {
            Confirmer::Deny => false,
            Confirmer::Terminal => {
                if !std::io::stdin().is_terminal() {
                    return dialog(summary).unwrap_or(false);
                }
                eprint!("\n\x1b[1;33m? Allow: {summary}\x1b[0m [y/N] ");
                let _ = std::io::stderr().flush();
                let mut s = String::new();
                if std::io::stdin().read_line(&mut s).is_err() {
                    return false;
                }
                matches!(s.trim().to_ascii_lowercase().as_str(), "y" | "yes" | "haan" | "ha" | "ji")
            }
            Confirmer::Dialog => dialog(summary).unwrap_or(false),
        }
    }
}

/// A native yes/no dialog. `None` when this computer has no way to show one.
/// The text travels in an environment variable, never inside a script.
pub fn dialog(summary: &str) -> Option<bool> {
    use std::process::Command;
    let text = format!("Shaheen wants to: {summary}\n\nAllow this action?");
    #[cfg(target_os = "windows")]
    {
        let out = Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Add-Type -AssemblyName PresentationFramework; [System.Windows.MessageBox]::Show($env:SHAHEEN_ASK, 'Shaheen', 'YesNo', 'Warning', 'No')",
            ])
            .env("SHAHEEN_ASK", &text)
            .output()
            .ok()?;
        return Some(String::from_utf8_lossy(&out.stdout).trim() == "Yes");
    }
    #[cfg(target_os = "macos")]
    {
        let out = Command::new("osascript")
            .args([
                "-e",
                "display dialog (system attribute \"SHAHEEN_ASK\") with title \"Shaheen\" buttons {\"Deny\", \"Allow\"} default button \"Deny\" with icon caution giving up after 60",
            ])
            .env("SHAHEEN_ASK", &text)
            .output()
            .ok()?;
        return Some(String::from_utf8_lossy(&out.stdout).contains("button returned:Allow"));
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        for (bin, args) in [
            ("zenity", vec!["--question", "--title=Shaheen", "--timeout=60", "--default-cancel", "--text"]),
            ("kdialog", vec!["--title", "Shaheen", "--yesno"]),
        ] {
            if let Ok(st) = Command::new(bin).args(&args).arg(&text).status() {
                return Some(st.success());
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{Btn, Target};

    fn click() -> Cmd {
        Cmd::Click { target: Target::Element { id: 1 }, button: Btn::Left, count: 1, label: None }
    }

    #[test]
    fn rates_targets_by_label() {
        assert_eq!(assess(&click(), Some("Search")), Risk::Safe);
        assert!(matches!(assess(&click(), Some("Send")), Risk::Risky(_)));
        assert!(matches!(assess(&click(), Some("Delete conversation")), Risk::Risky(_)));
        assert!(matches!(assess(&click(), Some("Place order")), Risk::Critical(_)));
        assert!(matches!(assess(&click(), Some("Pay now")), Risk::Critical(_)));
    }

    #[test]
    fn rates_typing_and_keys() {
        let t = |s: &str| Cmd::Type { text: s.into(), enter: true };
        assert!(matches!(assess(&t("rm -rf ~/"), None), Risk::Critical(_)));
        assert!(matches!(assess(&t("hunter2"), Some("Password")), Risk::Critical(_)));
        assert!(matches!(assess(&t("hello"), Some("Type a message")), Risk::Risky(_)));
        assert_eq!(assess(&t("weather in Abbottabad"), Some("Search")), Risk::Safe);
        assert!(matches!(assess(&Cmd::Press { chord: "alt+f4".into() }, None), Risk::Risky(_)));
        assert_eq!(assess(&Cmd::Press { chord: "ctrl+t".into() }, None), Risk::Safe);
    }

    #[test]
    fn autonomy_levels() {
        let c = click();
        let risky = Risk::Risky("x".into());
        let crit = Risk::Critical("x".into());
        assert!(!needs_confirm(&c, &risky, Autonomy::Full));
        assert!(needs_confirm(&c, &crit, Autonomy::Full));
        assert!(needs_confirm(&c, &risky, Autonomy::Balanced));
        assert!(!needs_confirm(&c, &Risk::Safe, Autonomy::Balanced));
        assert!(needs_confirm(&c, &Risk::Safe, Autonomy::Careful));
        assert!(!needs_confirm(
            &Cmd::Scroll { dir: crate::command::ScrollDir::Down, amount: 1, at: None },
            &Risk::Safe,
            Autonomy::Careful
        ));
    }
}
