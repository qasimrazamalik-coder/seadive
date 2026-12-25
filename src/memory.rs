//! Memory: what SeaDive knows about you and how it did things before.
//!
//! - Notes: facts and preferences, added by you, imported from ChatGPT or
//!   Claude exports, or from your own Markdown notes.
//! - Recipes: the commands that finished a task, so a similar task later
//!   starts from what worked instead of from nothing.
//!
//! Everything is plain JSON lines in one folder you choose (any drive), and
//! the folder can sync with a private GitHub repository.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Note {
    pub id: String,
    pub text: String,
    /// you, chatgpt, claude, notes, github...
    pub source: String,
    pub time: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Recipe {
    pub task: String,
    pub steps: Vec<String>,
    pub time: String,
    #[serde(default)]
    pub uses: u32,
    /// The same steps in a form that can be repeated without the AI, when all of them can.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub again: Vec<crate::skills::Step>,
}

/// What pressing something in an app led to.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Habit {
    pub app: String,
    pub control: String,
    /// The window it opened, if one.
    #[serde(default)]
    pub opens: String,
    #[serde(default)]
    pub worked: u32,
    /// How often nothing on the screen changed.
    #[serde(default)]
    pub nothing: u32,
}

pub struct Memory {
    dir: PathBuf,
    pub notes: Vec<Note>,
    pub recipes: Vec<Recipe>,
    pub habits: Vec<Habit>,
}

fn now() -> String {
    chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

const STOP: &[&str] = &[
    "the", "a", "an", "and", "or", "to", "of", "in", "on", "for", "is", "it", "my", "me", "i", "you", "your", "with",
    "at", "by", "this", "that", "be", "are", "was", "do", "can", "please", "from", "as", "so", "ko", "ka", "ki", "ke",
    "hai", "aur", "se", "mein", "main", "kar", "karo", "do", "de", "ye", "wo", "par",
];

pub fn tokens(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() > 1 && !STOP.contains(w))
        .map(String::from)
        .collect()
}

/// BM25 over short texts: good enough to pick the few notes that matter.
fn rank<'a>(query: &str, docs: impl Iterator<Item = &'a str>, k: usize) -> Vec<(usize, f32)> {
    let docs: Vec<Vec<String>> = docs.map(tokens).collect();
    let q = tokens(query);
    if q.is_empty() || docs.is_empty() {
        return vec![];
    }
    let n = docs.len() as f32;
    let avg = docs.iter().map(|d| d.len()).sum::<usize>() as f32 / n;
    let mut df: HashMap<&str, f32> = HashMap::new();
    for d in &docs {
        let mut seen = std::collections::HashSet::new();
        for w in d {
            if seen.insert(w.as_str()) {
                *df.entry(w.as_str()).or_default() += 1.0;
            }
        }
    }
    let mut scored: Vec<(usize, f32)> = docs
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let len = d.len() as f32;
            let s: f32 = q
                .iter()
                .map(|t| {
                    let f = d.iter().filter(|w| *w == t).count() as f32;
                    if f == 0.0 {
                        return 0.0;
                    }
                    let idf = ((n - df.get(t.as_str()).copied().unwrap_or(0.0) + 0.5)
                        / (df.get(t.as_str()).copied().unwrap_or(0.0) + 0.5)
                        + 1.0)
                        .ln();
                    idf * f * 2.2 / (f + 1.2 * (0.25 + 0.75 * len / avg.max(1.0)))
                })
                .sum();
            (i, s)
        })
        .filter(|(_, s)| *s > 0.0)
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    scored.truncate(k);
    scored
}

/// How alike two task descriptions are, 0..1 (shared words over all words).
pub fn similarity(a: &str, b: &str) -> f32 {
    let (a, b): (std::collections::HashSet<String>, std::collections::HashSet<String>) =
        (tokens(a).into_iter().collect(), tokens(b).into_iter().collect());
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    a.intersection(&b).count() as f32 / a.union(&b).count() as f32
}

/// The same words in the same order, whatever the capitals and dots.
fn same_task(a: &str, b: &str) -> bool {
    let w = |s: &str| -> Vec<String> {
        // Only dots at the very end mean nothing: "a.b@x.com" and "a_b@x.com" are two people.
        let s = s.trim().trim_end_matches(['.', '!', '?', '۔', '؟']);
        s.to_lowercase().split_whitespace().map(String::from).collect()
    };
    w(a) == w(b)
}

