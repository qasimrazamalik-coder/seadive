//! The locked space: the model's shell commands run where SeaDive's own folder
//! does not exist. The system enforces it, so it does not matter how cleverly a
//! command is written.
//!
//! * Linux: an own view of the disk (user and mount namespaces) with nothing in
//!   those places, and Landlock, so no other program's view can be borrowed.
//!   Where the system forbids that to normal programs, `bwrap` does it.
//! * macOS: a sandbox profile.
//! * Windows: a restricted token with a mark, and a "no" for that mark on the folder.
//!
//! What it does not cover: asking another program to act for the command, such as
//! a scheduled task. Those commands ask you first (see `safety`).

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use anyhow::{bail, Context, Result};

pub struct Output {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub code: Option<i32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// Linux namespaces with Landlock.
    Namespace,
    /// Linux, through bubblewrap.
    Bubblewrap,
    /// macOS sandbox profile.
    Profile,
    /// Windows restricted token.
    Token,
    /// This system does not offer it; only the text checks protect.
    None,
}

impl How {
    pub fn describe(self) -> &'static str {
        match self {
            How::Namespace => "on (own view of the disk)",
            How::Bubblewrap => "on (bubblewrap)",
            How::Profile => "on (macOS sandbox)",
            How::Token => "on (restricted Windows token)",
            How::None if cfg!(target_os = "linux") => {
                "off: this system does not allow it; `sudo apt install bubblewrap` usually fixes that"
            }
            How::None => "off: this system does not allow it",
        }
    }
}

/// What has to disappear for a command that starts in `cwd`.
fn hidden(paths: &[PathBuf], cwd: &Path) -> Vec<PathBuf> {
    let real = |p: &Path| std::fs::canonicalize(p).ok();
    let cwd = real(cwd).unwrap_or_else(|| cwd.into());
    let mut v: Vec<PathBuf> = Vec::new();
    let mut add = |p: PathBuf| {
        if !v.iter().any(|h| p.starts_with(h)) {
            v.retain(|h| !h.starts_with(&p));
            v.push(p);
        }
    };
    // A folder you work in can never be hidden from you.
    for p in paths.iter().filter_map(|p| real(p)).filter(|p| !cwd.starts_with(p) && p.parent().is_some()) {
        add(p);
    }
    v
}

