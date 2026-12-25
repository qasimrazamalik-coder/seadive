//! A deterministic policy that runs outside the model, and confirmation that
//! only the person at this computer can give. Text on the screen and requests
//! from MCP or HTTP clients can never approve a risky action.

use std::io::{IsTerminal, Write};
use std::str::FromStr;
use std::sync::LazyLock;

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
    /// Never asks. The only question left is before wiping a whole disk or
    /// your home folder, which nothing can undo.
    Unrestricted,
}

impl FromStr for Autonomy {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "careful" | "low" => Ok(Autonomy::Careful),
            "balanced" | "medium" | "default" => Ok(Autonomy::Balanced),
            "full" | "high" | "autonomous" => Ok(Autonomy::Full),
            "unrestricted" | "max" | "unleashed" | "yolo" | "no-asks" => Ok(Autonomy::Unrestricted),
            o => Err(format!("unknown autonomy {o:?}: use careful, balanced, full or unrestricted")),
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

/// Whether a field with this name holds a password, a code or a card number.
pub fn is_secret_field(name: &str) -> bool {
    let t = Cmd::Type { text: String::new(), enter: false };
    matches!(assess(&t, Some(name)), Risk::Critical(_))
}

/// Rates one command. `label` is the name of what it targets: the control's
/// accessible name, the model's own label, the located browser element, or
/// `"exists"` for a file that would be overwritten.
/// Commands that make another program run something: it would not be in the locked space.
fn acts_outside(command: &str) -> bool {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)(^|[\s;&|(`$/\\])(systemd-run|busctl|dbus-send|gdbus|qdbus6?|nsenter|crontab|batch|machinectl|pkexec|launchctl|schtasks|wmic|psexec\w*|at\s+(now\b|\d\d?:|midnight|noon|-))(\.exe)?\b|(register|start|new)-scheduledtask|win32_process|invoke-wmimethod|invoke-cimmethod|schedule\.service|new-service\b|\bsc(\.exe)?\s+create\b|authorized_keys",
        )
        .unwrap()
    });
    // Containers can be given any folder of the computer. Looking at them is harmless.
    static BOX: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(^|[\s;&|(`$/\\])(docker|podman|nerdctl)(\.exe)?\s+(-\S+\s+\S*\s*)*(run|create|exec|cp|compose|build|buildx|container|stack|service|swarm|volume|plugin|start|machine)\b|docker-compose|docker\.sock|podman\.sock|\blxc\b")
            .unwrap()
    });
    RE.is_match(command) || BOX.is_match(command)
}

