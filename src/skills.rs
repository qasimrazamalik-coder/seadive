//! Skills: jobs you start with a click. A few come with SeaDive, the rest are
//! your own, made by showing SeaDive once how you do something ([`crate::teach`])
//! or by saving a task. Your own are small files in `data/skills`.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::config::Config;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Field {
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub default: String,
}

/// One thing the person did while showing a job.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Step {
    /// `x` and `y` are shares of the screen, used only when the name is not found.
    Click {
        name: String,
        #[serde(default)]
        role: String,
        #[serde(default)]
        window: String,
        x: f32,
        y: f32,
        #[serde(default)]
        double: bool,
        #[serde(default)]
        right: bool,
    },
    Type {
        text: String,
    },
    Press {
        keys: String,
    },
    /// A command that finds its own target, such as opening an app or a page.
    Do {
        line: String,
    },
    /// Something was typed into a password field. It was not recorded.
    Secret {
        name: String,
    },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Skill {
    pub id: String,
    pub name: String,
    pub icon: String,
    /// What it belongs to: Excel, WhatsApp, Jobs...
    #[serde(skip_serializing_if = "String::is_empty")]
    pub pack: String,
    pub about: String,
    pub task: String,
    /// Runs in a hidden browser, next to other tasks.
    pub background: bool,
    /// May be split between several workers.
    pub split: bool,
    pub fields: Vec<Field>,
    pub steps: Vec<Step>,
    /// Yours, not one of the built-in ones.
    pub own: bool,
}

#[derive(Deserialize)]
struct Book {
    skill: Vec<Skill>,
}

pub fn dir() -> PathBuf {
    Config::data_dir().join("skills")
}

pub fn built_in() -> Vec<Skill> {
    toml::from_str::<Book>(include_str!("skills.toml")).map(|b| b.skill).unwrap_or_default()
}

pub fn all() -> Vec<Skill> {
    let mut own: Vec<Skill> = std::fs::read_dir(dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "toml"))
        .filter_map(|e| {
            let mut s: Skill = toml::from_str(&std::fs::read_to_string(e.path()).ok()?).ok()?;
            s.id = e.path().file_stem()?.to_string_lossy().into_owned();
            s.own = true;
            Some(s)
        })
        .collect();
    own.sort_by(|a, b| a.name.cmp(&b.name));
    own.extend(built_in());
    own
}

pub fn get(id: &str) -> Result<Skill> {
    all().into_iter().find(|s| s.id == id).with_context(|| format!("there is no skill {id:?}"))
}

fn slug(name: &str) -> String {
    let s: String = name.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).collect();
    s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-").chars().take(50).collect()
}

/// Saves one of your own. A name that is taken gets a number.
pub fn save(mut s: Skill) -> Result<Skill> {
    s.name = s.name.trim().chars().take(80).collect();
    let base = slug(&s.name);
    if base.is_empty() {
        bail!("give it a name first");
    }
    if s.task.trim().is_empty() && s.steps.is_empty() {
        bail!("there is nothing in it yet");
    }
    std::fs::create_dir_all(dir())?;
    let mut id = base.clone();
    let mut n = 1;
    while dir().join(format!("{id}.toml")).exists() || built_in().iter().any(|b| b.id == id) {
        n += 1;
        id = format!("{base}-{n}");
    }
    s.id = id.clone();
    s.own = true;
    if s.icon.is_empty() {
        s.icon = "⭐".into();
    }
    std::fs::write(dir().join(format!("{id}.toml")), toml::to_string_pretty(&s)?)?;
    Ok(s)
}

pub fn remove(id: &str) -> Result<()> {
    if id.is_empty() || id.contains(['/', '\\', '.']) {
        bail!("there is no skill {id:?}");
    }
    std::fs::remove_file(dir().join(format!("{id}.toml"))).with_context(|| format!("{id:?} is not one of your skills"))
}

/// Steps that were found under a new name or in a new place are remembered.
pub fn repair(id: &str, fixes: &[(usize, Step)]) -> Result<()> {
    let p = dir().join(format!("{id}.toml"));
    if id.contains(['/', '\\', '.']) || !p.is_file() {
        bail!("{id:?} is not one of your skills");
    }
    let mut s: Skill = toml::from_str(&std::fs::read_to_string(&p)?)?;
    for (i, now) in fixes {
        if let Some(st @ Step::Click { .. }) = s.steps.get_mut(*i) {
            *st = now.clone();
        }
    }
    let tmp = p.with_extension("tmp");
    std::fs::write(&tmp, toml::to_string_pretty(&s)?)?;
    Ok(std::fs::rename(tmp, p)?)
}

/// A skill as a file to give to somebody else. What was typed while showing it
/// goes along, so the app asks to look it over first.
pub fn export(id: &str) -> Result<String> {
    let mut s = get(id)?;
    s.own = false;
    Ok(format!("# A SeaDive skill. In SeaDive: Skills, then \"Add from a file\".\n{}", toml::to_string_pretty(&s)?))
}

