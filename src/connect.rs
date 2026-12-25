//! Lets other AI programs use SeaDive: adds it to their list of MCP servers and
//! gives them the skill that explains it.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_json::{json, Value};

pub const SKILL_MD: &str = include_str!("../skills/seadive/SKILL.md");

/// Id, name, and what to do after connecting.
const CLIENTS: &[(&str, &str)] = &[
    ("claude-code", "Claude Code"),
    ("claude-desktop", "Claude app"),
    ("codex", "Codex"),
    ("cursor", "Cursor"),
    ("gemini", "Gemini CLI"),
    ("windsurf", "Windsurf"),
    ("vscode", "VS Code"),
    ("lmstudio", "LM Studio"),
];

#[derive(Debug, Serialize)]
pub struct Client {
    pub id: &'static str,
    pub name: &'static str,
    /// The program is on this computer.
    pub here: bool,
    pub on: bool,
}

/// The settings file and the name of the list in it. Nothing for those with their own command.
fn file(id: &str, home: &Path) -> Option<(PathBuf, &'static str)> {
    let conf = dirs::config_dir().unwrap_or_else(|| home.join(".config"));
    Some(match id {
        "claude-desktop" => (conf.join("Claude/claude_desktop_config.json"), "mcpServers"),
        "claude-code" => (home.join(".claude.json"), "mcpServers"),
        "cursor" => (home.join(".cursor/mcp.json"), "mcpServers"),
        "windsurf" => (home.join(".codeium/windsurf/mcp_config.json"), "mcpServers"),
        "gemini" => (home.join(".gemini/settings.json"), "mcpServers"),
        "vscode" => (conf.join("Code/User/mcp.json"), "servers"),
        "lmstudio" => (home.join(".lmstudio/mcp.json"), "mcpServers"),
        _ => return None,
    })
}

fn codex(home: &Path) -> PathBuf {
    home.join(".codex/config.toml")
}

/// Whether a file that only its program makes, or the program itself, is there.
fn here(id: &str, home: &Path) -> bool {
    match id {
        "claude-code" => crate::brains::program("claude").is_some(),
        "codex" => crate::brains::program("codex").is_some() || home.join(".codex").is_dir(),
        "gemini" => crate::brains::program("gemini").is_some() || home.join(".gemini").is_dir(),
        _ => file(id, home).and_then(|f| f.0.parent().map(|d| d.is_dir())).unwrap_or(false),
    }
}

fn is_on(id: &str, home: &Path) -> bool {
    if id == "codex" {
        return std::fs::read_to_string(codex(home)).is_ok_and(|t| t.contains("[mcp_servers.seadive]"));
    }
    let Some((p, key)) = file(id, home) else { return false };
    let v: Value = std::fs::read_to_string(p).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    v[key]["seadive"].is_object()
}

pub fn clients() -> Vec<Client> {
    let home = crate::tools::home();
    CLIENTS.iter().map(|(id, name)| Client { id, name, here: here(id, &home), on: is_on(id, &home) }).collect()
}

fn canonical(id: &str) -> Result<&'static str> {
    let id = match id {
        "claude" => "claude-code",
        "gemini-cli" => "gemini",
        "copilot" => "vscode",
        o => o,
    };
    let all: Vec<&str> = CLIENTS.iter().map(|c| c.0).collect();
    CLIENTS
        .iter()
        .find(|c| c.0 == id)
        .map(|c| c.0)
        .with_context(|| format!("unknown program {id:?}: use {}", all.join(", ")))
}

fn entry(exe: &str) -> Value {
    json!({"command": exe, "args": ["mcp"]})
}

/// Adds or removes SeaDive in a settings file, with a copy of the old one next to it.
fn change(path: &Path, key: &str, new: Option<Value>) -> Result<()> {
    let old = std::fs::read_to_string(path).unwrap_or_default();
    let mut root: Value = if old.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(&old)
            .with_context(|| format!("{} has comments or a mistake in it, so it stays as it is", path.display()))?
    };
    let list = root.as_object_mut().context("the settings are not a list")?.entry(key).or_insert_with(|| json!({}));
    let list = list.as_object_mut().context("the list of servers is not a list")?;
    match new {
        Some(e) => list.insert("seadive".into(), e),
        None => list.remove("seadive"),
    };
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    if !old.is_empty() {
        std::fs::write(path.with_extension("json.bak"), &old)?;
    }
    let tmp = path.with_extension("json.new");
    std::fs::write(&tmp, serde_json::to_string_pretty(&root)? + "\n")?;
    Ok(std::fs::rename(tmp, path)?)
}

fn claude(args: &[&str]) -> Result<()> {
    let exe = crate::brains::program("claude").context("Claude Code is not installed on this computer")?;
    let mut c = std::process::Command::new(exe);
    c.args(args).stdin(std::process::Stdio::null());
    crate::brains::hide_window(&mut c);
    let o = c.output()?;
    if !o.status.success() {
        bail!("Claude Code said: {}", String::from_utf8_lossy(&o.stderr).trim());
    }
    Ok(())
}

