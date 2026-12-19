//! Proving it is you before the vault opens, with no hands where the computer
//! can: Windows Hello (face or fingerprint), a fingerprint reader on Linux,
//! or your own check (a webcam face match, a voice match) run as a command.
//! The passphrase, typed or spoken in the web app, is always the last resort.

use std::process::Stdio;
use std::time::Duration;

use anyhow::{bail, Result};

use crate::config::Config;

/// What a check said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Yes,
    No(String),
    /// This computer cannot do this check.
    Unavailable(String),
}

/// Windows Hello through Windows PowerShell's WinRT bridge: it shows the
/// system face / fingerprint / PIN prompt. Exit 0 verified, 1 refused, 2 not set up.
#[cfg(windows)]
const HELLO: &str = r#"
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$asTask = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object { $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' })[0]
function Await($op, $type) { $t = $asTask.MakeGenericMethod($type).Invoke($null, @($op)); $t.Wait(-1) | Out-Null; $t.Result }
[Windows.Security.Credentials.UI.UserConsentVerifier, Windows.Security.Credentials.UI, ContentType = WindowsRuntime] | Out-Null
$avail = Await ([Windows.Security.Credentials.UI.UserConsentVerifier]::CheckAvailabilityAsync()) ([Windows.Security.Credentials.UI.UserConsentVerifierAvailability])
if ($avail -ne 'Available') { Write-Output "unavailable: $avail"; exit 2 }
$r = Await ([Windows.Security.Credentials.UI.UserConsentVerifier]::RequestVerificationAsync('SeaDive wants to open your vault')) ([Windows.Security.Credentials.UI.UserConsentVerificationResult])
Write-Output $r
if ($r -eq 'Verified') { exit 0 } else { exit 1 }
"#;

async fn run(program: &str, args: &[&str], timeout: Duration) -> Result<(i32, String)> {
    let mut cmd = tokio::process::Command::new(program);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let child = cmd.spawn()?;
    match tokio::time::timeout(timeout, child.wait_with_output()).await {
        Ok(out) => {
            let out = out?;
            let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
            Ok((out.status.code().unwrap_or(-1), text.trim().chars().take(300).collect()))
        }
        Err(_) => bail!("the check took longer than {} s", timeout.as_secs()),
    }
}

fn on_path(exe: &str) -> bool {
    let sep = if cfg!(windows) { ';' } else { ':' };
    std::env::var("PATH").unwrap_or_default().split(sep).any(|d| std::path::Path::new(d).join(exe).is_file())
}

/// Runs one device check. The passphrase is not one: the engine asks for it.
pub async fn check(method: &str, cfg: &Config) -> Verdict {
    match method {
        "windows-hello" | "hello" => windows_hello().await,
        "fingerprint" => fingerprint().await,
        "command" | "face" | "voice" => match &cfg.vault_unlock_command {
            None => Verdict::Unavailable("no vault_unlock_command is set".into()),
            Some(c) => {
                let (sh, flag) = if cfg!(windows) { ("powershell.exe", "-Command") } else { ("sh", "-c") };
                match run(sh, &["-NoProfile", flag, c][usize::from(!cfg!(windows))..], Duration::from_secs(60)).await {
                    Ok((0, _)) => Verdict::Yes,
                    Ok((code, text)) => Verdict::No(format!("your check said no (exit {code}) {text}")),
                    Err(e) => Verdict::No(e.to_string()),
                }
            }
        },
        other => Verdict::Unavailable(format!("unknown unlock method {other:?}")),
    }
}

#[cfg(windows)]
async fn windows_hello() -> Verdict {
    match run("powershell.exe", &["-NoProfile", "-NonInteractive", "-Command", HELLO], Duration::from_secs(90)).await {
        Ok((0, _)) => Verdict::Yes,
        Ok((2, t)) => Verdict::Unavailable(format!("Windows Hello is not set up ({t})")),
        Ok((_, t)) => Verdict::No(format!("Windows Hello said {t}")),
        Err(e) => Verdict::Unavailable(e.to_string()),
    }
}

#[cfg(not(windows))]
async fn windows_hello() -> Verdict {
    Verdict::Unavailable("Windows Hello is only on Windows".into())
}

async fn fingerprint() -> Verdict {
    if !cfg!(target_os = "linux") || !on_path("fprintd-verify") {
        return Verdict::Unavailable("no fprintd-verify on this computer".into());
    }
    match run("fprintd-verify", &[], Duration::from_secs(30)).await {
        Ok((0, t)) if t.contains("verify-match") => Verdict::Yes,
        Ok((_, t)) if t.contains("No devices") || t.contains("no enrolled") => Verdict::Unavailable(t),
        Ok((_, t)) => Verdict::No(t),
        Err(e) => Verdict::No(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn command_check_uses_the_exit_code() {
        if cfg!(windows) {
            return;
        }
        let mut cfg = Config::default();
        assert!(matches!(check("command", &cfg).await, Verdict::Unavailable(_)));
        cfg.vault_unlock_command = Some("exit 0".into());
        assert_eq!(check("command", &cfg).await, Verdict::Yes);
        cfg.vault_unlock_command = Some("echo not you; exit 3".into());
        assert!(matches!(check("face", &cfg).await, Verdict::No(m) if m.contains("not you")));
        assert!(matches!(check("windows-hello", &cfg).await, Verdict::Unavailable(_)));
    }
}