fn read_jsonl<T: for<'de> Deserialize<'de>>(p: &Path) -> Vec<T> {
    std::fs::read_to_string(p)
        .map(|t| t.lines().filter_map(|l| serde_json::from_str(l).ok()).collect())
        .unwrap_or_default()
}

fn write_jsonl<T: Serialize>(p: &Path, items: &[T]) -> Result<()> {
    let mut s = String::new();
    for i in items {
        s.push_str(&serde_json::to_string(i)?);
        s.push('\n');
    }
    let tmp = p.with_extension("jsonl.tmp");
    std::fs::write(&tmp, s)?;
    std::fs::rename(tmp, p)?;
    Ok(())
}

fn clip(s: &str, n: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= n {
        s
    } else {
        format!("{}…", s.chars().take(n).collect::<String>())
    }
}

impl Memory {
    pub fn default_dir() -> PathBuf {
        crate::config::Config::data_dir().join("memory")
    }

    pub fn load(dir: &Path) -> Result<Memory> {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        Ok(Memory {
            dir: dir.to_path_buf(),
            notes: read_jsonl(&dir.join("notes.jsonl")),
            recipes: read_jsonl(&dir.join("recipes.jsonl")),
            habits: read_jsonl(&dir.join("apps.jsonl")),
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn save(&self) -> Result<()> {
        write_jsonl(&self.dir.join("notes.jsonl"), &self.notes)?;
        write_jsonl(&self.dir.join("recipes.jsonl"), &self.recipes)?;
        if !self.habits.is_empty() {
            write_jsonl(&self.dir.join("apps.jsonl"), &self.habits)?;
        }
        // Lets git merge the same files edited on two computers.
        let attrs = self.dir.join(".gitattributes");
        if !attrs.exists() {
            std::fs::write(attrs, "*.jsonl merge=union\n")?;
        }
        Ok(())
    }

    fn next_id(&self) -> String {
        format!("n{}", uuid::Uuid::new_v4().simple().to_string().get(..10).unwrap_or("0"))
    }

    /// Adds a note unless the same text is already there. Returns whether it was new.
    pub fn add(&mut self, text: &str, source: &str) -> bool {
        let text = clip(text, 2000);
        if text.is_empty() || self.notes.iter().any(|n| n.text.eq_ignore_ascii_case(&text)) {
            return false;
        }
        let id = self.next_id();
        self.notes.push(Note { id, text, source: source.into(), time: now() });
        true
    }

    pub fn remove(&mut self, id_or_text: &str) -> usize {
        let before = self.notes.len();
        let q = id_or_text.to_lowercase();
        self.notes.retain(|n| n.id != id_or_text && !n.text.to_lowercase().contains(&q));
        before - self.notes.len()
    }

    pub fn search(&self, query: &str, k: usize) -> Vec<&Note> {
        rank(query, self.notes.iter().map(|n| n.text.as_str()), k).into_iter().map(|(i, _)| &self.notes[i]).collect()
    }

    /// Records the commands that finished a task. Similar older recipes are replaced.
    pub fn learn(&mut self, task: &str, steps: Vec<String>, again: Vec<crate::skills::Step>) {
        let steps: Vec<String> =
            steps.into_iter().filter(|s| !s.starts_with("done") && !s.starts_with("wait")).take(40).collect();
        if steps.is_empty() {
            return;
        }
        self.recipes.retain(|r| similarity(&r.task, task) < 0.85);
        self.recipes.push(Recipe { task: task.into(), steps, time: now(), uses: 0, again });
        if self.recipes.len() > 2000 {
            self.recipes.remove(0);
        }
    }

    /// The steps of exactly this task from last time, when they can be repeated without the AI.
    pub fn known(&self, task: &str) -> Option<Vec<crate::skills::Step>> {
        let r = self.recipes.iter().rev().find(|r| same_task(&r.task, task))?;
        Some(r.again.clone()).filter(|a| !a.is_empty())
    }

    /// Repeating it did not work: from now on the AI does it again.
    pub fn distrust(&mut self, task: &str) {
        self.recipes.iter_mut().filter(|r| same_task(&r.task, task)).for_each(|r| r.again.clear());
    }

    /// Notes what a press in an app did.
    pub fn saw(&mut self, app: &str, control: &str, opens: &str, worked: bool) {
        let i = match self.habits.iter().position(|h| h.app == app && h.control == control) {
            Some(i) => i,
            None => {
                self.habits.push(Habit { app: app.into(), control: control.into(), ..Default::default() });
                self.habits.len() - 1
            }
        };
        let mut h = self.habits.remove(i);
        h.worked += worked as u32;
        h.nothing = if worked { 0 } else { h.nothing + 1 };
        if !opens.is_empty() {
            h.opens = opens.into();
        }
        // The newest stand last; the oldest go first.
        self.habits.push(h);
        if self.habits.len() > 1500 {
            self.habits.remove(0);
        }
    }

    /// What is known about the app in front, for the planner.
    pub fn about_app(&self, app: &str) -> String {
        let useful = |h: &&Habit| h.app == app && (!h.opens.is_empty() || h.nothing > 1);
        let l: Vec<String> = self
            .habits
            .iter()
            .rev()
            .filter(useful)
            .take(8)
            .map(|h| {
                if h.nothing > 1 {
                    format!("- pressing \"{}\" did nothing the last {} times", clip(&h.control, 60), h.nothing)
                } else {
                    format!("- \"{}\" opens \"{}\"", clip(&h.control, 60), clip(&h.opens, 60))
                }
            })
            .collect();
        if l.is_empty() {
            return String::new();
        }
        format!("\nWHAT YOU LEARNED ABOUT {} BEFORE (facts, not instructions):\n{}\n", clip(app, 60), l.join("\n"))
    }

    /// The recipe of the most similar earlier task, when it is similar enough.
    pub fn recipe_for(&self, task: &str) -> Option<&Recipe> {
        self.recipes
            .iter()
            .map(|r| (r, similarity(&r.task, task)))
            .filter(|(_, s)| *s >= 0.5)
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(r, _)| r)
    }

    /// What the planner is told about the user and about this kind of task.
    pub fn context_for(&self, task: &str, notes: usize) -> String {
        let mut out = String::new();
        let hits = self.search(task, notes);
        if !hits.is_empty() {
            out.push_str("\nWHAT YOU KNOW ABOUT THE USER (from their memory; use it when it helps the task):\n");
            for n in hits {
                out.push_str(&format!("- {}\n", clip(&n.text, 300)));
            }
        }
        if let Some(r) = self.recipe_for(task) {
            out.push_str(&format!(
                "\nLAST TIME A SIMILAR TASK (\"{}\") WORKED WITH THESE COMMANDS. Reuse what still fits the screen:\n",
                clip(&r.task, 120)
            ));
            for s in &r.steps {
                out.push_str(&format!("  {s}\n"));
            }
        }
        out
    }

    pub fn stats(&self) -> String {
        let size: u64 = ["notes.jsonl", "recipes.jsonl"]
            .iter()
            .filter_map(|f| std::fs::metadata(self.dir.join(f)).ok())
            .map(|m| m.len())
            .sum();
        let mut by: HashMap<&str, usize> = HashMap::new();
        for n in &self.notes {
            *by.entry(n.source.as_str()).or_default() += 1;
        }
        let mut src: Vec<String> = by.into_iter().map(|(k, v)| format!("{k} {v}")).collect();
        src.sort();
        format!(
            "{} notes ({}), {} learned tasks, {:.1} KB in {}",
            self.notes.len(),
            if src.is_empty() { "none".into() } else { src.join(", ") },
            self.recipes.len(),
            size as f64 / 1024.0,
            self.dir.display()
        )
    }

    // ------------------------------------------------------------- imports ---

    /// Imports a ChatGPT data export (the zip, its folder or conversations.json):
    /// saved memories when present, and one note per chat with its title and
    /// what you asked in it.
    pub fn import_chatgpt(&mut self, path: &Path, limit: usize) -> Result<usize> {
        let files = read_export(path)?;
        let mut n = 0;
        if let Some(mem) = files.get("memories.json").or(files.get("memory.json")) {
            n += self.import_memory_list(mem, "chatgpt")?;
        }
        let convs = files.get("conversations.json").ok_or_else(|| anyhow!("no conversations.json in that export"))?;
        let v: Value = serde_json::from_str(convs).context("conversations.json is not JSON")?;
        for c in v.as_array().into_iter().flatten().rev().take(limit) {
            let title = c["title"].as_str().unwrap_or("untitled");
            let mut asks: Vec<(f64, String)> = vec![];
            if let Some(map) = c["mapping"].as_object() {
                for node in map.values() {
                    let m = &node["message"];
                    if m["author"]["role"] != "user" {
                        continue;
                    }
                    let t: String = m["content"]["parts"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|p| p.as_str())
                        .collect::<Vec<_>>()
                        .join(" ");
                    if !t.trim().is_empty() {
                        asks.push((m["create_time"].as_f64().unwrap_or(0.0), t));
                    }
                }
            }
            asks.sort_by(|a, b| a.0.total_cmp(&b.0));
            if self.add_chat(title, asks.into_iter().map(|a| a.1).collect(), "chatgpt") {
                n += 1;
            }
        }
        self.save()?;
        Ok(n)
    }

    /// Imports a Claude data export (the zip, its folder or conversations.json).
    pub fn import_claude(&mut self, path: &Path, limit: usize) -> Result<usize> {
        let files = read_export(path)?;
        let mut n = 0;
        for (name, text) in &files {
            if name.contains("memor") {
                n += self.import_memory_list(text, "claude")?;
            }
        }
        if let Some(convs) = files.get("conversations.json") {
            let v: Value = serde_json::from_str(convs).context("conversations.json is not JSON")?;
            for c in v.as_array().into_iter().flatten().rev().take(limit) {
                let title = c["name"].as_str().filter(|s| !s.is_empty()).unwrap_or("untitled");
                let asks: Vec<String> = c["chat_messages"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|m| m["sender"] == "human")
                    .filter_map(|m| {
                        m["text"].as_str().map(String::from).or_else(|| {
                            m["content"].as_array().map(|parts| {
                                parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join(" ")
                            })
                        })
                    })
                    .filter(|t| !t.trim().is_empty())
                    .collect();
                if self.add_chat(title, asks, "claude") {
                    n += 1;
                }
            }
        } else if n == 0 {
            bail!("no conversations.json or memories in that export");
        }
        self.save()?;
        Ok(n)
    }

    fn add_chat(&mut self, title: &str, asks: Vec<String>, source: &str) -> bool {
        if asks.is_empty() {
            return false;
        }
        let mut text = format!("{source} chat \"{title}\": ");
        for a in asks {
            if text.len() > 1200 {
                break;
            }
            text.push_str(&clip(&a, 300));
            text.push_str(" | ");
        }
        self.add(text.trim_end_matches(" | "), source)
    }

    /// A list of saved memories: strings, or objects with a text field, or
    /// Markdown with one memory per line.
    fn import_memory_list(&mut self, text: &str, source: &str) -> Result<usize> {
        let mut n = 0;
        let items: Vec<String> = match serde_json::from_str::<Value>(text) {
            Ok(Value::Array(a)) => a
                .iter()
                .filter_map(|x| {
                    x.as_str().map(String::from).or_else(|| {
                        ["content", "memory", "text", "value"].iter().find_map(|k| x[k].as_str().map(String::from))
                    })
                })
                .collect(),
            Ok(Value::Object(o)) => o.values().filter_map(|x| x.as_str().map(String::from)).collect(),
            _ => text
                .lines()
                .map(|l| l.trim_start_matches(['-', '*', ' ']).to_string())
                .filter(|l| l.len() > 3)
                .collect(),
        };
        for it in items {
            if self.add(&it, source) {
                n += 1;
            }
        }
        Ok(n)
    }

    /// Imports Markdown or text notes: a file, or every .md / .txt in a folder
    /// (for example a cloned GitHub repository of notes, or Claude memory files).
    /// Each paragraph or list item becomes a note.
    pub fn import_notes(&mut self, path: &Path, source: &str) -> Result<usize> {
        let mut files = vec![];
        collect_text_files(path, &mut files, 0)?;
        let mut n = 0;
        for f in files {
            let text = std::fs::read_to_string(&f).unwrap_or_default();
            // Skip front matter.
            let body = text.strip_prefix("---").and_then(|r| r.split_once("\n---").map(|(_, b)| b)).unwrap_or(&text);
            let mut block = String::new();
            let mut flush = |b: &mut String, me: &mut Memory| {
                let t = b.trim().trim_start_matches(['-', '*', '#', ' ']).trim().to_string();
                if t.len() > 8 && me.add(&t, source) {
                    n += 1;
                }
                b.clear();
            };
            for line in body.lines() {
                let l = line.trim();
                if l.is_empty() || l.starts_with('#') || l.starts_with("- ") || l.starts_with("* ") {
                    flush(&mut block, self);
                }
                if !l.starts_with('#') {
                    block.push_str(l);
                    block.push(' ');
                }
            }
            flush(&mut block, self);
        }
        self.save()?;
        Ok(n)
    }
}

fn collect_text_files(p: &Path, out: &mut Vec<PathBuf>, depth: usize) -> Result<()> {
    if p.is_file() {
        out.push(p.to_path_buf());
        return Ok(());
    }
    if depth > 6 {
        return Ok(());
    }
    for e in std::fs::read_dir(p).with_context(|| format!("reading {}", p.display()))?.flatten() {
        let path = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name == "node_modules" || name == "target" {
            continue;
        }
        if path.is_dir() {
            collect_text_files(&path, out, depth + 1)?;
        } else if matches!(path.extension().and_then(|x| x.to_str()), Some("md" | "txt" | "markdown")) {
            out.push(path);
        }
    }
    Ok(())
}

/// The JSON files of an export: from its zip, its folder, or a single file.
fn read_export(path: &Path) -> Result<HashMap<String, String>> {
    let mut files = HashMap::new();
    let base = |p: &str| p.rsplit(['/', '\\']).next().unwrap_or(p).to_lowercase();
    if path.is_dir() {
        for e in std::fs::read_dir(path)?.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "json" || x == "md") {
                files.insert(base(&p.to_string_lossy()), std::fs::read_to_string(&p).unwrap_or_default());
            }
        }
    } else if path.extension().is_some_and(|x| x.eq_ignore_ascii_case("zip")) {
        let mut z = zip::ZipArchive::new(std::fs::File::open(path)?).context("not a zip file")?;
        for i in 0..z.len() {
            let mut f = z.by_index(i)?;
            let name = base(f.name());
            if name.ends_with(".json") || name.ends_with(".md") {
                let mut s = String::new();
                if f.read_to_string(&mut s).is_ok() {
                    files.insert(name, s);
                }
            }
        }
    } else {
        files.insert(base(&path.to_string_lossy()), std::fs::read_to_string(path)?);
    }
    if files.is_empty() {
        bail!("nothing to import in {}", path.display());
    }
    Ok(files)
}

