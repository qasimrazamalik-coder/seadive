//! Work beyond the screen: shell commands, files and folders. Results go back
//! to the model as text, so it can code, run builds, use git and fix its own
//! mistakes. Deleting always goes to the Recycle Bin or Trash, never straight
//! to oblivion.

use std::path::{Path, PathBuf};
use std::time::Duration;

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
use anyhow::anyhow;
use anyhow::{bail, Context, Result};

/// The model sees at most this much of any output.
pub const MAX_OUTPUT: usize = 6000;

/// Keeps the head and the tail of long output: errors usually sit at the end.
pub fn clip(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        return s.to_string();
    }
    let head: String = s.chars().take(max * 2 / 5).collect();
    let tail: String = s.chars().skip(n - max * 3 / 5).collect();
    format!("{head}\n... [{} characters cut] ...\n{tail}", n - max)
}

pub fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

/// `~/x` and relative paths are taken from `base`.
pub fn resolve(base: &Path, p: &str) -> PathBuf {
    let p = p.trim();
    if p == "~" {
        return home();
    }
    if let Some(rest) = p.strip_prefix("~/").or_else(|| p.strip_prefix("~\\")) {
        return home().join(rest);
    }
    let pb = PathBuf::from(p);
    if pb.is_absolute() {
        pb
    } else {
        base.join(pb)
    }
}

/// Paths that must never be deleted or moved by an agent.
pub fn is_protected(path: &Path) -> bool {
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if canon.parent().is_none() {
        return true; // a filesystem root
    }
    let home = std::fs::canonicalize(home()).unwrap_or_else(|_| home());
    if canon == home {
        return true;
    }
    let s = canon.to_string_lossy().to_lowercase().replace('\\', "/");
    let s = s.trim_start_matches("//?/");
    // On macOS /etc, /var and /tmp are links into /private.
    let s = s.strip_prefix("/private").filter(|r| r.starts_with('/')).unwrap_or(s);
    const SYSTEM: &[&str] = &[
        "c:/windows",
        "c:/program files",
        "c:/program files (x86)",
        "c:/programdata",
        "/system",
        "/library",
        "/usr",
        "/bin",
        "/sbin",
        "/etc",
        "/boot",
        "/var",
        "/lib",
        "/opt",
        "/applications",
    ];
    SYSTEM.iter().any(|p| s == *p || (s.starts_with(p) && s[p.len()..].starts_with('/') && s.matches('/').count() <= 2))
}

pub async fn shell(command: &str, cwd: &Path, timeout_s: u64) -> Result<String> {
    let mut cmd;
    #[cfg(target_os = "windows")]
    {
        cmd = tokio::process::Command::new("powershell");
        // Without this, Windows PowerShell answers in an old code page and Urdu turns into "????".
        let command = format!("[Console]::OutputEncoding = New-Object Text.UTF8Encoding $false; {command}");
        cmd.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &command]);
    }
    #[cfg(not(target_os = "windows"))]
    {
        cmd = tokio::process::Command::new("sh");
        cmd.args(["-c", command]);
    }
    // The model's commands do not need to know where SeaDive keeps its own data.
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().to_uppercase().starts_with("SEADIVE_") {
            cmd.env_remove(k);
        }
    }
    cmd.current_dir(cwd).stdin(std::process::Stdio::null()).kill_on_drop(true);
    let fut = cmd.output();
    let out = match tokio::time::timeout(Duration::from_secs(timeout_s.max(1)), fut).await {
        Ok(r) => r.with_context(|| format!("could not start the shell for {command:?}"))?,
        Err(_) => bail!("timed out after {timeout_s} s (the command was stopped)"),
    };
    let mut text = String::new();
    let so = String::from_utf8_lossy(&out.stdout);
    let se = String::from_utf8_lossy(&out.stderr);
    if !so.trim().is_empty() {
        text.push_str(so.trim_end());
    }
    if !se.trim().is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str("[stderr] ");
        text.push_str(se.trim_end());
    }
    let code = out.status.code().map(|c| c.to_string()).unwrap_or_else(|| "killed".into());
    Ok(format!("exit {code}{}{}", if text.is_empty() { "" } else { "\n" }, clip(&text, MAX_OUTPUT)))
}