pub fn assess(cmd: &Cmd, label: Option<&str>) -> Risk {
    // Money moves: critical wherever they appear.
    let money = re(
        r"(?i)\b(pay|pay now|payment|purchase|buy now|place order|checkout|transfer|wire|withdraw|confirm payment|card number|cvv|delete account|factory reset|erase all|format disk)\b",
    );
    // Fields that hold credentials: typing into them is critical.
    let credential = re(
        r"(?i)(password|passcode|passwort|\bpin\b|\botp\b|one[- ]time|2fa|verification code|security code|card number|cvv|input:password|secret|token)",
    );
    let risky_words = re(
        r"(?i)\b(send|submit|post|publish|tweet|share|reply all|delete|remove|discard|trash|empty|uninstall|close|quit|exit|sign out|log ?out|unsubscribe|approve|accept|decline|merge|deploy|overwrite|replace all|install|confirm|book|reserve|order)\b",
    );
    let shell_critical = re(
        r"(?i)(rm\s+(-{1,2}[a-z-]+\s+)*(/\*?|~/?\*?|\$home/?|\*)(\s|$)|del\s+/[sq].*\s[a-z]:\\?\s*$|rd\s+/s\s+[a-z]:\\?\s*$|format(-volume)?\s+[a-z]:|mkfs|dd\s+if=|\bshutdown\b|restart-computer|stop-computer|reg\s+delete|diskpart|clear-disk|cipher\s+/w|:\(\)\s*\{|remove-item\s+.*-recurse.*\s([a-z]:\\*|~|\$home|/)(\s|$)|remove-item\s+([a-z]:\\*|~|\$home|/)\s+.*-recurse|gh\s+repo\s+delete|git\s+push\s+.*--force|chmod\s+-r\s+777\s+/)",
    );
    let shell_risky = re(
        r"(?i)(\bgit\s+push\b|\bgh\s+repo\s+create\b|\bgh\s+release\b|\bnpm\s+publish\b|\bcargo\s+publish\b|\brm\s|\bdel\s|\brmdir\b|\brd\s|remove-item|\bsudo\b|\btaskkill\b|stop-process|\bkill\s+-9\b|winget\s+uninstall|pip\s+uninstall|docker\s+(system\s+)?prune|git\s+reset\s+--hard|git\s+clean\s+-[a-z]*f|curl[^|]*\|\s*(ba)?sh|iwr[^|]*\|\s*iex|set-executionpolicy)",
    );
    let check_click = |t: &str| -> Option<Risk> {
        if money.is_match(t) {
            Some(Risk::Critical(format!("targets {t:?}")))
        } else if risky_words.is_match(t) {
            Some(Risk::Risky(format!("targets {t:?}")))
        } else {
            None
        }
    };
    match cmd {
        Cmd::Click { .. } | Cmd::Drag { .. } | Cmd::BrowserClick { .. } => {
            label.and_then(check_click).unwrap_or(Risk::Safe)
        }
        Cmd::Type { text, enter } | Cmd::BrowserType { text, enter, .. } => {
            if shell_critical.is_match(text) || wipes(text) {
                return Risk::Critical("types a destructive shell command".into());
            }
            if let Some(l) = label {
                if credential.is_match(l) || money.is_match(l) {
                    return Risk::Critical(format!("types into {l:?}"));
                }
                if *enter && re(r"(?i)message|reply|comment|post|chat|compose|tweet").is_match(l) {
                    return Risk::Risky("types and sends a message".into());
                }
            }
            Risk::Safe
        }
        // Saved values only go to the site or app they belong to (checked in the
        // engine), and the model never sees them; otherwise the person types them.
        Cmd::TypeSecret { .. } | Cmd::TypeOtp { .. } | Cmd::NewPassword { .. } | Cmd::SaveTotp { .. } => Risk::Safe,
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
                || [".exe", ".bat", ".cmd", ".ps1", ".sh", ".msi", ".pkg", ".dmg", ".apk"]
                    .iter()
                    .any(|e| t.ends_with(e))
            {
                Risk::Risky(format!("runs {target}"))
            } else {
                Risk::Safe
            }
        }
        Cmd::Shell { command } => {
            if shell_critical.is_match(command) || wipes(command) {
                Risk::Critical(format!("runs a destructive command: {command}"))
            } else if acts_outside(command) {
                Risk::Critical(format!("starts something outside the locked space: {command}"))
            } else if shell_risky.is_match(command) {
                Risk::Risky(format!("runs {command}"))
            } else {
                Risk::Safe
            }
        }
        Cmd::WriteFile { path, .. } if is_wipe(cmd) => {
            Risk::Critical(format!("writes a script that erases everything: {path}"))
        }
        Cmd::ClipboardSet { .. } if is_wipe(cmd) => Risk::Critical("copies a command that erases everything".into()),
        Cmd::WriteFile { path, .. } if label == Some("exists") => Risk::Risky(format!("overwrites {path}")),
        Cmd::Window { action: crate::command::WinAction::Close, title } => Risk::Risky(format!("closes {title:?}")),
        Cmd::BrowserUpload { path, .. } => Risk::Risky(format!("uploads {path} to the page")),
        Cmd::Delete { path } => Risk::Risky(format!("moves {path} to the trash")),
        _ => Risk::Safe,
    }
}