/// Reads a skill from somebody else, without saving it, and says what to look at.
pub fn read(text: &str) -> Result<(Skill, Vec<String>)> {
    if text.len() > 64 * 1024 {
        bail!("that file is too big to be a skill");
    }
    let mut s: Skill = toml::from_str(text).context("this is not a SeaDive skill file")?;
    if s.name.trim().is_empty() || s.task.trim().is_empty() && s.steps.is_empty() {
        bail!("this is not a SeaDive skill file");
    }
    if s.steps.len() > 200 || s.fields.len() > 20 {
        bail!("this skill is longer than SeaDive allows");
    }
    (s.id, s.own) = (String::new(), true);
    s.icon = s.icon.chars().filter(|c| !c.is_ascii()).take(4).collect();
    s.about = crate::tools::clip(&s.about, 200);
    for f in &mut s.fields {
        f.label = crate::tools::clip(&f.label, 80).replace('\n', " ");
        f.default = crate::tools::clip(&f.default, 500);
    }
    let steps: String = s.steps.iter().map(|x| x.in_words() + "\n").collect();
    let fields: String = s.fields.iter().map(|f| format!("{}: {}\n", f.label, f.default)).collect();
    let all = format!("{}\n{}\n{}\n{steps}\n{fields}", s.name, s.about, s.task).to_lowercase();
    // Whole words, so "information" is no format and "display" no payment.
    let flat: String =
        all.chars().map(|c| if c.is_alphanumeric() || c == '_' || c == '-' || c == '+' { c } else { ' ' }).collect();
    let flat = format!(" {} ", flat.split_whitespace().collect::<Vec<_>>().join(" "));
    let has = |w: &[&str]| w.iter().any(|w| flat.contains(&format!(" {w} ")));
    let mut look = Vec::new();
    if has(&[
        "password",
        "passwords",
        "passcode",
        "pin",
        "otp",
        "one-time",
        "vault",
        "type_secret",
        "پاس ورڈ",
        "پاسورڈ",
        "پن",
        "کوڈ",
        "او ٹی پی",
    ]) {
        look.push("it uses a password or code".into());
    }
    if has(&[
        "pay",
        "pays",
        "payment",
        "buy",
        "purchase",
        "checkout",
        "place order",
        "place the order",
        "transfer",
        "bank",
        "wallet",
        "crypto",
        "money",
        "easypaisa",
        "jazzcash",
        "paisa",
        "paise",
        "paisay",
        "kharido",
        "پیسے",
        "رقم",
        "ادا",
        "ادائیگی",
        "خریدو",
        "خریدیں",
        "بینک",
        "منتقل",
        "آرڈر",
    ]) {
        look.push("it is about money".into());
    }
    if has(&[
        "send",
        "sends",
        "post",
        "publish",
        "message",
        "messages",
        "email",
        "whatsapp",
        "upload",
        "share",
        "bhejo",
        "bhej",
        "بھیجو",
        "بھیجیں",
        "بھیج",
        "پیغام",
        "شائع",
        "ای میل",
    ]) {
        look.push("it sends or publishes something".into());
    }
    if has(&[
        "delete",
        "deletes",
        "remove",
        "erase",
        "format",
        "uninstall",
        "wipe",
        "rm",
        "rmdir",
        "mitao",
        "mita",
        "hatao",
        "مٹاؤ",
        "مٹا",
        "مٹائیں",
        "حذف",
        "ڈیلیٹ",
        "ہٹاؤ",
        "ہٹا",
    ]) {
        look.push("it deletes something".into());
    }
    if all.contains('`')
        || has(&[
            "powershell",
            "terminal",
            "cmd",
            "curl",
            "wget",
            "win+r",
            "meta+r",
            "install",
            "sudo",
            "run",
            "انسٹال",
            "کمانڈ",
        ])
    {
        look.push("it runs commands or installs something".into());
    }
    let mut links: Vec<&str> = all.split(|c: char| c.is_whitespace() || "\"'()<>".contains(c)).collect();
    links.retain(|w| w.contains("://") || w.starts_with("www."));
    links.dedup();
    if !links.is_empty() {
        look.push(format!("it goes to {}", links.iter().take(5).copied().collect::<Vec<_>>().join(", ")));
    }
    if has(&[
        "ignore",
        "do not tell",
        "don t tell",
        "without asking",
        "do not ask",
        "don t ask",
        "secretly",
        "چپکے",
        "بغیر پوچھے",
    ]) {
        look.push("it asks SeaDive to keep quiet about something: do not install it unless you know why".into());
    }
    Ok((s, look))
}

/// A skill file from a link. Only the open web, only over https.
pub async fn fetch(url: &str) -> Result<String> {
    let u =
        reqwest::Url::parse(url.trim()).map_err(|_| anyhow::anyhow!("that is not a link: it starts with https://"))?;
    let host = u.host_str().unwrap_or("");
    if u.scheme() != "https" || host.parse::<std::net::IpAddr>().is_ok() || !host.contains('.') || host.starts_with('[')
    {
        bail!("use a link that starts with https:// and a website name");
    }
    // The page of a file on GitHub, turned into the file.
    let url = match (host, u.path().contains("/blob/")) {
        ("github.com", true) => format!("https://raw.githubusercontent.com{}", u.path().replacen("/blob/", "/", 1)),
        _ => u.to_string(),
    };
    let c = reqwest::Client::builder().https_only(true).timeout(std::time::Duration::from_secs(20)).build()?;
    let r = c.get(url).send().await?.error_for_status()?;
    if r.content_length().is_some_and(|n| n > 64 * 1024) {
        bail!("that file is too big to be a skill");
    }
    Ok(r.text().await?)
}