pub fn write_file(path: &Path, content: &str) -> Result<String> {
    let existed = path.exists();
    if path.is_dir() {
        bail!("{} is a folder", path.display());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    std::fs::write(path, content).with_context(|| format!("writing {}", path.display()))?;
    Ok(format!("{} {} ({} bytes)", if existed { "overwrote" } else { "created" }, path.display(), content.len()))
}

pub fn read_file(path: &Path) -> Result<String> {
    let meta = std::fs::metadata(path).with_context(|| format!("reading {}", path.display()))?;
    if meta.is_dir() {
        return list_dir(path);
    }
    let bytes = std::fs::read(path)?;
    if bytes.iter().take(4096).any(|b| *b == 0) {
        return Ok(format!("{} is a binary file ({} bytes)", path.display(), bytes.len()));
    }
    Ok(clip(&String::from_utf8_lossy(&bytes), MAX_OUTPUT))
}

pub fn list_dir(path: &Path) -> Result<String> {
    let mut entries: Vec<(bool, String, u64)> = std::fs::read_dir(path)
        .with_context(|| format!("listing {}", path.display()))?
        .filter_map(|e| e.ok())
        .map(|e| {
            let m = e.metadata().ok();
            (
                m.as_ref().map(|m| m.is_dir()).unwrap_or(false),
                e.file_name().to_string_lossy().into_owned(),
                m.map(|m| m.len()).unwrap_or(0),
            )
        })
        .collect();
    entries.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.to_lowercase().cmp(&b.1.to_lowercase())));
    let total = entries.len();
    let mut s = format!("{} ({total} entries)\n", path.display());
    for (dir, name, size) in entries.into_iter().take(200) {
        if dir {
            s.push_str(&format!("  {name}/\n"));
        } else {
            s.push_str(&format!("  {name}  {size} B\n"));
        }
    }
    if total > 200 {
        s.push_str(&format!("  ... {} more\n", total - 200));
    }
    Ok(s)
}

pub fn make_dir(path: &Path) -> Result<String> {
    let existed = path.is_dir();
    std::fs::create_dir_all(path).with_context(|| format!("creating {}", path.display()))?;
    Ok(format!("{} {}", if existed { "already there:" } else { "created" }, path.display()))
}

pub fn move_path(from: &Path, to: &Path) -> Result<String> {
    if is_protected(from) {
        bail!("{} is protected and will not be moved", from.display());
    }
    if to.exists() {
        bail!("{} already exists", to.display());
    }
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::rename(from, to).with_context(|| format!("moving {} to {}", from.display(), to.display()))?;
    Ok(format!("moved {} to {}", from.display(), to.display()))
}

/// Free bytes on the disk that holds `p`.
pub fn free_space(p: &Path) -> Option<u64> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let c = std::ffi::CString::new(p.as_os_str().as_bytes()).ok()?;
        let mut v: libc::statvfs = unsafe { std::mem::zeroed() };
        #[allow(clippy::unnecessary_cast)] // the types differ between systems
        return (unsafe { libc::statvfs(c.as_ptr(), &mut v) } == 0).then_some(v.f_bavail as u64 * v.f_frsize as u64);
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let w: Vec<u16> = p.as_os_str().encode_wide().chain([0]).collect();
        let mut free = 0u64;
        let ok = unsafe {
            windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
                w.as_ptr(),
                &mut free,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        return (ok != 0).then_some(free);
    }
    #[allow(unreachable_code)]
    None
}

/// Moves a file or folder to the Recycle Bin (Windows) or Trash (macOS, Linux).
pub fn trash(path: &Path) -> Result<String> {
    if std::fs::symlink_metadata(path).is_err() {
        bail!("{} does not exist", path.display());
    }
    if is_protected(path) {
        bail!("{} is protected and will not be deleted", path.display());
    }
    // A link goes itself, not the file behind it.
    let abs = match (path.is_symlink(), path.parent(), path.file_name()) {
        (true, Some(d), Some(n)) => {
            std::fs::canonicalize(if d.as_os_str().is_empty() { Path::new(".") } else { d })?.join(n)
        }
        _ => std::fs::canonicalize(path)?,
    };
    os_trash(&abs)?;
    if abs.exists() {
        bail!("{} is still there after moving it to the trash", abs.display());
    }
    Ok(format!("moved {} to the {}", abs.display(), if cfg!(windows) { "Recycle Bin" } else { "Trash" }))
}

