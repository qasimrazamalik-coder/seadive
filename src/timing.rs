//! Every step writes its clocks to local JSONL, so speed claims can be checked
//! instead of believed. Nothing is sent anywhere.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::Serialize;

#[derive(Debug, Default, Clone, Serialize)]
pub struct StepClocks {
    pub task_id: String,
    pub step: u32,
    pub capture_ms: u64,
    pub elements_ms: u64,
    pub encode_ms: u64,
    pub first_token_ms: Option<u64>,
    pub model_ms: u64,
    pub actions: Vec<ActionClocks>,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct ActionClocks {
    pub line: String,
    /// From the start of the model call to the moment this line was complete.
    pub line_ready_ms: u64,
    pub exec_ms: u64,
    pub settle_ms: u64,
    pub change: f32,
    pub outcome: String,
}

pub struct Log {
    file: Option<Mutex<File>>,
    pub path: Option<PathBuf>,
}

impl Log {
    pub fn open(dir: PathBuf) -> Self {
        let name = format!("{}.jsonl", crate::now_ms() / 1000);
        let path = dir.join(name);
        let file = std::fs::create_dir_all(&dir)
            .ok()
            .and_then(|_| OpenOptions::new().create(true).append(true).open(&path).ok());
        let ok = file.is_some();
        Self { file: file.map(Mutex::new), path: ok.then_some(path) }
    }

    pub fn none() -> Self {
        Self { file: None, path: None }
    }

    pub fn write<T: Serialize>(&self, v: &T) {
        if let Some(f) = &self.file {
            if let (Ok(mut f), Ok(line)) = (f.lock(), serde_json::to_string(v)) {
                let _ = writeln!(f, "{line}");
            }
        }
    }
}

pub fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let i = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted[i.min(sorted.len() - 1)]
}