/// What to add by hand, for people who want to do it themselves.
pub fn show(id: &str) -> Result<String> {
    let (id, home) = (canonical(id)?, crate::tools::home());
    let exe = std::env::current_exe()?.display().to_string();
    Ok(match id {
        "claude-code" => format!("claude mcp add --scope user seadive -- \"{exe}\" mcp"),
        "codex" => format!("# add to {}{}", codex(&home).display(), codex_part(&exe)),
        _ => {
            let (p, key) = file(id, &home).context("no settings file")?;
            format!(
                "// add to {}\n{}",
                p.display(),
                serde_json::to_string_pretty(&json!({ key: {"seadive": entry(&exe)} }))?
            )
        }
    })
}

fn codex_part(exe: &str) -> String {
    format!("\n[mcp_servers.seadive]\ncommand = {exe:?}\nargs = [\"mcp\"]\nstartup_timeout_sec = 20\n")
}

/// Connects the program, and gives the skill to those that have skills.
pub fn on(id: &str) -> Result<String> {
    let exe = std::env::current_exe()?.display().to_string();
    connect_in(id, &exe, &crate::tools::home())
}

fn connect_in(id: &str, exe: &str, home: &Path) -> Result<String> {
    let id = canonical(id)?;
    match id {
        "claude-code" => {
            let _ = claude(&["mcp", "remove", "--scope", "user", "seadive"]);
            claude(&["mcp", "add", "--scope", "user", "seadive", "--", exe, "mcp"])?;
            skill(&home.join(".claude/skills"))?;
        }
        "codex" => {
            let p = codex(home);
            let cur = std::fs::read_to_string(&p).unwrap_or_default();
            if !cur.contains("[mcp_servers.seadive]") {
                std::fs::create_dir_all(p.parent().unwrap())?;
                std::fs::write(&p, cur + &codex_part(exe))?;
            }
            skill(&home.join(".codex/skills"))?;
        }
        _ => {
            let (p, key) = file(id, home).context("no settings file")?;
            change(&p, key, Some(entry(exe)))?;
        }
    }
    let name = CLIENTS.iter().find(|c| c.0 == id).unwrap().1;
    Ok(format!("{name} can use SeaDive now. Close {name} fully and open it again."))
}

pub fn off(id: &str) -> Result<String> {
    let (id, home) = (canonical(id)?, crate::tools::home());
    match id {
        "claude-code" => claude(&["mcp", "remove", "--scope", "user", "seadive"])?,
        "codex" => {
            let p = codex(&home);
            let mut d: toml_edit::DocumentMut = std::fs::read_to_string(&p)?.parse()?;
            if let Some(t) = d.get_mut("mcp_servers").and_then(|t| t.as_table_like_mut()) {
                t.remove("seadive");
            }
            std::fs::write(p, d.to_string())?;
        }
        _ => {
            let (p, key) = file(id, &home).context("no settings file")?;
            change(&p, key, None)?;
        }
    }
    Ok(format!("{} is disconnected.", CLIENTS.iter().find(|c| c.0 == id).unwrap().1))
}

/// Puts SKILL.md into a skills folder.
pub fn skill(folder: &Path) -> Result<PathBuf> {
    let d = folder.join("seadive");
    std::fs::create_dir_all(&d)?;
    std::fs::write(d.join("SKILL.md"), SKILL_MD)?;
    Ok(d.join("SKILL.md"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_joins_what_is_there_and_leaves_again() {
        let d = std::env::temp_dir().join(format!("seadive-connect-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let p = d.join(".cursor/mcp.json");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, r#"{"mcpServers":{"other":{"command":"x"}},"theme":"dark"}"#).unwrap();
        connect_in("cursor", "C:\\x\\seadive.exe", &d).unwrap();
        assert!(is_on("cursor", &d));
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!((v["mcpServers"]["other"]["command"].as_str(), v["theme"].as_str()), (Some("x"), Some("dark")));
        assert_eq!(v["mcpServers"]["seadive"]["command"], "C:\\x\\seadive.exe");
        assert!(p.with_extension("json.bak").exists());
        change(&p, "mcpServers", None).unwrap();
        assert!(!is_on("cursor", &d) && std::fs::read_to_string(&p).unwrap().contains("other"));
        // A file it cannot read is never overwritten.
        std::fs::write(&p, "{ // mine\n}").unwrap();
        assert!(connect_in("cursor", "x", &d).is_err());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "{ // mine\n}");
        connect_in("codex", "C:\\a b\\s.exe", &d).unwrap();
        connect_in("codex", "C:\\a b\\s.exe", &d).unwrap();
        let t = std::fs::read_to_string(codex(&d)).unwrap();
        assert_eq!(t.matches("[mcp_servers.seadive]").count(), 1);
        let v: toml::Value = toml::from_str(&t).unwrap();
        assert_eq!(v["mcp_servers"]["seadive"]["command"].as_str(), Some("C:\\a b\\s.exe"));
        assert!(d.join(".codex/skills/seadive/SKILL.md").exists());
        assert!(canonical("nothing").is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