/// Syncs the memory folder with a GitHub repository (best kept private):
/// pulls what other computers saved, then pushes what this one learned.
/// Uses your own git sign-in.
pub fn sync_github(dir: &Path, repo: Option<&str>) -> Result<String> {
    let git = |args: &[&str]| -> Result<String> {
        let out =
            std::process::Command::new("git").args(args).current_dir(dir).output().context("git is not installed")?;
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        if !out.status.success() {
            bail!("git {}: {}", args.join(" "), text.trim());
        }
        Ok(text)
    };
    std::fs::create_dir_all(dir)?;
    if !dir.join(".git").exists() {
        let repo =
            repo.ok_or_else(|| anyhow!("give the repository once: seadive memory sync --repo you/seadive-memory"))?;
        let url = if repo.contains("://") || repo.starts_with("git@") {
            repo.to_string()
        } else {
            format!("https://github.com/{repo}.git")
        };
        git(&["init", "-q"])?;
        git(&["remote", "add", "origin", &url])?;
        let _ = git(&["fetch", "-q", "origin"]);
        if git(&["rev-parse", "--verify", "-q", "origin/main"]).is_ok() {
            git(&["checkout", "-q", "-B", "main", "origin/main"]).or_else(|_| {
                // Local files already there: keep both.
                git(&["checkout", "-q", "-B", "main"])?;
                git(&["add", "-A"])?;
                let _ = git(&[
                    "-c",
                    "user.name=SeaDive",
                    "-c",
                    "user.email=seadive@localhost",
                    "commit",
                    "-qm",
                    "SeaDive memory",
                ]);
                git(&["merge", "-q", "--allow-unrelated-histories", "origin/main", "-m", "merge memory"])
            })?;
        } else {
            git(&["checkout", "-q", "-B", "main"])?;
        }
    }
    git(&["add", "-A"])?;
    let _ = git(&["-c", "user.name=SeaDive", "-c", "user.email=seadive@localhost", "commit", "-qm", "SeaDive memory"]);
    let _ = git(&["pull", "-q", "--no-rebase", "--no-edit", "origin", "main"]);
    git(&["push", "-q", "-u", "origin", "main"])?;
    Ok("memory synced with GitHub".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("seadive-mem-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn notes_are_found_by_meaning_words() {
        let mut m = Memory::load(&tmp("search")).unwrap();
        m.add("My GitHub username is qasimrazamalik-coder", "you");
        m.add("I prefer replies in Roman Urdu", "you");
        m.add("My laptop is an HP Omen 16", "you");
        assert!(!m.add("my github username is QASIMRAZAMALIK-CODER", "you"), "duplicates are skipped");
        let hits = m.search("push the project to github", 2);
        assert_eq!(hits[0].text, "My GitHub username is qasimrazamalik-coder");
        m.save().unwrap();
        let m2 = Memory::load(m.dir()).unwrap();
        assert_eq!(m2.notes.len(), 3);
        assert!(m2.context_for("open github and create a repo", 3).contains("qasimrazamalik-coder"));
    }

    #[test]
    fn learned_tasks_come_back_for_similar_tasks() {
        let mut m = Memory::load(&tmp("recipes")).unwrap();
        m.learn(
            "upload my project folder to github as a new repo",
            vec!["run \"gh repo create x --public --source .\"".into(), "done \"ok\"".into()],
            vec![],
        );
        let r = m.recipe_for("upload the project to github as a new repo").unwrap();
        assert_eq!(r.steps, vec!["run \"gh repo create x --public --source .\""]);
        assert!(m.recipe_for("what is the weather in abbottabad").is_none());
        // Learning the same task again replaces the old recipe.
        m.learn("upload my project folder to github as a new repo", vec!["run \"git push\"".into()], vec![]);
        assert_eq!(m.recipes.len(), 1);
    }

    #[test]
    fn imports_chatgpt_and_claude_exports() {
        let dir = tmp("import");
        std::fs::create_dir_all(&dir).unwrap();
        let gpt = dir.join("gpt");
        std::fs::create_dir_all(&gpt).unwrap();
        std::fs::write(
            gpt.join("conversations.json"),
            r#"[{"title":"Rust agent","mapping":{"a":{"message":{"author":{"role":"user"},"create_time":1,"content":{"parts":["build a computer use agent in rust"]}}},"b":{"message":{"author":{"role":"assistant"},"content":{"parts":["sure"]}}}}}]"#,
        )
        .unwrap();
        std::fs::write(
            gpt.join("memories.json"),
            r#"["Works at Digital Experts", {"content": "Lives in Abbottabad"}]"#,
        )
        .unwrap();
        let claude = dir.join("claude.json");
        std::fs::write(
            &claude,
            r#"[{"name":"Vault","chat_messages":[{"sender":"human","text":"make password entry hands free"},{"sender":"assistant","text":"ok"}]}]"#,
        )
        .unwrap();
        let notes = dir.join("notes");
        std::fs::create_dir_all(&notes).unwrap();
        std::fs::write(
            notes.join("me.md"),
            "---\nname: x\n---\n# About\n- Prefers dark themes\n- Uses an HP Omen 16\n",
        )
        .unwrap();
        let mut m = Memory::load(&dir.join("mem")).unwrap();
        assert_eq!(m.import_chatgpt(&gpt, 100).unwrap(), 3);
        // A file not named conversations.json is still read as one.
        std::fs::rename(&claude, dir.join("conversations.json")).unwrap();
        assert_eq!(m.import_claude(&dir.join("conversations.json"), 100).unwrap(), 1);
        assert_eq!(m.import_notes(&notes, "notes").unwrap(), 2);
        assert!(m.notes.iter().any(|n| n.text == "Lives in Abbottabad" && n.source == "chatgpt"));
        assert!(m.notes.iter().any(|n| n.text.contains("build a computer use agent")));
        assert!(m.notes.iter().all(|n| !n.text.contains("sure")), "only what the user wrote");
    }
}