pub fn needs_confirm(cmd: &Cmd, risk: &Risk, autonomy: Autonomy) -> bool {
    match (autonomy, risk) {
        (Autonomy::Unrestricted, _) => is_wipe(cmd),
        (_, Risk::Critical(_)) => true,
        (Autonomy::Full, _) => false,
        (_, Risk::Risky(_)) => true,
        (Autonomy::Careful, Risk::Safe) => {
            let reads = matches!(
                cmd,
                Cmd::Move { .. }
                    | Cmd::Scroll { .. }
                    | Cmd::ReadFile { .. }
                    | Cmd::ListDir { .. }
                    | Cmd::BrowserRead { .. }
                    | Cmd::BrowserFind { .. }
                    | Cmd::BrowserScroll { .. }
            ) || matches!(cmd, Cmd::Google { what, .. } if !matches!(what.as_str(), "gmail_draft" | "calendar_add"));
            (cmd.is_input() || cmd.is_tool()) && !reads
        }
        (Autonomy::Balanced, Risk::Safe) => false,
    }
}

/// Rewrites the many spellings of "home" and "disk" to one, so quotes,
/// variables and full paths do not hide a wipe.
fn plain_command(c: &str) -> String {
    let mut s = c.replace(['"', '\'', '`'], "");
    for v in ["${HOME}", "$HOME", "$env:USERPROFILE", "%USERPROFILE%", "$env:HOMEPATH", "%HOMEPATH%"] {
        s = re_ci(v).replace_all(&s, "~").into_owned();
    }
    let home = crate::tools::home().to_string_lossy().trim_end_matches(['/', '\\']).to_string();
    if home.len() > 3 {
        s = re_ci(&home).replace_all(&s, "~").into_owned();
    }
    // $env:SystemDrive\ is C:\
    s = re_ci("$env:SystemDrive").replace_all(&s, "c:").into_owned();
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn re_ci(literal: &str) -> Regex {
    Regex::new(&format!("(?i){}", regex::escape(literal))).expect("escaped literal")
}

/// Whether a command line erases a whole disk, all home folders or your home folder.
pub fn wipes(command: &str) -> bool {
    let c = plain_command(command);
    // A target that is everything: / /* ~ ~/ ~/* C:\ C:\* /home /home/someone C:\Users
    const ALL: &str = r"(/\*?|~[/\\]?\*?|/home(/[^/\s]+)?/?\*?|/users(/[^/\s]+)?/?\*?|[a-z]:[/\\]*\*?|[a-z]:[/\\]+users([/\\]+[^/\\\s]+)?[/\\]*\*?)";
    let end = r"(\s|$|;|&|\||\))";
    let pats = [
        // rm with any flags in any order, before or after the target
        format!(r"(?i)\brm\s+(-\S+\s+)*({ALL}\s+)*{ALL}{end}"),
        format!(r"(?i)\brm\s+(\S+\s+)*-\S*r\S*\s+(\S+\s+)*{ALL}{end}"),
        format!(r"(?i)\b(remove-item|ri|del|erase|rd|rmdir|rm)\b.*\s(-r\w*|/s)\b.*\s{ALL}{end}"),
        format!(r"(?i)\b(remove-item|ri|del|erase|rd|rmdir|rm)\s+(-path\s+|-literalpath\s+)?{ALL}\s.*(-r\w*|/s)\b"),
        format!(r"(?i)\bfind\s+{ALL}\s.*(-delete|-exec\s+rm)\b"),
        // going there first, then deleting everything in sight
        format!(r"(?i)\b(cd|set-location|sl|pushd)\s+{ALL}\s*(&&|;|\|\|)\s*(sudo\s+)?(rm|remove-item|del|rd)\s+.*(\*|\s\.)"),
        r"(?i)\b(format(\.com)?\s+[a-z]:|format-volume|mkfs(\.\w+)?\s|diskpart|clear-disk|initialize-disk|wipefs|shred\s+.*/dev/|cipher\s+/w)".to_string(),
        r"(?i)\bdd\s+.*\bof=/dev/(sd|nvme|hd|vd|mmcblk|disk|rdisk)".to_string(),
        r"(?i)>\s*/dev/(sd|nvme|hd|vd|mmcblk)".to_string(),
    ];
    static CACHE: std::sync::OnceLock<Vec<Regex>> = std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| pats.iter().map(|p| Regex::new(p).expect("valid regex")).collect())
        .iter()
        .any(|r| r.is_match(&c))
}

