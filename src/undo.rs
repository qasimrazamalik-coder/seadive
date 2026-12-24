//! Undo for file changes. Before SeaDive writes, moves or deletes something, it
//! keeps what was there, per task, so one click puts everything back.
//!
//! It covers SeaDive's own file commands. What a shell command or an app did
//! cannot be undone here, and the result says so.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::config::Config;

/// Bigger files are not copied; they are named in the result instead.
const MAX_COPY: u64 = 200 * 1024 * 1024;
const KEEP_TASKS: usize = 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Change {
    /// `backup` is what was there before; `None` when the file is new.
    Write {
        path: PathBuf,
        backup: Option<PathBuf>,
        wrote: u64,
    },
    Move {
        from: PathBuf,
        to: PathBuf,
    },
    Mkdir {
        path: PathBuf,
    },
    Delete {
        path: PathBuf,
        backup: PathBuf,
    },
    /// Something that cannot be put back.
    Lost {
        what: String,
    },
}

tokio::task_local! {
    /// The task whose changes are being kept.
    pub static TASK: String;
}

static LOCK: Mutex<()> = Mutex::new(());

pub fn dir() -> PathBuf {
    Config::data_dir().join("undo")
}

fn safe(task: &str) -> String {
    let s: String = task.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(40).collect();
    if s.is_empty() {
        "other".into()
    } else {
        s
    }
}

fn journal(task: &str) -> PathBuf {
    dir().join(safe(task)).join("changes.json")
}

fn load(task: &str) -> Vec<Change> {
    std::fs::read(journal(task)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn store(task: &str, list: &[Change]) -> Result<()> {
    let j = journal(task);
    std::fs::create_dir_all(j.parent().unwrap())?;
    let tmp = j.with_extension("new");
    std::fs::write(&tmp, serde_json::to_vec(list)?)?;
    Ok(std::fs::rename(tmp, j)?)
}

fn print_of(p: &Path) -> u64 {
    std::fs::read(p).map(|b| xxhash_rust::xxh3::xxh3_64(&b)).unwrap_or(0)
}

fn size(p: &Path) -> u64 {
    match std::fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| size(&e.path())).sum(),
        Ok(m) => m.len(),
        Err(_) => 0,
    }
}

fn copy(from: &Path, to: &Path) -> Result<()> {
    let m = std::fs::symlink_metadata(from)?;
    if m.is_dir() {
        std::fs::create_dir_all(to)?;
        for e in std::fs::read_dir(from)? {
            let e = e?;
            copy(&e.path(), &to.join(e.file_name()))?;
        }
    } else if m.is_file() {
        std::fs::copy(from, to)?;
    }
    Ok(())
}

/// Keeps a copy of `path` for this task.
fn keep(task: &str, path: &Path) -> Result<Option<PathBuf>> {
    if size(path) > MAX_COPY {
        return Ok(None);
    }
    let d = dir().join(safe(task)).join("files");
    std::fs::create_dir_all(&d)?;
    let to = d.join(uuid::Uuid::new_v4().simple().to_string());
    copy(path, &to)?;
    Ok(Some(to))
}

/// The folders that do not exist yet on the way to `path`, outermost first.
pub fn new_folders(path: &Path) -> Vec<Change> {
    let missing = path.ancestors().take_while(|p| !p.as_os_str().is_empty() && !p.exists());
    let mut v: Vec<Change> = missing.map(|p| Change::Mkdir { path: p.into() }).collect();
    v.reverse();
    v
}

/// What to remember about a change that is about to happen. Pass the result to
/// [`did`] once it worked.
pub fn before_write(task: &str, path: &Path) -> Change {
    if !path.exists() {
        return Change::Write { path: path.into(), backup: None, wrote: 0 };
    }
    match keep(task, path) {
        Ok(Some(b)) => Change::Write { path: path.into(), backup: Some(b), wrote: 0 },
        _ => Change::Lost { what: format!("the old version of {}", path.display()) },
    }
}

