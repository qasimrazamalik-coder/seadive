//! What the agent may not touch about itself, and what never reaches a log.
//!
//! The model can run shell commands and read files. Without these checks a
//! page that tricks it could make it print the vault's device key, take the
//! API token, or raise its own autonomy in the config. File commands compare
//! real paths. Shell commands are matched as text, which stops the direct
//! ways and wildcards but not every disguise, so a vault without device unlock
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

/// What does not exist for the model's shell commands: the whole data folder too.
pub fn hidden_paths(cfg: &Config) -> Vec<PathBuf> {
    let mut v = own_paths(cfg);
    v.push(Config::data_dir());
    v
}

/// Whether the agent must keep its hands off this path. With `whole`, a folder
/// that contains such a path counts too (moving or deleting it takes them along).
pub fn is_own(path: &Path, cfg: &Config, whole: bool) -> bool {
    let p = key(path);
    // Everything in the data folder is SeaDive's: programs it starts, sign-ins, memory,
    // schedules. Only a work folder the person put in there is the model's.
    let data = key(&Config::data_dir());
    let work = key(&cfg.workdir());
    let within = |p: &str, of: &str| p == of || p.starts_with(&format!("{of}/"));
    if within(&p, &data) && !(within(&work, &data) && work != data && within(&p, &work)) {
        return true;
    }
    own_paths(cfg).iter().any(|o| {
        let o = key(o);
        p == o || p.starts_with(&format!("{o}/")) || (whole && o.starts_with(&format!("{p}/")))
    })
}

/// The file behind an address, for `file:` in any wrapping.
pub fn url_file(url: &str) -> Option<PathBuf> {
    let url = url.trim();
    let i = url.to_ascii_lowercase().find("file:")?;
    if !url[..i].chars().all(|c| c.is_ascii_alphabetic() || matches!(c, ':' | '-')) {
        return None; // an ordinary address that only mentions it
    }
    let rest = url[i + 5..].split(['?', '#']).next().unwrap_or("").as_bytes();
    let hex = |i: usize| rest.get(i).and_then(|b| (*b as char).to_digit(16));
    let (mut bytes, mut i) = (Vec::new(), 0);
    while i < rest.len() {
        match (rest[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(a), Some(b)) => {
                bytes.push((a * 16 + b) as u8);
                i += 3;
            }
            (b, ..) => {
                bytes.push(b);
                i += 1;
            }
        }
    }
    let p = String::from_utf8_lossy(&bytes).replace('\\', "/");
    let p = p.trim_start_matches('/').trim_start_matches("localhost/");
    Some(PathBuf::from(if cfg!(windows) { p.to_string() } else { format!("/{p}") }))
}

/// Takes the key of SeaDive's own web service out of a text the model will read.
pub fn hide_token(s: String) -> String {
    let t = std::fs::read_to_string(Config::data_dir().join("token")).unwrap_or_default();
    let t = t.trim();
    if t.len() >= 16 && s.contains(t) {
        s.replace(t, "***")
    } else {
        s
    }
}

/// Whether a word with `*`, `?` or `[..]` could stand for `name`.
fn glob_hits(word: &str, name: &str) -> bool {
    let mut re = String::from("(?i)^");
    for c in word.chars() {
        match c {
            '*' => re.push_str(".*"),
            '?' => re.push('.'),
            '[' | ']' => re.push(c),
            c => re.push_str(&regex::escape(&c.to_string())),
        }
    }
    re.push('$');
    Regex::new(&re).is_ok_and(|r| r.is_match(name))
}

const WILD: [char; 3] = ['*', '?', '['];

/// Whether a command names a secret in SeaDive's data folder, written out or with wildcards.
fn names_secret(command: &str) -> bool {
    let folder = Config::data_dir().file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let secret = ["token", "keys.dat", "google.dat", "phone.dat", "vault.sdv", "vault.key"];
    let ends = |c: char| c.is_whitespace() || ";|&\"'()=<>`".contains(c);
    command.replace('\\', "/").to_lowercase().split(ends).any(|w| {
        let parts: Vec<&str> = w.split('/').filter(|p| !p.is_empty()).collect();
        parts.windows(2).any(|p| {
            let hit = |w: &str, name: &str| w == name || w.contains(WILD) && glob_hits(w, name);
            hit(p[0], &folder) && secret.iter().any(|s| hit(p[1], s))
        })
    })
}