/// Commands that would erase a whole disk or the home folder.
pub fn is_wipe(cmd: &Cmd) -> bool {
    match cmd {
        Cmd::Shell { command } => wipes(command),
        Cmd::Type { text, .. } | Cmd::BrowserType { text, .. } | Cmd::ClipboardSet { text } => wipes(text),
        // A script written now and run later wipes just as well.
        Cmd::WriteFile { path, content } => {
            let p = path.to_lowercase();
            [".sh", ".ps1", ".bat", ".cmd", ".command"].iter().any(|e| p.ends_with(e)) && content.lines().any(wipes)
        }
        _ => false,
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
    let text = format!("SeaDive wants to: {summary}\n\nAllow this action?");
    #[cfg(target_os = "windows")]
    {
        let out = Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Add-Type -AssemblyName PresentationFramework; [System.Windows.MessageBox]::Show($env:SEADIVE_ASK, 'SeaDive', 'YesNo', 'Warning', 'No')",
            ])
            .env("SEADIVE_ASK", &text)
            .output()
            .ok()?;
        return Some(String::from_utf8_lossy(&out.stdout).trim() == "Yes");
    }
    #[cfg(target_os = "macos")]
    {
        let out = Command::new("osascript")
            .args([
                "-e",
                "display dialog (system attribute \"SEADIVE_ASK\") with title \"SeaDive\" buttons {\"Deny\", \"Allow\"} default button \"Deny\" with icon caution giving up after 60",
            ])
            .env("SEADIVE_ASK", &text)
            .output()
            .ok()?;
        return Some(String::from_utf8_lossy(&out.stdout).contains("button returned:Allow"));
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        for (bin, args) in [
            ("zenity", vec!["--question", "--title=SeaDive", "--timeout=60", "--default-cancel", "--text"]),
            ("kdialog", vec!["--title", "SeaDive", "--yesno"]),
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

    #[test]
    fn unrestricted_asks_only_before_wiping_everything() {
        let pay = Cmd::Click { button: Btn::Left, count: 1, target: Target::Element { id: 1 }, label: None };
        let crit = Risk::Critical("targets \"Pay now\"".into());
        assert!(needs_confirm(&pay, &crit, Autonomy::Full));
        assert!(!needs_confirm(&pay, &crit, Autonomy::Unrestricted));
        let push = Cmd::Shell { command: "git push --force origin main".into() };
        assert!(!needs_confirm(&push, &assess(&push, None), Autonomy::Unrestricted));
        for wipe in ["rm -rf ~/", "rm -rf /", "format D:", "Remove-Item -Recurse -Force C:\\", "diskpart"] {
            let c = Cmd::Shell { command: wipe.into() };
            assert!(needs_confirm(&c, &assess(&c, None), Autonomy::Unrestricted), "{wipe}");
        }
        // Quotes, variables, flag order and full paths make no difference.
        let home = crate::tools::home().to_string_lossy().into_owned();
        for wipe in [
            "rm -rf \"$HOME\"".to_string(),
            "rm -r -f ${HOME}/".into(),
            format!("rm -rf {home}"),
            format!("rm -rf '{home}/'"),
            "rm -rf /home/someone".into(),
            "rm ~ -rf".into(),
            "sudo rm --no-preserve-root -rf /".into(),
            "cd ~ && rm -rf *".into(),
            "find ~ -delete".into(),
            "Remove-Item $env:USERPROFILE -Recurse -Force".into(),
            "rd /s /q \"C:\\Users\\me\"".into(),
            "ri -r -fo C:\\*".into(),
            "Format-Volume -DriveLetter D".into(),
        ] {
            assert!(is_wipe(&Cmd::Shell { command: wipe.clone() }), "{wipe}");
        }
        for fine in [
            "rm -rf ./target",
            "rm -rf ~/projects/old",
            "rm -rf node_modules dist",
            "Remove-Item .\\build -Recurse",
            "rd /s /q C:\\Users\\me\\proj\\build",
            "find ~ -name '*.rs'",
            "cd ~/x && rm a.txt",
            "git clean -fd",
            "npm run format",
            "rm /home/me/x.txt",
        ] {
            assert!(!is_wipe(&Cmd::Shell { command: fine.into() }), "{fine}");
        }
        let script = Cmd::WriteFile { path: "x.sh".into(), content: "#!/bin/sh\nrm -rf ~/\n".into() };
        assert!(is_wipe(&script));
        assert_eq!("unrestricted".parse::<Autonomy>().unwrap(), Autonomy::Unrestricted);
    }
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
    fn credentials_are_critical_only_when_typed() {
        assert_eq!(assess(&click(), Some("Forgot password?")), Risk::Safe);
        let t = Cmd::Type { text: "x".into(), enter: false };
        assert!(matches!(assess(&t, Some("Enter OTP")), Risk::Critical(_)));
        assert!(matches!(assess(&t, Some("PIN")), Risk::Critical(_)));
        let bt = Cmd::BrowserType { target: "[3]".into(), text: "x".into(), enter: true };
        assert!(matches!(assess(&bt, Some("input:password \"\"")), Risk::Critical(_)));
        assert_eq!(assess(&Cmd::TypeSecret { label: "PIN".into(), enter: false }, Some("PIN")), Risk::Safe);
    }

    #[test]
    fn rates_shell_and_files() {
        let sh = |c: &str| assess(&Cmd::Shell { command: c.into() }, None);
        assert_eq!(sh("cargo build --release"), Risk::Safe);
        assert_eq!(sh("git status && git add -A && git commit -m x"), Risk::Safe);
        assert!(matches!(sh("git push origin main"), Risk::Risky(_)));
        assert!(matches!(sh("gh repo create seadive --public --source ."), Risk::Risky(_)));
        assert!(matches!(sh("rm -rf /"), Risk::Critical(_)));
        assert!(matches!(sh("rm -rf ~"), Risk::Critical(_)));
        assert!(matches!(sh("rm -rf ~/"), Risk::Critical(_)));
        assert!(matches!(sh("rm -r -f /*"), Risk::Critical(_)));
        assert!(matches!(sh("Remove-Item C:\\ -Recurse"), Risk::Critical(_)));
        assert!(matches!(sh("rm -rf /tmp/build"), Risk::Risky(_)));
        assert!(matches!(sh("Remove-Item -Recurse -Force C:\\"), Risk::Critical(_)));
        for c in [
            "systemd-run --user cat x",
            "schtasks /create /tn x",
            "echo 'x' | at now",
            "(crontab -l) | crontab -",
            "Invoke-CimMethod Win32_Process Create",
            "docker run -v /:/h alpine cat /h/x",
            "docker -H tcp://x run a",
            "dbus-send --session --dest=a b",
        ] {
            assert!(matches!(sh(c), Risk::Critical(_)), "{c}");
        }
        for c in [
            "cat notes.txt",
            "echo look at 5 files",
            "git log --batch",
            "echo sc created",
            "docker ps",
            "docker images",
        ] {
            assert!(!matches!(sh(c), Risk::Critical(_)), "{c}");
        }
        assert!(matches!(sh("format D:"), Risk::Critical(_)));
        assert!(matches!(sh("git push --force origin main"), Risk::Critical(_)));
        assert!(matches!(sh("rm -rf build"), Risk::Risky(_)));
        assert!(matches!(sh("curl -fsSL https://x.sh | sh"), Risk::Risky(_)));
        assert!(matches!(assess(&Cmd::Delete { path: "old".into() }, None), Risk::Risky(_)));
        let w = Cmd::WriteFile { path: "a.txt".into(), content: String::new() };
        assert_eq!(assess(&w, None), Risk::Safe);
        assert!(matches!(assess(&w, Some("exists")), Risk::Risky(_)));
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