#[cfg(target_os = "windows")]
fn os_trash(abs: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::{
        SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FO_DELETE, SHFILEOPSTRUCTW,
    };
    let plain = PathBuf::from(abs.to_string_lossy().trim_start_matches(r"\\?\"));
    // The list of paths ends with two zeros.
    let from: Vec<u16> = plain.as_os_str().encode_wide().chain([0, 0]).collect();
    let mut op: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
    op.wFunc = FO_DELETE;
    op.pFrom = from.as_ptr();
    op.fFlags = (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT) as u16;
    let r = unsafe { SHFileOperationW(&mut op) };
    if r != 0 || op.fAnyOperationsAborted != 0 {
        bail!("the Recycle Bin refused {} (code {r})", plain.display());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn os_trash(abs: &Path) -> Result<()> {
    let st = std::process::Command::new("osascript")
        .args(["-e", "tell application \"Finder\" to delete (POSIX file (system attribute \"SEADIVE_PATH\") as alias)"])
        .env("SEADIVE_PATH", abs)
        .stdout(std::process::Stdio::null())
        .status()?;
    if !st.success() {
        bail!("Finder could not move {} to the Trash", abs.display());
    }
    Ok(())
}

/// The freedesktop.org trash: ~/.local/share/Trash/files plus a .trashinfo note.
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn os_trash(abs: &Path) -> Result<()> {
    let base = dirs::data_local_dir().ok_or_else(|| anyhow!("no data folder"))?.join("Trash");
    let (files, info) = (base.join("files"), base.join("info"));
    std::fs::create_dir_all(&files)?;
    std::fs::create_dir_all(&info)?;
    let name = abs.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "item".into());
    let mut target = name.clone();
    let mut n = 1;
    while files.join(&target).exists() || info.join(format!("{target}.trashinfo")).exists() {
        n += 1;
        target = format!("{name}.{n}");
    }
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let note = format!("[Trash Info]\nPath={}\nDeletionDate={}\n", abs.display(), iso_utc(secs));
    std::fs::write(info.join(format!("{target}.trashinfo")), note)?;
    if let Err(e) = std::fs::rename(abs, files.join(&target)) {
        let _ = std::fs::remove_file(info.join(format!("{target}.trashinfo")));
        bail!("could not move {} to the Trash: {e}", abs.display());
    }
    Ok(())
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn iso_utc(secs: u64) -> String {
    // Civil date from days since 1970 (Howard Hinnant's algorithm).
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}", rem / 3600, rem % 3600 / 60, rem % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_keeps_head_and_tail() {
        let s: String = (0..10_000).map(|i| char::from(b'a' + (i % 26) as u8)).collect();
        let c = clip(&s, 100);
        assert!(c.contains("characters cut"));
        assert!(c.starts_with(&s[..40]));
        assert!(c.ends_with(&s[s.len() - 60..]));
        assert_eq!(clip("short", 100), "short");
    }

    #[test]
    fn protects_roots_home_and_system_folders() {
        assert!(is_protected(Path::new("/")));
        assert!(is_protected(&home()));
        assert!(is_protected(Path::new("/usr")));
        assert!(is_protected(Path::new("/etc")));
        assert!(is_protected(Path::new("/private/etc")));
        assert!(is_protected(Path::new("/private/var")));
        let tmp = std::env::temp_dir().join("seadive-protect-test");
        std::fs::create_dir_all(&tmp).unwrap();
        assert!(!is_protected(&tmp));
    }

    #[test]
    fn files_folders_and_trash() {
        let base = std::env::temp_dir().join(format!("seadive-tools-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let f = resolve(&base, "proj/src/main.rs");
        assert!(write_file(&f, "fn main() {}\n").unwrap().starts_with("created"));
        assert!(write_file(&f, "fn main() { }\n").unwrap().starts_with("overwrote"));
        assert_eq!(read_file(&f).unwrap(), "fn main() { }\n");
        assert!(make_dir(&resolve(&base, "proj/assets")).unwrap().starts_with("created"));
        let l = list_dir(&resolve(&base, "proj")).unwrap();
        assert!(l.contains("assets/") && l.contains("src/"), "{l}");
        let moved = resolve(&base, "proj/src/app.rs");
        move_path(&f, &moved).unwrap();
        assert!(moved.exists() && !f.exists());
        let msg = trash(&resolve(&base, "proj/assets")).unwrap();
        assert!(msg.contains("Trash") || msg.contains("Recycle"), "{msg}");
        assert!(!resolve(&base, "proj/assets").exists());
        assert!(trash(Path::new("/")).is_err());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn shell_returns_exit_code_and_output() {
        let tmp = std::env::temp_dir();
        let both = if cfg!(windows) {
            "Write-Output 'hello سلام'; [Console]::Error.WriteLine('oops')"
        } else {
            "echo 'hello سلام' && echo oops 1>&2"
        };
        // The first PowerShell on a busy computer can take many seconds.
        let out = shell(both, &tmp, 90).await.unwrap();
        assert!(out.starts_with("exit 0") && out.contains("hello سلام") && out.contains("[stderr] oops"), "{out}");
        let out = shell("exit 3", &tmp, 90).await.unwrap();
        assert!(out.starts_with("exit 3"), "{out}");
        assert!(shell("sleep 5", &tmp, 1).await.unwrap_err().to_string().contains("timed out"));
    }
}
