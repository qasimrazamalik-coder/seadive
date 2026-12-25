//! API keys pasted in the app, so nobody has to set environment variables.
//!
//! They sit in one file in the data folder: encrypted for your Windows account
//! (DPAPI) on Windows, readable only by you on macOS and Linux. The app can add
//! or remove a key and see whether one is set, never read it back. Keys do not
//! go into the environment, so commands the model runs do not see them.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{LazyLock, RwLock};

use anyhow::{bail, Context, Result};

use crate::config::Config;

/// The names that may be stored, with where a person gets each one.
pub const KNOWN: &[(&str, &str)] = &[
    ("GEMINI_API_KEY", "https://aistudio.google.com/apikey"),
    ("OPENROUTER_API_KEY", "https://openrouter.ai/keys"),
    ("GROQ_API_KEY", "https://console.groq.com/keys"),
    ("ANTHROPIC_API_KEY", "https://platform.claude.com/settings/keys"),
    ("OPENAI_API_KEY", "https://platform.openai.com/api-keys"),
    ("XAI_API_KEY", "https://console.x.ai"),
    ("DASHSCOPE_API_KEY", "https://modelstudio.console.alibabacloud.com"),
];

static KEYS: LazyLock<RwLock<BTreeMap<String, String>>> = LazyLock::new(|| RwLock::new(read().unwrap_or_default()));

pub fn path() -> PathBuf {
    Config::data_dir().join("keys.dat")
}

fn read() -> Result<BTreeMap<String, String>> {
    let raw = std::fs::read(path())?;
    let plain = crate::vault::unprotect(&raw)?;
    Ok(serde_json::from_slice(&plain)?)
}

fn write(m: &BTreeMap<String, String>) -> Result<()> {
    write_private(&path(), &crate::vault::protect(&serde_json::to_vec(m)?)?).context("saving the key")
}

/// A file only you can read, never half written.
pub fn write_private(p: &std::path::Path, data: &[u8]) -> Result<()> {
    std::fs::create_dir_all(Config::data_dir())?;
    let tmp = p.with_extension("new");
    let _ = std::fs::remove_file(&tmp);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    use std::io::Write;
    o.open(&tmp)?.write_all(data)?;
    Ok(std::fs::rename(&tmp, p)?)
}

/// The environment wins, then a key saved in the app.
pub fn get(name: &str) -> Option<String> {
    let env = std::env::var(name).ok().filter(|v| !v.is_empty());
    env.or_else(|| KEYS.read().unwrap().get(name).cloned())
}

/// Saves a key; an empty value removes it.
pub fn set(name: &str, value: &str) -> Result<()> {
    if !KNOWN.iter().any(|k| k.0 == name) {
        bail!("{name} is not a key SeaDive uses");
    }
    let value = value.trim();
    if value.chars().any(|c| c.is_whitespace() || c.is_control()) || value.len() > 400 {
        bail!("that does not look like a key: copy only the key itself");
    }
    let mut m = KEYS.write().unwrap();
    let mut next = m.clone();
    match value {
        "" => next.remove(name),
        v => next.insert(name.into(), v.into()),
    };
    write(&next)?;
    *m = next;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn refuses_what_is_not_a_key() {
        assert!(super::set("PATH", "x").is_err());
        assert!(super::set("GEMINI_API_KEY", "my key is abc").is_err());
    }
}