/// Tried once, with a real file: words about a lock are worth nothing.
pub async fn how() -> How {
    static H: OnceLock<How> = OnceLock::new();
    if let Some(h) = H.get() {
        return *h;
    }
    let mut found = How::None;
    let dir = std::env::temp_dir().join(format!("seadive-lock-{}", uuid::Uuid::new_v4().simple()));
    let box_ = dir.join("box");
    if std::fs::create_dir_all(&box_).is_ok() && std::fs::write(box_.join("probe"), "OPEN").is_ok() {
        // The system knows folders by their real names; on a Mac the one for passing files is a link.
        #[cfg(unix)]
        let box_ = std::fs::canonicalize(&box_).unwrap_or(box_);
        let file = box_.join("probe");
        let show = if cfg!(windows) {
            format!("Get-Content '{}'; echo ran", file.display())
        } else {
            format!("cat '{}'; echo ran", file.display())
        };
        #[cfg(target_os = "linux")]
        let ways = [How::Namespace, How::Bubblewrap];
        #[cfg(target_os = "macos")]
        let ways = [How::Profile];
        #[cfg(windows)]
        let ways = [How::Token];
        #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
        let ways: [How; 0] = [];
        for w in ways {
            let r = start(w, &show, &dir, std::slice::from_ref(&box_), Duration::from_secs(20)).await;
            if let Ok(o) = r {
                let said = String::from_utf8_lossy(&o.stdout).into_owned();
                if said.contains("ran") && !said.contains("OPEN") {
                    found = w;
                    break;
                }
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    if found == How::None {
        tracing::warn!("commands do not run in a locked space: {}", found.describe());
    }
    *H.get_or_init(|| found)
}

/// Runs a shell command where `own` does not exist.
pub async fn run(command: &str, cwd: &Path, own: &[PathBuf], limit: Duration) -> Result<Output> {
    let hide = hidden(own, cwd);
    let how = if hide.is_empty() { How::None } else { how().await };
    start(how, command, cwd, &hide, limit).await
}

async fn start(how: How, command: &str, cwd: &Path, hide: &[PathBuf], limit: Duration) -> Result<Output> {
    #[cfg(windows)]
    if how == How::Token {
        let (c, d, h) = (command.to_string(), cwd.to_path_buf(), hide.to_vec());
        return tokio::task::spawn_blocking(move || win::run(&c, &d, &h, limit)).await?;
    }
    let mut cmd;
    #[cfg(windows)]
    {
        cmd = tokio::process::Command::new("powershell");
        cmd.args(powershell(command));
    }
    #[cfg(not(windows))]
    {
        match how {
            #[cfg(target_os = "linux")]
            How::Bubblewrap => {
                cmd = tokio::process::Command::new("bwrap");
                cmd.args(["--dev-bind", "/", "/"]);
                for h in hide {
                    if h.is_dir() {
                        cmd.arg("--tmpfs").arg(h);
                    } else {
                        cmd.args(["--ro-bind", "/dev/null"]).arg(h);
                    }
                }
                cmd.args(["--unshare-pid", "--proc", "/proc", "--die-with-parent", "sh", "-c", command]);
            }
            #[cfg(target_os = "macos")]
            How::Profile => {
                let mut p = String::from("(version 1)(allow default)(deny file-read* file-write*");
                for h in hide {
                    let h = h.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"");
                    p.push_str(&format!(" (subpath \"{h}\")"));
                }
                p.push(')');
                // It goes by names: a folder above must not get another one.
                p.push_str("(deny file-write-unlink");
                for up in hide.iter().flat_map(|h| h.ancestors().skip(1)) {
                    let up = up.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"");
                    p.push_str(&format!(" (literal \"{up}\")"));
                }
                p.push(')');
                cmd = tokio::process::Command::new("/usr/bin/sandbox-exec");
                cmd.args(["-p", &p, "sh", "-c", command]);
            }
            _ => {
                cmd = tokio::process::Command::new("sh");
                cmd.args(["-c", command]);
                #[cfg(target_os = "linux")]
                if how == How::Namespace {
                    let plan = linux::Plan::new(hide)?;
                    // Safe between fork and exec: only system calls on memory made ready before.
                    unsafe { cmd.pre_exec(move || plan.enter()) };
                }
            }
        }
    }
    let _ = hide;
    for k in private_vars() {
        cmd.env_remove(k);
    }
    if !cwd.is_dir() {
        bail!("there is no folder {}", cwd.display());
    }
    use std::process::Stdio;
    cmd.current_dir(cwd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd.spawn().with_context(|| format!("could not start the shell for {command:?}"))?;
    let mut family = Family(child.id());
    let (out, err) = (gather(child.stdout.take()), gather(child.stderr.take()));
    let Ok(code) = tokio::time::timeout(limit, child.wait()).await else {
        bail!("timed out after {} s (the command was stopped)", limit.as_secs());
    };
    // Something it left running in the background may hold on to the output.
    let end = tokio::time::Instant::now() + Duration::from_secs(2);
    for r in [&out, &err] {
        while !r.1.is_finished() && tokio::time::Instant::now() < end {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
    family.0 = None;
    let take = |r: Gathered| std::mem::take(&mut *r.0.lock().unwrap());
    Ok(Output { stdout: take(out), stderr: take(err), code: code?.code() })
}

/// A command and all it started: they end together when it takes too long or you press stop.
struct Family(Option<u32>);

impl Drop for Family {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(id) = self.0 {
            unsafe { libc::kill(-(id as i32), libc::SIGKILL) };
        }
    }
}

type Gathered = (std::sync::Arc<std::sync::Mutex<Vec<u8>>>, tokio::task::JoinHandle<()>);

/// Reads all a command says and keeps the first part of it, so endless output does not fill the memory.
fn gather(from: Option<impl tokio::io::AsyncRead + Unpin + Send + 'static>) -> Gathered {
    use tokio::io::AsyncReadExt;
    const MOST: usize = 4 << 20;
    let kept = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let k = kept.clone();
    let t = tokio::spawn(async move {
        let Some(mut from) = from else { return };
        let mut b = vec![0; 64 * 1024];
        while let Ok(n) = from.read(&mut b).await {
            if n == 0 {
                break;
            }
            let mut k = k.lock().unwrap();
            let room = MOST.saturating_sub(k.len()).min(n);
            k.extend_from_slice(&b[..room]);
        }
    });
    (kept, t)
}

/// The model's commands do not need to know where SeaDive keeps its own data.
fn private_vars() -> Vec<std::ffi::OsString> {
    let own = |k: &std::ffi::OsString| k.to_string_lossy().to_uppercase().starts_with("SEADIVE_");
    std::env::vars_os().map(|(k, _)| k).filter(own).collect()
}

#[cfg(windows)]
fn powershell(command: &str) -> [String; 6] {
    // Without this, Windows PowerShell answers in an old code page and Urdu turns into "????".
    let c = format!("[Console]::OutputEncoding = New-Object Text.UTF8Encoding $false; {command}");
    ["-NoProfile".into(), "-NonInteractive".into(), "-ExecutionPolicy".into(), "Bypass".into(), "-Command".into(), c]
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::ffi::CString;
    use std::io::Error;
    use std::os::unix::ffi::OsStrExt;

    pub struct Plan {
        dirs: Vec<CString>,
        files: Vec<CString>,
        uid_map: CString,
        gid_map: CString,
    }

    fn check(r: i64) -> std::io::Result<i64> {
        if r < 0 {
            Err(Error::last_os_error())
        } else {
            Ok(r)
        }
    }

    fn put(path: &std::ffi::CStr, text: &[u8]) -> std::io::Result<()> {
        unsafe {
            let fd = check(libc::open(path.as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC) as i64)? as i32;
            let r = libc::write(fd, text.as_ptr().cast(), text.len());
            libc::close(fd);
            check(r as i64).map(|_| ())
        }
    }

    impl Plan {
        pub fn new(hide: &[PathBuf]) -> Result<Self> {
            let c = |p: &PathBuf| CString::new(p.as_os_str().as_bytes());
            let (d, f): (Vec<_>, Vec<_>) = hide.iter().partition(|p| p.is_dir());
            let (uid, gid) = unsafe { (libc::geteuid(), libc::getegid()) };
            Ok(Self {
                dirs: d.into_iter().map(c).collect::<std::result::Result<_, _>>()?,
                files: f.into_iter().map(c).collect::<std::result::Result<_, _>>()?,
                uid_map: CString::new(format!("{uid} {uid} 1"))?,
                gid_map: CString::new(format!("{gid} {gid} 1"))?,
            })
        }

        /// Runs in the new process, just before the shell takes over.
        pub fn enter(&self) -> std::io::Result<()> {
            let none = std::ptr::null::<libc::c_char>();
            unsafe {
                check(libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWNS) as i64)?;
                put(c"/proc/self/setgroups", b"deny")?;
                put(c"/proc/self/uid_map", self.uid_map.as_bytes())?;
                put(c"/proc/self/gid_map", self.gid_map.as_bytes())?;
                let private = libc::MS_REC | libc::MS_PRIVATE;
                check(libc::mount(none, c"/".as_ptr(), none, private, std::ptr::null()) as i64)?;
                for d in &self.dirs {
                    let (t, o) = (c"tmpfs".as_ptr(), c"size=64k,mode=755".as_ptr());
                    check(libc::mount(t, d.as_ptr(), t, libc::MS_NOSUID | libc::MS_NODEV, o.cast()) as i64)?;
                }
                for f in &self.files {
                    let null = c"/dev/null".as_ptr();
                    check(libc::mount(null, f.as_ptr(), none, libc::MS_BIND, std::ptr::null()) as i64)?;
                }
                // Landlock with one harmless rule. What counts is what comes with it: no
                // look into other programs (their /proc entries show the whole disk) and
                // no change of mounts, whatever new namespaces the command makes.
                let make_block_device: u64 = 1 << 11;
                let rules = &make_block_device as *const u64;
                let fd = check(libc::syscall(libc::SYS_landlock_create_ruleset, rules, 8usize, 0u32))? as i32;
                let r = check(libc::syscall(libc::SYS_landlock_restrict_self, fd, 0u32));
                libc::close(fd);
                r.map(|_| ())
            }
        }
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::*;
    use windows_sys::Win32::Security::Authorization::*;
    use windows_sys::Win32::Security::*;
    use windows_sys::Win32::Storage::FileSystem::{ReadFile, READ_CONTROL};
    use windows_sys::Win32::System::JobObjects::*;
    use windows_sys::Win32::System::Pipes::CreatePipe;
    use windows_sys::Win32::System::Threading::*;

    /// Belongs to nobody: only the model's commands carry it.
    const MARK: &str = "S-1-5-21-1398030404-1230391635-1162297409-4097";
    const OWNER_RIGHTS: &str = "S-1-3-4";

    fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
        s.encode_wide().chain([0]).collect()
    }

    fn fail<T>(what: &str) -> Result<T> {
        bail!("{what}: {}", std::io::Error::last_os_error())
    }

    struct Sid(PSID);
    impl Sid {
        fn new(s: &str) -> Result<Self> {
            let mut p: PSID = null_mut();
            if unsafe { ConvertStringSidToSidW(wide(s.as_ref()).as_ptr(), &mut p) } == 0 {
                return fail("reading an account number");
            }
            Ok(Self(p))
        }
    }
    impl Drop for Sid {
        fn drop(&mut self) {
            unsafe { LocalFree(self.0) };
        }
    }

    struct Handle(HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe { CloseHandle(self.0) };
        }
    }
    unsafe impl Send for Handle {}

    fn own_token() -> Result<Handle> {
        let mut t: HANDLE = null_mut();
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &mut t) } == 0 {
            return fail("reading the own rights");
        }
        Ok(Handle(t))
    }

    fn info(token: &Handle, what: TOKEN_INFORMATION_CLASS) -> Result<Vec<u64>> {
        let mut n = 0u32;
        unsafe { GetTokenInformation(token.0, what, null_mut(), 0, &mut n) };
        let mut buf = vec![0u64; n as usize / 8 + 1]; // aligned for the structs inside
        if unsafe { GetTokenInformation(token.0, what, buf.as_mut_ptr().cast(), n, &mut n) } == 0 {
            return fail("reading the own rights");
        }
        Ok(buf)
    }

    fn rule(sid: PSID, rights: u32, mode: ACCESS_MODE, flow: u32) -> EXPLICIT_ACCESS_W {
        let mut e: EXPLICIT_ACCESS_W = unsafe { std::mem::zeroed() };
        e.grfAccessPermissions = rights;
        e.grfAccessMode = mode;
        e.grfInheritance = flow;
        e.Trustee.TrusteeForm = TRUSTEE_IS_SID;
        e.Trustee.ptstrName = sid.cast();
        e
    }

    /// Says no to the mark on this folder and everything in it, now and later.
    fn guard(path: &Path) -> Result<()> {
        let name = wide(path.as_os_str());
        let (mark, owner) = (Sid::new(MARK)?, Sid::new(OWNER_RIGHTS)?);
        let token = own_token()?;
        let user = info(&token, TokenUser)?;
        let me = unsafe { (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid };
        unsafe {
            let (mut dacl, mut sd): (*mut ACL, PSECURITY_DESCRIPTOR) = (null_mut(), null_mut());
            let what = DACL_SECURITY_INFORMATION;
            let r = GetNamedSecurityInfoW(
                name.as_ptr(),
                SE_FILE_OBJECT,
                what,
                null_mut(),
                null_mut(),
                &mut dacl,
                null_mut(),
                &mut sd,
            );
            if r != 0 {
                bail!("reading the rights of {} (error {r})", path.display());
            }
            struct Free(PSECURITY_DESCRIPTOR);
            impl Drop for Free {
                fn drop(&mut self) {
                    unsafe { LocalFree(self.0) };
                }
            }
            let _sd = Free(sd);
            let (mut text, mut n) = (null_mut(), 0u32);
            if ConvertSecurityDescriptorToStringSecurityDescriptorW(sd, 1, what, &mut text, &mut n) != 0 {
                let s = String::from_utf16_lossy(std::slice::from_raw_parts(text, n as usize));
                LocalFree(text.cast());
                if s.contains(MARK) {
                    return Ok(());
                }
            }
            let flow = if path.is_dir() { SUB_CONTAINERS_AND_OBJECTS_INHERIT } else { NO_INHERITANCE };
            // The owner of a file may always change its rights, unless a rule says less.
            let rules = [
                rule(mark.0, GENERIC_ALL, DENY_ACCESS, flow),
                rule(me, GENERIC_ALL, GRANT_ACCESS, flow),
                rule(owner.0, READ_CONTROL, GRANT_ACCESS, flow),
            ];
            let mut new: *mut ACL = null_mut();
            let r = SetEntriesInAclW(rules.len() as u32, rules.as_ptr(), dacl, &mut new);
            if r != 0 {
                bail!("making the rights for {} (error {r})", path.display());
            }
            let r = SetNamedSecurityInfoW(name.as_ptr(), SE_FILE_OBJECT, what, null_mut(), null_mut(), new, null());
            LocalFree(new.cast());
            if r != 0 {
                bail!("setting the rights of {} (error {r})", path.display());
            }
        }
        Ok(())
    }

    /// SeaDive's memory holds what its folder holds.
    fn guard_self() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| unsafe {
            let Ok(mark) = Sid::new(MARK) else { return };
            let me = GetCurrentProcess();
            let (mut dacl, mut sd): (*mut ACL, PSECURITY_DESCRIPTOR) = (null_mut(), null_mut());
            let what = DACL_SECURITY_INFORMATION;
            if GetSecurityInfo(me, SE_KERNEL_OBJECT, what, null_mut(), null_mut(), &mut dacl, null_mut(), &mut sd) != 0
            {
                return;
            }
            let no = rule(mark.0, PROCESS_ALL_ACCESS, DENY_ACCESS, NO_INHERITANCE);
            let mut new: *mut ACL = null_mut();
            if SetEntriesInAclW(1, &no, dacl, &mut new) == 0 {
                SetSecurityInfo(me, SE_KERNEL_OBJECT, what, null_mut(), null_mut(), new, null());
                LocalFree(new.cast());
            }
            LocalFree(sd);
        });
    }

    /// Your own rights, checked a second time against a list that also has the mark in it.
    fn marked_token() -> Result<Handle> {
        let own = own_token()?;
        let (user, groups) = (info(&own, TokenUser)?, info(&own, TokenGroups)?);
        let (mark, restricted) = (Sid::new(MARK)?, Sid::new("S-1-5-12")?);
        unsafe {
            let mut list = vec![(*user.as_ptr().cast::<TOKEN_USER>()).User.Sid, mark.0, restricted.0];
            let g = groups.as_ptr().cast::<TOKEN_GROUPS>();
            for x in std::slice::from_raw_parts((*g).Groups.as_ptr(), (*g).GroupCount as usize) {
                // Enabled; only for refusing; a level instead of a group.
                let (on, no, level) = (0x4, 0x10, 0x20);
                if x.Attributes & on != 0 && x.Attributes & (no | level) == 0 {
                    list.push(x.Sid);
                }
            }
            let list: Vec<SID_AND_ATTRIBUTES> =
                list.into_iter().map(|s| SID_AND_ATTRIBUTES { Sid: s, Attributes: 0 }).collect();
            let mut t: HANDLE = null_mut();
            let ok = CreateRestrictedToken(
                own.0,
                DISABLE_MAX_PRIVILEGE,
                0,
                null(),
                0,
                null(),
                list.len() as u32,
                list.as_ptr(),
                &mut t,
            );
            if ok == 0 {
                return fail("making the restricted rights");
            }
            Ok(Handle(t))
        }
    }

    /// One argument the way Windows programs split them again.
    fn quote(out: &mut String, a: &str) {
        out.push_str(" \"");
        let mut slashes = 0;
        for c in a.chars() {
            match c {
                '\\' => slashes += 1,
                '"' => {
                    out.push_str(&"\\".repeat(slashes * 2 + 1));
                    slashes = 0;
                    out.push('"');
                    continue;
                }
                _ => {
                    out.push_str(&"\\".repeat(slashes));
                    slashes = 0;
                }
            }
            if c != '\\' {
                out.push(c);
            }
        }
        out.push_str(&"\\".repeat(slashes * 2));
        out.push('"');
    }

    fn pipe() -> Result<(Handle, Handle)> {
        let (mut r, mut w): (HANDLE, HANDLE) = (null_mut(), null_mut());
        if unsafe { CreatePipe(&mut r, &mut w, null(), 0) } == 0 {
            return fail("making a pipe");
        }
        unsafe { SetHandleInformation(w, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) };
        Ok((Handle(r), Handle(w)))
    }

    fn read_all(h: Handle) -> std::sync::mpsc::Receiver<Vec<u8>> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let h = h;
            let mut buf = [0u8; 8192];
            loop {
                let mut n = 0u32;
                let ok = unsafe { ReadFile(h.0, buf.as_mut_ptr(), buf.len() as u32, &mut n, null_mut()) };
                if ok == 0 || n == 0 || tx.send(buf[..n as usize].to_vec()).is_err() {
                    return;
                }
            }
        });
        rx
    }

    pub fn run(command: &str, cwd: &Path, hide: &[PathBuf], limit: Duration) -> Result<Output> {
        guard_self();
        for h in hide {
            guard(h)?;
        }
        let token = marked_token()?;
        let mut line = String::from("powershell");
        powershell(command).iter().for_each(|a| quote(&mut line, a));
        let mut line = wide(line.as_ref());
        // The environment, without what the command need not know.
        let private = private_vars();
        let mut env: Vec<u16> = Vec::new();
        for (k, v) in std::env::vars_os().filter(|(k, _)| !private.contains(k)) {
            env.extend(k.encode_wide().chain([b'=' as u16]).chain(v.encode_wide()).chain([0]));
        }
        env.push(0);
        let dir = PathBuf::from(cwd.to_string_lossy().trim_start_matches(r"\\?\"));
        let dir = wide(dir.as_os_str());
        let ((out_r, out_w), (err_r, err_w)) = (pipe()?, pipe()?);
        let (p, job) = unsafe {
            let mut si: STARTUPINFOW = std::mem::zeroed();
            si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
            si.dwFlags = STARTF_USESTDHANDLES;
            (si.hStdOutput, si.hStdError) = (out_w.0, err_w.0);
            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
            let flags = CREATE_NO_WINDOW | CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT;
            let ok = CreateProcessAsUserW(
                token.0,
                null(),
                line.as_mut_ptr(),
                null(),
                null(),
                1,
                flags,
                env.as_ptr().cast(),
                dir.as_ptr(),
                &si,
                &mut pi,
            );
            if ok == 0 {
                return fail("could not start the shell");
            }
            let (p, t) = (Handle(pi.hProcess), Handle(pi.hThread));
            // Only to stop everything the command started when its time is up.
            let job = Handle(CreateJobObjectW(null(), null()));
            AssignProcessToJobObject(job.0, p.0);
            ResumeThread(t.0);
            (p, job)
        };
        drop((out_w, err_w));
        let (out, err) = (read_all(out_r), read_all(err_r));
        if unsafe { WaitForSingleObject(p.0, limit.as_millis().min(u32::MAX as u128 - 1) as u32) } != WAIT_OBJECT_0 {
            unsafe { TerminateJobObject(job.0, 1) };
            bail!("timed out after {} s (the command was stopped)", limit.as_secs());
        }
        let mut code = 0u32;
        unsafe { GetExitCodeProcess(p.0, &mut code) };
        // A program left running keeps the pipe open; what it says later is not waited for.
        let end = std::time::Instant::now() + Duration::from_secs(2);
        let rest = |rx: std::sync::mpsc::Receiver<Vec<u8>>| {
            let mut v = Vec::new();
            while let Ok(b) = rx.recv_timeout(end.saturating_duration_since(std::time::Instant::now())) {
                v.extend(b);
            }
            v
        };
        Ok(Output { stdout: rest(out), stderr: rest(err), code: Some(code as i32) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_the_outermost_folder_and_never_the_one_in_use() {
        let d = std::env::temp_dir().join(format!("seadive-hide-{}", std::process::id()));
        std::fs::create_dir_all(d.join("a/b")).unwrap();
        std::fs::create_dir_all(d.join("work")).unwrap();
        let real = |p: &str| std::fs::canonicalize(d.join(p)).unwrap();
        let own = [d.join("a/b"), d.join("a"), d.join("missing")];
        assert_eq!(hidden(&own, &d.join("work")), [real("a")]);
        assert_eq!(hidden(&own, &d.join("a")), [real("a/b")]);
        let _ = std::fs::remove_dir_all(d);
    }
}
