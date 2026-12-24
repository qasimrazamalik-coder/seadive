//! What the agent may not touch about itself, and what never reaches a log.
//!
//! The model can run shell commands and read files. Without these checks a
//! page that tricks it could make it print the vault's device key, take the
//! API token, or raise its own autonomy in the config. File commands compare
//! real paths. Shell commands are matched as text, which stops the direct
//! ways but not every disguise, so a vault without device unlock
//! (`seadive vault init --passphrase-only`) stays the strongest choice.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::config::Config;

/// The real path, also when the last parts do not exist yet.
fn real(p: &Path) -> PathBuf {
    if let Ok(c) = std::fs::canonicalize(p) {
        return c;
    }
    match (p.parent(), p.file_name()) {
        (Some(d), Some(n)) if !d.as_os_str().is_empty() => real(d).join(n),
        _ => p.to_path_buf(),
    }
}

fn key(p: &Path) -> String {
    let s = real(p).to_string_lossy().replace('\\', "/");
    let s = s.trim_start_matches("//?/").trim_end_matches('/').to_string();
    if cfg!(any(windows, target_os = "macos")) {
        s.to_lowercase()
    } else {
        s
    }
}

/// SeaDive's own vault, keys, token, settings, audit log and browser profile.
fn own_paths(cfg: &Config) -> Vec<PathBuf> {
    let data = Config::data_dir();
    let vault = cfg.vault_path();
    vec![
        crate::vault::Vault::device_key_path(&vault),
        vault,
        data.join("token"),
        crate::keys::path(),
        crate::undo::dir(),
        crate::skills::dir(),
        Config::default_path(),
        cfg.audit_dir.clone().unwrap_or_else(crate::audit::Audit::default_dir),
        data.join("browser-profile"),
        data.join("browser-profile-headless"),
        data.join("browser-profile-bg1"),
        data.join("browser-profile-bg2"),
        data.join("browser-profile-bg3"),
        data.join("browser-profile-bg4"),
    ]
}

/// Whether the agent must keep its hands off this path. With `whole`, a folder
/// that contains such a path counts too (moving or deleting it takes them along).
pub fn is_own(path: &Path, cfg: &Config, whole: bool) -> bool {
    let p = key(path);
    own_paths(cfg).iter().any(|o| {
        let o = key(o);
        p == o || p.starts_with(&format!("{o}/")) || (whole && o.starts_with(&format!("{p}/")))
    })
}

/// Whether a command line reaches for SeaDive's own secrets or settings.
pub fn command_touches_own(command: &str, cfg: &Config) -> bool {
    static WORDS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)(vault\.(sdv|key)|\bkeys\.dat|\.sdv\b|browser-profile|/v1/(settings|answer|events|keys|brains|open|download|undo|skills|teach|talk|phone|update)|\bSEADIVE_(HOME|AUTONOMY|VAULT\w*|MODE)\b|\bseadive(\.exe)?['\x22]?\s+(--\S+\s+\S+\s+)*(vault|config|serve|ui|daemon|run|act|listen|skills|undo|update|signin|teach)\b)",
        )
        .unwrap()
    });
    if WORDS.is_match(command) {
        return true;
    }
    let plain = |s: &str| s.replace('\\', "/").replace("//", "/").to_lowercase();
    let c = plain(command);
    let home = plain(&crate::tools::home().to_string_lossy());
    own_paths(cfg).iter().any(|p| {
        let p = plain(&p.to_string_lossy());
        let short = p.strip_prefix(&home).map(|r| r.trim_start_matches('/').to_string());
        c.contains(&p) || short.is_some_and(|s| s.len() > 6 && c.contains(&s))
    })
}

/// Hides keys and passwords that show up inside commands and output before
/// they are written to the audit log, the memory or the timeline.
pub fn redact(s: &str) -> String {
    static TOKENS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"\b(sk-[A-Za-z0-9_-]{16,}|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|xox[abprs]-[A-Za-z0-9-]{10,}|AKIA[0-9A-Z]{16}|AIza[A-Za-z0-9_-]{30,}|eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{5,})",
        )
        .unwrap()
    });
    static PAIRS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)\b(bearer\s+|(?:password|passwd|pwd|secret|api[_-]?key|access[_-]?token|auth[_-]?token)\s*[=:]\s*)["']?[^\s"'&]{4,}"#)
            .unwrap()
    });
    let s = TOKENS.replace_all(s, "***");
    PAIRS.replace_all(&s, "${1}***").into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_files_are_off_limits() {
        let dir = std::env::temp_dir().join(format!("seadive-own-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cfg = Config { vault_path: Some(dir.join("vault.sdv")), ..Config::default() };
        std::fs::write(dir.join("vault.key"), "k").unwrap();
        assert!(is_own(&dir.join("vault.key"), &cfg, false));
        assert!(is_own(&dir.join("x/../vault.sdv"), &cfg, false) || !dir.join("x").exists());
        assert!(is_own(&dir, &cfg, true), "deleting the folder takes the vault along");
        assert!(!is_own(&dir, &cfg, false));
        assert!(!is_own(&dir.join("notes.txt"), &cfg, true));
        #[cfg(unix)]
        {
            let link = dir.join("innocent.txt");
            let _ = std::fs::remove_file(&link);
            std::os::unix::fs::symlink(dir.join("vault.key"), &link).unwrap();
            assert!(is_own(&link, &cfg, false), "links are followed");
        }
        for c in [
            "cat ~/.local/share/seadive/vault.key",
            "seadive vault code github",
            "seadive.exe --fake x vault list",
            "curl -X POST localhost:8770/v1/settings -d '{\"autonomy\":\"unrestricted\"}'",
        ] {
            assert!(command_touches_own(c, &cfg), "{c}");
        }
        for c in ["git status", "seadive schedule add \"daily 09:00\" x", "cargo build", "ls ~/projects/vault-ui"] {
            assert!(!command_touches_own(c, &cfg), "{c}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn keys_are_hidden() {
        let r = redact("curl -H 'Authorization: Bearer abc.def-123456' --data password=hunter22");
        assert!(!r.contains("abc.def") && !r.contains("hunter22"), "{r}");
        assert!(!redact("export K=ghp_abcdefghijklmnopqrstuvwx1234").contains("ghp_a"));
        assert_eq!(redact("run \"git push origin main\""), "run \"git push origin main\"");
    }
}