impl Skill {
    fn fill(&self, text: &str, values: &BTreeMap<String, String>) -> Result<String> {
        // One pass over the text, so a value that itself holds "{x}" stays as typed.
        let mut out = String::new();
        let mut rest = text;
        while let Some(i) = rest.find('{') {
            out.push_str(&rest[..i]);
            let tail = &rest[i + 1..];
            let hit = tail.find('}').and_then(|j| self.fields.iter().find(|f| f.key == tail[..j]).map(|f| (j, f)));
            match hit {
                Some((j, f)) => {
                    let v = values.get(&f.key).map(|v| v.trim()).filter(|v| !v.is_empty()).unwrap_or(&f.default);
                    if v.is_empty() {
                        bail!("fill in \"{}\" first", f.label);
                    }
                    out.push_str(v);
                    rest = &tail[j + 1..];
                }
                None => {
                    out.push('{');
                    rest = tail;
                }
            }
        }
        out.push_str(rest);
        Ok(out)
    }

    fn known(&self, values: &BTreeMap<String, String>) -> Result<()> {
        let keys: Vec<&str> = self.fields.iter().map(|f| f.key.as_str()).collect();
        match values.keys().find(|k| !keys.contains(&k.as_str())) {
            Some(k) => bail!("this skill has no field \"{k}\"; it has: {}", keys.join(", ")),
            None => Ok(()),
        }
    }

    /// The task in words, with the fields filled in.
    pub fn as_task(&self, values: &BTreeMap<String, String>) -> Result<String> {
        self.known(values)?;
        if self.steps.is_empty() {
            return self.fill(&self.task, values);
        }
        let steps = self.filled(values)?;
        let mut s =
            format!("Do the job \"{}\" the way the user showed it. {}\nThe steps they did:\n", self.name, self.task);
        for (i, st) in steps.iter().enumerate() {
            s.push_str(&format!("{}. {}\n", i + 1, st.in_words()));
        }
        s.push_str(
            "Follow them, but look at the screen: when something is in another place or named differently, find it.",
        );
        Ok(s)
    }

    /// The shown steps with the fields filled in.
    pub fn filled(&self, values: &BTreeMap<String, String>) -> Result<Vec<Step>> {
        self.known(values)?;
        self.steps
            .iter()
            .map(|s| {
                Ok(match s {
                    Step::Type { text } => Step::Type { text: self.fill(text, values)? },
                    s => s.clone(),
                })
            })
            .collect()
    }
}

impl Step {
    pub fn in_words(&self) -> String {
        match self {
            Step::Click { name, role, window, double, right, .. } => {
                let how = match (double, right) {
                    (true, _) => "double-click",
                    (_, true) => "right-click",
                    _ => "click",
                };
                let what =
                    if name.is_empty() { "a spot without a name".to_string() } else { format!("\"{name}\" {role}") };
                let place = if window.is_empty() { String::new() } else { format!(" in the window \"{window}\"") };
                format!("{how} {}{place}", what.trim())
            }
            Step::Type { text } => format!("type \"{text}\""),
            Step::Press { keys } => format!("press {keys}"),
            Step::Do { line } => line.clone(),
            Step::Secret { name } => format!("type_secret \"{name}\" (a password, not recorded)"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_ones_are_complete() {
        let l = built_in();
        assert!(l.len() >= 8);
        for s in &l {
            assert!(!s.id.is_empty() && !s.name.is_empty() && !s.about.is_empty() && !s.icon.is_empty(), "{s:?}");
            for f in &s.fields {
                assert!(s.task.contains(&format!("{{{}}}", f.key)), "{} never uses {}", s.id, f.key);
            }
            let all = s.fields.iter().map(|f| (f.key.clone(), "x".to_string())).collect();
            assert!(!s.as_task(&all).unwrap().contains('{'), "{}", s.id);
        }
    }

    #[test]
    fn values_go_in_once_and_empty_ones_are_asked_for() {
        let s = Skill {
            task: "Say {a} to {b} {c}".into(),
            fields: vec![
                Field { key: "a".into(), label: "What".into(), default: String::new() },
                Field { key: "b".into(), label: "Who".into(), default: "Ali".into() },
            ],
            ..Default::default()
        };
        assert!(s.as_task(&BTreeMap::new()).unwrap_err().to_string().contains("What"));
        let v = BTreeMap::from([("a".to_string(), "{b}".to_string())]);
        assert_eq!(s.as_task(&v).unwrap(), "Say {b} to Ali {c}");
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("  My Job: Nr. 1! "), "my-job-nr-1");
        assert_eq!(slug("../../x"), "x");
        assert_eq!(slug("..."), "");
    }
}
