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

/// A settings file as text; empty when there is none. A file that cannot be read is
/// an error, never an empty file: writing would wipe what is in it.
fn read(path: &Path) -> Result<String> {
    match std::fs::read_to_string(path) {
        Ok(s) => Ok(s.strip_prefix('\u{feff}').map(String::from).unwrap_or(s)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e).with_context(|| format!("{} cannot be read, so it stays as it is", path.display())),
    }
}

/// Writes a settings file in one go, with a copy of the old one next to it and the
/// same rights: such files can hold keys of other programs.
fn write(path: &Path, text: &str) -> Result<()> {
    // A link stays a link: the file behind it is the one to change.
    let path = &std::fs::canonicalize(path).unwrap_or_else(|_| path.into());
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let tmp = path.with_file_name(format!("{name}.new"));
    match std::fs::metadata(path) {
        Ok(m) => {
            // Copying brings the rights along.
            std::fs::copy(path, path.with_file_name(format!("{name}.bak")))?;
            std::fs::copy(path, &tmp)?;
            std::fs::set_permissions(&tmp, m.permissions())?;
        }
        Err(_) => {
            let _ = std::fs::remove_file(&tmp);
        }
    }
    std::fs::write(&tmp, text)?;
    Ok(std::fs::rename(tmp, path)?)
}

/// Codex keeps its settings as TOML. Everything else in the file stays as it was written.
fn codex_change(path: &Path, exe: Option<&str>) -> Result<()> {
    use toml_edit::{value, Array, DocumentMut, Item, Table};
    let mut d: DocumentMut =
        read(path)?.parse().with_context(|| format!("{} has a mistake in it, so it stays as it is", path.display()))?;
    let list = d.entry("mcp_servers").or_insert_with(|| {
        let mut t = Table::new();
        t.set_implicit(true);
        Item::Table(t)
    });
    let list = list.as_table_like_mut().context("the list of servers in the settings of Codex is not a list")?;
    list.remove("seadive");
    if let Some(exe) = exe {
        let mut t = Table::new();
        t["command"] = value(exe);
        t["args"] = value(Array::from_iter(["mcp"]));
        t["startup_timeout_sec"] = value(20);
        list.insert("seadive", Item::Table(t));
    }
    write(path, &d.to_string())
}

/// Adds or removes SeaDive in a settings file.
fn change(path: &Path, key: &str, new: Option<Value>) -> Result<()> {
    let old = read(path)?;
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
    write(path, &(serde_json::to_string_pretty(&root)? + "\n"))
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
            codex_change(&codex(home), Some(exe))?;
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
        "codex" => codex_change(&codex(&home), None)?,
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

    #[test]
    fn other_settings_are_never_lost() {
        let d = std::env::temp_dir().join(format!("seadive-connect-keep-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        // Codex, in both ways to write the list.
        for old in [
            "model = \"x\" # mine\nmcp_servers = { a = { command = \"b\" } }\n",
            "model = \"x\" # mine\n[mcp_servers.\"seadive\"]\ncommand = \"old\"\n[mcp_servers.a]\ncommand = \"b\"\n",
        ] {
            let p = d.join("config.toml");
            std::fs::write(&p, old).unwrap();
            codex_change(&p, Some("C:\\x\\sea.exe")).unwrap();
            let t = std::fs::read_to_string(&p).unwrap();
            let v: toml::Value = toml::from_str(&t).unwrap();
            assert_eq!(v["mcp_servers"]["seadive"]["command"].as_str(), Some("C:\\x\\sea.exe"), "{t}");
            assert_eq!(v["mcp_servers"]["a"]["command"].as_str(), Some("b"), "{t}");
            assert!(t.contains("# mine"));
            assert_eq!(std::fs::read_to_string(d.join("config.toml.bak")).unwrap(), old);
            codex_change(&p, None).unwrap();
            assert!(!std::fs::read_to_string(&p).unwrap().contains("seadive"));
        }
        // A file in another encoding stays as it is.
        let p = d.join("mcp.json");
        let odd: Vec<u8> = "{\"a\":1}".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        let odd = [&[0xff, 0xfe][..], &odd].concat();
        std::fs::write(&p, &odd).unwrap();
        assert!(change(&p, "mcpServers", Some(entry("x"))).is_err());
        assert_eq!(std::fs::read(&p).unwrap(), odd);
        // Keys of other programs stay private.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::write(&p, "{\"a\":1}").unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
            change(&p, "mcpServers", Some(entry("x"))).unwrap();
            for f in [&p, &d.join("mcp.json.bak")] {
                assert_eq!(std::fs::metadata(f).unwrap().permissions().mode() & 0o777, 0o600, "{f:?}");
            }
        }
        let _ = std::fs::remove_dir_all(d);
    }
}