pub fn before_delete(task: &str, path: &Path) -> Change {
    match keep(task, path) {
        Ok(Some(backup)) => Change::Delete { path: path.into(), backup },
        _ => Change::Lost { what: format!("{} (look in the Recycle Bin or Trash)", path.display()) },
    }
}

pub fn did(task: &str, mut c: Change) {
    let _one = LOCK.lock().unwrap();
    if let Change::Write { path, wrote, .. } = &mut c {
        *wrote = print_of(path);
    }
    let mut l = load(task);
    // The same "cannot undo a command" note once is enough.
    if matches!(&c, Change::Lost { what } if l.iter().any(|x| matches!(x, Change::Lost { what: w } if w == what))) {
        return;
    }
    l.push(c);
    if let Err(e) = store(task, &l) {
        tracing::warn!("undo: {e}");
    }
    trim();
}

fn tasks() -> Vec<(std::time::SystemTime, String)> {
    let mut v: Vec<_> = std::fs::read_dir(dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let m = std::fs::metadata(e.path().join("changes.json")).ok()?;
            Some((m.modified().ok()?, e.file_name().to_string_lossy().into_owned()))
        })
        .collect();
    v.sort_by(|a, b| b.cmp(a));
    v
}

fn trim() {
    for (_, t) in tasks().into_iter().skip(KEEP_TASKS) {
        let _ = std::fs::remove_dir_all(dir().join(t));
    }
}

/// How many changes of a task can be put back.
pub fn count(task: &str) -> usize {
    load(task).iter().filter(|c| !matches!(c, Change::Lost { .. })).count()
}

/// The newest task with something to undo.
pub fn latest() -> Option<String> {
    tasks().into_iter().map(|t| t.1).find(|t| count(t) > 0)
}

/// Puts back what a task changed, newest change first. Files that you changed
/// afterwards are left alone.
pub fn undo(task: &str) -> Result<String> {
    let _one = LOCK.lock().unwrap();
    let list = load(task);
    if list.iter().all(|c| matches!(c, Change::Lost { .. })) {
        bail!("there is nothing to undo");
    }
    let (mut done, mut left) = (Vec::new(), Vec::new());
    for c in list.iter().rev() {
        match put_back(c) {
            Ok(s) => done.push(s),
            Err(e) => left.push(format!("{e:#}")),
        }
    }
    let _ = std::fs::remove_dir_all(dir().join(safe(task)));
    let mut s = format!("put back {} change(s)", done.len());
    if !done.is_empty() {
        s.push_str(&format!(":\n{}", done.join("\n")));
    }
    if !left.is_empty() {
        s.push_str(&format!("\nnot put back:\n{}", left.join("\n")));
    }
    Ok(s)
}

fn put_back(c: &Change) -> Result<String> {
    match c {
        Change::Write { path, backup, wrote } => {
            if path.exists() && print_of(path) != *wrote {
                bail!("{} was changed after the task, so it stays", path.display());
            }
            match backup {
                Some(b) => {
                    std::fs::copy(b, path).with_context(|| format!("restoring {}", path.display()))?;
                    Ok(format!("restored {}", path.display()))
                }
                None => {
                    if path.exists() {
                        crate::tools::trash(path)?;
                    }
                    Ok(format!("removed the new file {}", path.display()))
                }
            }
        }
        Change::Move { from, to } => {
            if from.exists() {
                bail!("{} exists again, so {} stays where it is", from.display(), to.display());
            }
            std::fs::rename(to, from).with_context(|| format!("moving {} back", to.display()))?;
            Ok(format!("moved {} back", from.display()))
        }
        Change::Mkdir { path } => {
            // Only an empty folder goes, so nothing you put in it is lost.
            std::fs::remove_dir(path).with_context(|| format!("{} is not empty or is gone", path.display()))?;
            Ok(format!("removed the folder {}", path.display()))
        }
        Change::Delete { path, backup } => {
            if path.exists() {
                bail!("{} exists again", path.display());
            }
            if let Some(d) = path.parent() {
                std::fs::create_dir_all(d)?;
            }
            copy(backup, path)?;
            Ok(format!("brought back {}", path.display()))
        }
        Change::Lost { what } => bail!("{what}"),
    }
}