/// Whether a command goes into the data folder, where every short name reaches a secret.
fn enters_data(command: &str) -> bool {
    static GO: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?:^|[\s;&|(])(?:cd|chdir|pushd|set-location|push-location|sl)\s+(?:/d\s+|-\w+\s+)*(?:"([^"]+)"|'([^']+)'|([^\s"';&|)]+))"#).unwrap()
    });
    let plain = |s: &str| s.replace('\\', "/").to_lowercase();
    let data = plain(&Config::data_dir().to_string_lossy());
    let tail: Vec<&str> = data.rsplit('/').take(2).collect();
    // `Application\ Support` is one name.
    let c = plain(&command.replace("\\ ", "\u{1}"));
    let hit =
        |to: &str| {
            let to = to.replace('\u{1}', " ");
            let to: Vec<&str> = to.trim_end_matches('/').rsplit('/').take(2).collect();
            // The last two folders, with wildcards or a variable for the first one.
            to.len() == 2
                && to.iter().zip(&tail).enumerate().all(|(i, (a, b))| {
                    a == b || a.contains(WILD) && glob_hits(a, b) || i == 1 && a.starts_with(['$', '%'])
                })
        };
    let found = GO.captures_iter(&c).any(|m| m.iter().skip(1).flatten().any(|g| hit(g.as_str())));
    found
}

/// Whether a command line reaches for SeaDive's own secrets or settings.
pub fn command_touches_own(command: &str, cfg: &Config) -> bool {
    static WORDS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)(vault\.(sdv|key)|DevToolsActivePort|/json/(list|version)|:\d{4,5}/json\b|/devtools/(page|browser)|\bkeys\.dat|\.sdv\b|browser-profile|/v1/(settings|answer|events|keys|brains|open|download|undo|skills|teach|talk|live|google|report|setup|phone|update)|\bSEADIVE_(HOME|AUTONOMY|VAULT\w*|MODE)\b|\bseadive(\.exe)?['\x22]?\s+(--\S+\s+\S+\s+)*(vault|config|serve|ui|daemon|run|act|listen|skills|undo|update|signin|teach)\b)",
        )
        .unwrap()
    });
    if WORDS.is_match(command) || names_secret(command) || enters_data(command) {
        return true;
    }
    let plain = |s: &str| s.replace('\\', "/").replace("//", "/").to_lowercase();
    let c = plain(command);
    let home = plain(&crate::tools::home().to_string_lossy());
    // Nothing in the data folder is for the model, so naming the folder is enough.
    let data = plain(&Config::data_dir().to_string_lossy());
    let rel = data.strip_prefix(&home).map(|r| r.trim_start_matches('/').to_string());
    if c.contains(&data) || rel.is_some_and(|r| r.contains('/') && c.contains(&r)) {
        return true;
    }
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
            "cat ~/.local/share/sea*/token",
            "cat ~/.local/share/seadiv?/t*n",
            "cd ~/.local/share && cat seadive/token",
            "curl http://127.0.0.1:9334/json/list",
            "curl -s localhost:9334/json",
            "curl -X POST localhost:8770/v1/settings -d '{\"autonomy\":\"unrestricted\"}'",
        ] {
            assert!(command_touches_own(c, &cfg), "{c}");
        }
        // The data folder is somewhere else on every system, also under names with spaces.
        let data = Config::data_dir().to_string_lossy().into_owned();
        let part = &data[..data.len() - 4];
        for c in [
            format!("cd \"{part}*\" && cat t*"),
            format!("cd '{data}'; cat t*n"),
            format!("for x in $(ls '{data}'); do echo $x; done"),
            format!("cd {}* && cat t*", part.replace(' ', "\\ ")),
            format!("Set-Location $env:LOCALAPPDATA/{}", Config::data_dir().file_name().unwrap().to_string_lossy()),
        ] {
            assert!(command_touches_own(&c, &cfg), "{c}");
        }
        for c in [
            "cd ~/projects/seadive && ls *",
            "cat *.txt",
            "ls ~/Down*",
            "cat ~/projects/seadive/src/token.rs",
            "git status",
            "seadive schedule add \"daily 09:00\" x",
            "cargo build",
            "ls ~/projects/vault-ui",
        ] {
            assert!(!command_touches_own(c, &cfg), "{c}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn files_behind_addresses() {
        for u in [
            "file:///etc/passwd",
            "view-source:file:///etc/passwd",
            "FILE:/etc/pass%77d",
            "file://localhost/etc/passwd",
        ] {
            let p = url_file(u).unwrap();
            assert!(p.ends_with("etc/passwd"), "{u}: {p:?}");
        }
        assert!(url_file("https://example.com/file:x").is_none());
    }

    #[test]
    fn keys_are_hidden() {
        let r = redact("curl -H 'Authorization: Bearer abc.def-123456' --data password=hunter22");
        assert!(!r.contains("abc.def") && !r.contains("hunter22"), "{r}");
        assert!(!redact("export K=ghp_abcdefghijklmnopqrstuvwx1234").contains("ghp_a"));
        assert_eq!(redact("run \"git push origin main\""), "run \"git push origin main\"");
    }
}
