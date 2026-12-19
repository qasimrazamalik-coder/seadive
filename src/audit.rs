//! The audit log: every action SeaDive took, as one JSON line, one file a day.
//! Saved values never appear: only the entry's name and where it was typed.
//! Each line carries the hash of the line before it, so an edited or deleted
//! line shows up when you run `seadive audit --verify`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub struct Audit {
    dir: Option<PathBuf>,
    state: Mutex<(String, String)>, // (day, last hash)
}

fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

fn hash(prev: &str, body: &str) -> String {
    let mut h = Sha256::new();
    h.update(prev.as_bytes());
    h.update(body.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn last_hash(file: &Path) -> String {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|t| t.lines().last().map(String::from))
        .and_then(|l| serde_json::from_str::<Value>(&l).ok())
        .and_then(|v| v["hash"].as_str().map(String::from))
        .unwrap_or_default()
}

impl Audit {
    pub fn open(dir: PathBuf) -> Self {
        let day = today();
        let last = last_hash(&dir.join(format!("{day}.jsonl")));
        Self { dir: Some(dir), state: Mutex::new((day, last)) }
    }

    pub fn none() -> Self {
        Self { dir: None, state: Mutex::new((String::new(), String::new())) }
    }

    pub fn default_dir() -> PathBuf {
        crate::config::Config::data_dir().join("audit")
    }

    /// Adds one record. Failures to write never stop the work.
    pub fn record(&self, kind: &str, fields: Value) {
        let Some(dir) = &self.dir else { return };
        let mut st = self.state.lock().unwrap();
        let day = today();
        if st.0 != day {
            st.1 = last_hash(&dir.join(format!("{day}.jsonl")));
            st.0 = day.clone();
        }
        let mut v = json!({
            "time": chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, false),
            "kind": kind,
        });
        if let (Some(o), Value::Object(f)) = (v.as_object_mut(), fields) {
            o.extend(f);
        }
        v["prev"] = json!(st.1);
        let body = v.to_string();
        let h = hash(&st.1, &body);
        v["hash"] = json!(h);
        let _ = std::fs::create_dir_all(dir);
        let path = dir.join(format!("{day}.jsonl"));
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            if writeln!(f, "{v}").is_ok() {
                st.1 = h;
            }
        }
    }
}

/// Reads one day's records.
pub fn read_day(dir: &Path, day: &str) -> Result<Vec<Value>> {
    let text =
        std::fs::read_to_string(dir.join(format!("{day}.jsonl"))).with_context(|| format!("no audit log for {day}"))?;
    Ok(text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect())
}

/// Checks the hash chain of one day. Returns the number of records, or the
/// line where the chain breaks.
pub fn verify_day(dir: &Path, day: &str) -> Result<usize, String> {
    let text = std::fs::read_to_string(dir.join(format!("{day}.jsonl"))).map_err(|e| e.to_string())?;
    let mut prev = String::new();
    let mut n = 0;
    for (i, line) in text.lines().enumerate() {
        let mut v: Value = serde_json::from_str(line).map_err(|_| format!("line {} is not a record", i + 1))?;
        let stored = v["hash"].as_str().unwrap_or("").to_string();
        if v["prev"].as_str() != Some(prev.as_str()) {
            return Err(format!("line {}: a record before it was removed or changed", i + 1));
        }
        v.as_object_mut().unwrap().remove("hash");
        if hash(&prev, &v.to_string()) != stored {
            return Err(format!("line {} was changed", i + 1));
        }
        prev = stored;
        n += 1;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chain_detects_edits() {
        let dir = std::env::temp_dir().join(format!("seadive-audit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let a = Audit::open(dir.clone());
        a.record("action", json!({"line": "click #1", "status": "done"}));
        a.record("action", json!({"line": "type_secret \"github\"", "status": "done", "message": "typed the saved github into github.com"}));
        a.record("vault", json!({"event": "opened", "by": "windows-hello"}));
        let day = today();
        assert_eq!(verify_day(&dir, &day), Ok(3));
        // A new Audit continues the same chain.
        Audit::open(dir.clone()).record("action", json!({"line": "done"}));
        assert_eq!(verify_day(&dir, &day), Ok(4));
        let path = dir.join(format!("{day}.jsonl"));
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, text.replacen("click #1", "click #2", 1)).unwrap();
        assert!(verify_day(&dir, &day).unwrap_err().contains("line 1"));
        let lines: Vec<&str> = text.lines().collect();
        std::fs::write(&path, format!("{}\n{}\n", lines[0], lines[2])).unwrap();
        assert!(verify_day(&dir, &day).is_err());
    }
}
