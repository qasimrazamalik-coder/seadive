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
/// All copies together, and how much space on the disk is never touched.
const MAX_ALL: u64 = 500 * 1024 * 1024;
const LEAVE_FREE: u64 = 2 * 1024 * 1024 * 1024;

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

/// The copies can be private files, so only you may look inside.
fn private(d: &Path) -> Result<()> {
    std::fs::create_dir_all(d)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir(), std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn store(task: &str, list: &[Change]) -> Result<()> {
    let j = journal(task);
    private(j.parent().unwrap())?;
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
    if m.file_type().is_symlink() {
        #[cfg(unix)]
        std::os::unix::fs::symlink(std::fs::read_link(from)?, to)?;
        #[cfg(not(unix))]
        bail!("a link cannot be kept");
    } else if m.is_dir() {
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
    let n = size(path);
    if n > MAX_COPY {
        return Ok(None);
    }
    let d = dir().join(safe(task)).join("files");
    private(&d)?;
    if size(&dir().join(safe(task))) + n > MAX_ALL {
        return Ok(None); // it could never fit, so nothing else has to go
    }
    // Room for this copy: the oldest tasks go first, never this one.
    for (_, t) in tasks().into_iter().rev().filter(|t| t.1 != safe(task)) {
        if size(&dir()) + n <= MAX_ALL {
            break;
        }
        let _ = std::fs::remove_dir_all(dir().join(t));
    }
    if size(&dir()) + n > MAX_ALL || crate::tools::free_space(&d).is_some_and(|f| f < n + LEAVE_FREE.min(n * 20)) {
        return Ok(None);
    }
    let to = d.join(uuid::Uuid::new_v4().simple().to_string());
    if let Err(e) = copy(path, &to) {
        let _ = if to.is_dir() { std::fs::remove_dir_all(&to) } else { std::fs::remove_file(&to) };
        return Err(e);
    }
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
    // Writing goes through a link, so the file behind it is the one to keep.
    let path = &std::fs::canonicalize(path).unwrap_or_else(|_| path.into());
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

/// The action did not happen: its copy is not needed.
pub fn forget(c: Change) {
    if let Change::Write { backup: Some(b), .. } | Change::Delete { backup: b, .. } = c {
        let _ = if b.is_dir() { std::fs::remove_dir_all(&b) } else { std::fs::remove_file(&b) };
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
            // Copies of a task that never got to its list count too, so they go one day.
            let m = std::fs::metadata(e.path().join("changes.json")).or_else(|_| e.metadata()).ok()?;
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

/// What the last tasks changed, newest first, in words: for the timeline.
pub fn timeline() -> Vec<serde_json::Value> {
    use serde_json::json;
    tasks()
        .into_iter()
        .take(30)
        .map(|(t, id)| {
            let when: chrono::DateTime<chrono::Local> = t.into();
            let l: Vec<_> = load(&id)
                .iter()
                .enumerate()
                .rev()
                .map(|(n, c)| {
                    let (what, path) = match c {
                        Change::Write { path, backup: Some(_), .. } => ("changed", path.display().to_string()),
                        Change::Write { path, .. } => ("made", path.display().to_string()),
                        Change::Move { to, .. } => ("moved", to.display().to_string()),
                        Change::Mkdir { path } => ("folder", path.display().to_string()),
                        Change::Delete { path, .. } => ("deleted", path.display().to_string()),
                        Change::Lost { what } => ("lost", what.clone()),
                    };
                    json!({"n": n, "what": what, "path": path})
                })
                .collect();
            json!({"id": id, "when": when.format("%Y-%m-%d %H:%M").to_string(), "changes": l})
        })
        .collect()
}

/// Puts back one change of a task. A newer change to the same file has to go first.
pub fn undo_one(task: &str, n: usize) -> Result<String> {
    let _one = LOCK.lock().unwrap();
    let mut list = load(task);
    let c = list.get(n).cloned().context("that change is not there any more")?;
    let paths = |c: &Change| match c {
        Change::Write { path, .. } | Change::Mkdir { path } | Change::Delete { path, .. } => vec![path.clone()],
        Change::Move { from, to } => vec![from.clone(), to.clone()],
        Change::Lost { .. } => vec![],
    };
    let mine = paths(&c);
    if list[n + 1..].iter().any(|l| paths(l).iter().any(|p| mine.iter().any(|m| p.starts_with(m) || m.starts_with(p))))
    {
        bail!("something newer happened to this one; put that back first");
    }
    let said = put_back(&c)?.map_err(|why| anyhow::anyhow!("{why}"))?;
    list.remove(n);
    if list.is_empty() {
        let _ = std::fs::remove_dir_all(dir().join(safe(task)));
    } else {
        store(task, &list)?;
    }
    Ok(said)
}

/// Puts back what a task changed, newest change first. Files that you changed
/// afterwards are left alone.
pub fn undo(task: &str) -> Result<String> {
    let _one = LOCK.lock().unwrap();
    let list = load(task);
    if list.iter().all(|c| matches!(c, Change::Lost { .. })) {
        bail!("there is nothing to undo");
    }
    let (mut done, mut left, mut again) = (Vec::new(), Vec::new(), Vec::new());
    let place = |c: &Change| match c {
        Change::Write { path, .. } | Change::Mkdir { path } | Change::Delete { path, .. } => Some(path.clone()),
        Change::Move { from, .. } => Some(from.clone()),
        Change::Lost { .. } => None,
    };
    for c in list.iter().rev() {
        // An older change to a file that is stuck waits with it: its copy may be the original.
        if again.iter().any(|a| place(a).is_some() && place(a) == place(c)) {
            again.push(c.clone());
            continue;
        }
        match put_back(c) {
            Ok(Ok(s)) => done.push(s),
            Ok(Err(why)) => left.push(why),
            // A full disk or an open file: the copy stays, and undo can be tried again.
            Err(e) => {
                left.push(format!("{e:#} (press Undo again when that is solved)"));
                again.push(c.clone());
            }
        }
    }
    again.reverse();
    if again.is_empty() {
        let _ = std::fs::remove_dir_all(dir().join(safe(task)));
    } else {
        store(task, &again)?;
    }
    let mut s = format!("put back {} change(s)", done.len());
    if !done.is_empty() {
        s.push_str(&format!(":\n{}", done.join("\n")));
    }
    if !left.is_empty() {
        s.push_str(&format!("\nnot put back:\n{}", left.join("\n")));
    }
    Ok(s)
}

/// Copies next to the target first and swaps then, so a full disk or a crash
/// never leaves half a file.
fn swap_in(backup: &Path, path: &Path) -> Result<()> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let tmp = path.with_file_name(format!(".{name}.seadive-undo"));
    let r = copy(backup, &tmp).and_then(|_| Ok(std::fs::rename(&tmp, path)?));
    if r.is_err() {
        let _ = if tmp.is_dir() { std::fs::remove_dir_all(&tmp) } else { std::fs::remove_file(&tmp) };
    }
    r.with_context(|| format!("could not restore {}", path.display()))
}

/// The inner error is a decision (this stays as it is); the outer one is a
/// failure that may go away.
fn put_back(c: &Change) -> Result<std::result::Result<String, String>> {
    Ok(match c {
        Change::Write { path, backup, wrote } => {
            if path.exists() && print_of(path) != *wrote {
                return Ok(Err(format!("{} was changed after the task, so it stays", path.display())));
            }
            match backup {
                Some(b) => {
                    swap_in(b, path)?;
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
            if !to.exists() {
                return Ok(Err(format!("{} is not there any more", to.display())));
            }
            if from.exists() {
                return Ok(Err(format!("{} exists again, so {} stays where it is", from.display(), to.display())));
            }
            if let Some(d) = from.parent() {
                std::fs::create_dir_all(d)?;
            }
            crate::tools::move_path(to, from).with_context(|| format!("could not move {} back", to.display()))?;
            Ok(format!("moved {} back", from.display()))
        }
        // Only an empty folder goes, so nothing you put in it is lost.
        Change::Mkdir { path } => match std::fs::remove_dir(path) {
            Ok(()) => Ok(format!("removed the folder {}", path.display())),
            Err(_) => Err(format!("the folder {} is not empty or is gone", path.display())),
        },
        Change::Delete { path, backup } => {
            if path.exists() {
                return Ok(Err(format!("{} exists again", path.display())));
            }
            if let Some(d) = path.parent() {
                std::fs::create_dir_all(d)?;
            }
            swap_in(backup, path)?;
            Ok(format!("brought back {}", path.display()))
        }
        Change::Lost { what } => Err(what.clone()),
    })
}
