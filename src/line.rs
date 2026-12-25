//! The line SeaDive controls its browser through. A browser that listens on a
//! network port can be steered by every other program on the computer, sign-ins
//! included. So SeaDive starts it with a private pipe that only the two of them
//! hold; a port is used only where the window has to outlive the command that
//! opened it, or when `browser_port` asks for one.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

enum Out {
    Pipe(Mutex<File>),
    Socket(mpsc::UnboundedSender<Message>),
}

pub struct Line {
    out: Out,
    waiting: Mutex<HashMap<u64, oneshot::Sender<Value>>>,
    events: Mutex<HashMap<String, mpsc::UnboundedSender<Value>>>,
    next: AtomicU64,
    gone: AtomicBool,
    /// Only this program can use it.
    pub private: bool,
    lock: Mutex<Option<File>>,
}

/// The browsers this program talks to, by profile folder.
static LINES: Mutex<Vec<(PathBuf, Arc<Line>)>> = Mutex::new(Vec::new());

/// The app and the servers stay; a single command ends, and a pipe would take
/// the window it opened with it.
static STAYS: AtomicBool = AtomicBool::new(false);

pub fn program_stays() {
    STAYS.store(true, SeqCst);
}

impl Line {
    fn new(out: Out, private: bool, lock: Option<File>) -> Arc<Self> {
        Arc::new(Self {
            out,
            waiting: Mutex::default(),
            events: Mutex::default(),
            next: AtomicU64::new(1),
            gone: AtomicBool::new(false),
            private,
            lock: Mutex::new(lock),
        })
    }

    pub fn alive(&self) -> bool {
        !self.gone.load(SeqCst)
    }

    fn close(&self) {
        self.gone.store(true, SeqCst);
        self.waiting.lock().unwrap().clear();
        self.events.lock().unwrap().clear();
        self.lock.lock().unwrap().take();
        LINES.lock().unwrap().retain(|(_, l)| !std::ptr::eq(Arc::as_ptr(l), self));
    }

    fn take(&self, text: &[u8]) {
        let Ok(v) = serde_json::from_slice::<Value>(text) else { return };
        if let Some(id) = v["id"].as_u64() {
            if let Some(tx) = self.waiting.lock().unwrap().remove(&id) {
                let _ = tx.send(v);
            }
            return;
        }
        let mut events = self.events.lock().unwrap();
        match v["method"].as_str().unwrap_or("") {
            "Page.javascriptDialogOpening" | "Inspector.targetCrashed" => {
                if let Some(tx) = events.get(v["sessionId"].as_str().unwrap_or("")) {
                    let _ = tx.send(v);
                }
            }
            // The tab is gone: whoever listened finds the end of the line.
            "Target.detachedFromTarget" => {
                events.remove(v["params"]["sessionId"].as_str().unwrap_or(""));
            }
            _ => {}
        }
    }

    /// Sends a message; the answer comes on the returned end.
    pub fn send(&self, session: Option<&str>, method: &str, params: Value) -> Result<oneshot::Receiver<Value>> {
        let id = self.next.fetch_add(1, SeqCst);
        let mut m = json!({"id": id, "method": method, "params": params});
        if let Some(s) = session {
            m["sessionId"] = json!(s);
        }
        let (tx, rx) = oneshot::channel();
        self.waiting.lock().unwrap().insert(id, tx);
        let sent = match &self.out {
            _ if !self.alive() => false,
            Out::Pipe(f) => {
                let mut bytes = m.to_string().into_bytes();
                bytes.push(0);
                f.lock().unwrap().write_all(&bytes).is_ok()
            }
            Out::Socket(tx) => tx.send(Message::Text(m.to_string().into())).is_ok(),
        };
        if !sent {
            self.waiting.lock().unwrap().remove(&id);
            bail!("the browser was closed");
        }
        Ok(rx)
    }

    /// Asks the browser itself, not a tab.
    pub async fn ask(&self, method: &str, params: Value) -> Result<Value> {
        let rx = self.send(None, method, params)?;
        let v = tokio::time::timeout(Duration::from_secs(20), rx)
            .await
            .map_err(|_| anyhow::anyhow!("the browser did not answer {method}"))?
            .map_err(|_| anyhow::anyhow!("the browser was closed"))?;
        result(method, v)
    }

    /// Pop-ups and crashes of one tab.
    pub fn listen(&self, session: &str) -> mpsc::UnboundedReceiver<Value> {
        let (tx, rx) = mpsc::unbounded_channel();
        if self.alive() {
            self.events.lock().unwrap().insert(session.to_string(), tx);
        }
        rx
    }

    pub async fn close_browser(&self) {
        let _ = self.send(None, "Browser.close", json!({}));
        let t = Instant::now();
        // Wait for it, so sign-ins are written to disk.
        while self.alive() && t.elapsed() < Duration::from_secs(8) {
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    }
}

pub fn result(method: &str, v: Value) -> Result<Value> {
    if let Some(e) = v.get("error") {
        bail!("{method}: {}", e["message"].as_str().unwrap_or("error"));
    }
    Ok(v["result"].clone())
}

/// The browser on this profile that this program already talks to.
pub fn open_line(profile: &Path) -> Option<Arc<Line>> {
    let l = LINES.lock().unwrap();
    l.iter().find(|(p, l)| p == profile && l.alive()).map(|(_, l)| l.clone())
}

/// Closes the browsers this program holds, so sign-ins are written to disk.
pub async fn close_all() {
    let l: Vec<Arc<Line>> = LINES.lock().unwrap().iter().filter(|x| x.1.private).map(|x| x.1.clone()).collect();
    for l in l {
        l.close_browser().await;
    }
}

pub struct Start<'a> {
    pub exe: &'a str,
    pub profile: &'a Path,
    pub headless: bool,
    /// 0 for a private line.
    pub port: u16,
}

/// The line to the browser on this profile, starting one when none is open.
/// The folder that comes back is another one when a different SeaDive has the profile.
pub async fn get(s: Start<'_>) -> Result<(Arc<Line>, PathBuf)> {
    std::fs::create_dir_all(s.profile)?;
    if let Some(l) = open_line(s.profile) {
        return Ok((l, s.profile.to_path_buf()));
    }
    // One that listens on a port, from a command or another SeaDive.
    if let Some(l) = attach(s.profile, s.port).await {
        return Ok((keep(s.profile, l), s.profile.to_path_buf()));
    }
    let private = s.port == 0 && (s.headless || STAYS.load(SeqCst));
    for n in 1..=8 {
        let profile = match n {
            1 => s.profile.to_path_buf(),
            n => PathBuf::from(format!("{}-{n}", s.profile.display())),
        };
        if let Some(l) = open_line(&profile) {
            return Ok((l, profile));
        }
        std::fs::create_dir_all(&profile)?;
        // Held by another SeaDive with a private line: that one cannot be shared.
        let Some(lock) = lock(&profile.join("seadive.lock")) else { continue };
        // A window that an earlier command left open on this one.
        if n > 1 {
            if let Some(l) = attach(&profile, s.port).await {
                return Ok((keep(&profile, l), profile));
            }
        }
        let args = |c: &mut Command| {
            c.arg(format!("--user-data-dir={}", profile.display()))
                .args(["--no-first-run", "--no-default-browser-check", "--window-size=1280,900"])
                // Things a hired hand's browser has no use for; they cost memory.
                .args(["--disable-background-networking", "--disable-component-update", "--disable-sync"])
                .args(["--disable-features=Translate,OptimizationHints,MediaRouter", "--no-pings"]);
            if s.headless {
                c.args(["--headless=new", "--renderer-process-limit=4", "--disable-extensions", "--mute-audio"]);
            }
            #[cfg(target_os = "linux")]
            if std::env::var("HOME").map(|h| h == "/root").unwrap_or(false) {
                c.arg("--no-sandbox");
            }
            c.arg("about:blank");
        };
        let _ = std::fs::remove_file(profile.join("DevToolsActivePort"));
        if private {
            let mut c = Command::new(s.exe);
            match pipe(&mut c, args, lock).await {
                Ok(l) => return Ok((keep(&profile, l), profile)),
                Err(e) => tracing::warn!("no private line to the browser ({e:#}); using a port"),
            }
        } else {
            // The window outlives this program, so nothing of this program may hold it.
            drop(lock);
        }
        let mut c = Command::new(s.exe);
        c.arg(format!("--remote-debugging-port={}", s.port));
        args(&mut c);
        quiet(&mut c);
        let child = c.spawn().with_context(|| format!("starting {}", s.exe))?;
        reap(child);
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(20) {
            if let Some(l) = attach(&profile, s.port).await {
                return Ok((keep(&profile, l), profile));
            }
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
        bail!(
            "the browser did not start; if another browser window uses the profile {}, close it and try again",
            profile.display()
        );
    }
    bail!("too many SeaDive programs are using the browser; close one of them")
}

fn keep(profile: &Path, l: Arc<Line>) -> Arc<Line> {
    LINES.lock().unwrap().push((profile.to_path_buf(), l.clone()));
    l
}

fn quiet(c: &mut Command) {
    use std::process::Stdio;
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
}

fn reap(mut child: Child) {
    std::thread::spawn(move || {
        let _ = child.wait();
    });
}

/// Chrome writes the port it chose, and a secret address, into its profile. A port
/// it was given has to be asked for the address.
async fn attach(profile: &Path, port: u16) -> Option<Arc<Line>> {
    let url = if port > 0 {
        let c = reqwest::Client::builder().timeout(Duration::from_secs(3)).no_proxy().build().ok()?;
        let v: Value = c.get(format!("http://127.0.0.1:{port}/json/version")).send().await.ok()?.json().await.ok()?;
        v["webSocketDebuggerUrl"].as_str()?.to_string()
    } else {
        let text = std::fs::read_to_string(profile.join("DevToolsActivePort")).ok()?;
        let mut l = text.lines();
        format!("ws://127.0.0.1:{}{}", l.next()?.trim().parse::<u16>().ok()?, l.next()?.trim())
    };
    let go = tokio_tungstenite::connect_async(url);
    let (ws, _) = tokio::time::timeout(Duration::from_secs(3), go).await.ok()?.ok()?;
    let (mut out, mut inn) = ws.split();
    let (tx, mut rx) = mpsc::unbounded_channel::<Message>();
    tokio::spawn(async move {
        while let Some(m) = rx.recv().await {
            if out.send(m).await.is_err() {
                break;
            }
        }
    });
    let line = Line::new(Out::Socket(tx), false, None);
    let l = line.clone();
    tokio::spawn(async move {
        // Also when the runtime it lives in ends.
        struct Close(Arc<Line>);
        impl Drop for Close {
            fn drop(&mut self) {
                self.0.close();
            }
        }
        let l = Close(l);
        while let Some(Ok(m)) = inn.next().await {
            if let Message::Text(t) = m {
                l.0.take(t.as_bytes());
            }
        }
    });
    Some(line)
}

/// A file only one program can hold; it is free again when that program ends.
fn lock(path: &Path) -> Option<File> {
    let mut o = std::fs::OpenOptions::new();
    o.read(true).write(true).create(true).truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        o.share_mode(0);
    }
    let f = o.open(path).ok()?;
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: a plain call on an open file.
        if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return None;
        }
    }
    Some(f)
}

async fn pipe(c: &mut Command, args: impl Fn(&mut Command), lock: File) -> Result<Arc<Line>> {
    c.arg("--remote-debugging-pipe");
    let (to, from, theirs) = ends(c)?;
    args(c);
    quiet(c);
    let mut child = c.spawn().context("starting the browser")?;
    drop(theirs);
    let line = Line::new(Out::Pipe(Mutex::new(to)), true, Some(lock));
    let l = line.clone();
    let pid = child.id();
    std::thread::spawn(move || {
        let mut r = BufReader::new(from);
        let mut buf = Vec::new();
        while matches!(r.read_until(0, &mut buf), Ok(n) if n > 0) {
            if buf.last() == Some(&0) {
                buf.pop();
            }
            l.take(&buf);
            buf.clear();
            // A picture of a page needs room once, not for good.
            buf.shrink_to(256 * 1024);
        }
        // Its profile is in use until the program itself has ended.
        let t = Instant::now();
        while !matches!(child.try_wait(), Ok(Some(_)) | Err(_)) {
            if t.elapsed() > Duration::from_secs(6) {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        l.close();
    });
    match tokio::time::timeout(Duration::from_secs(20), line.ask("Browser.getVersion", json!({}))).await {
        Ok(Ok(_)) => Ok(line),
        _ => {
            stop(pid);
            line.close();
            bail!("the browser gave no answer on it")
        }
    }
}

/// The browser we just started and that does not talk to us.
fn stop(pid: u32) {
    #[cfg(unix)]
    // SAFETY: our own child, not yet waited for by anyone but the reader thread.
    unsafe {
        libc::kill(pid as i32, libc::SIGTERM);
    }
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill").args(["/PID", &pid.to_string(), "/T", "/F"]).output();
    }
}

/// Our two ends, and the browser's, which it gets as files 3 and 4.
#[cfg(unix)]
fn ends(c: &mut Command) -> Result<(File, File, [File; 2])> {
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::process::CommandExt;
    let pair = || -> Result<(File, File)> {
        let mut p = [0i32; 2];
        // SAFETY: the array has room for the two files the call returns, which we then own.
        unsafe {
            if libc::pipe(p.as_mut_ptr()) != 0 {
                bail!("no pipe: {}", std::io::Error::last_os_error());
            }
            for f in p {
                libc::fcntl(f, libc::F_SETFD, libc::FD_CLOEXEC);
            }
            Ok((File::from_raw_fd(p[0]), File::from_raw_fd(p[1])))
        }
    };
    let (their_in, our_out) = pair()?;
    let (our_in, their_out) = pair()?;
    let (i, o) = (their_in.as_raw_fd(), their_out.as_raw_fd());
    // SAFETY: only calls that are allowed between fork and exec.
    unsafe {
        c.pre_exec(move || {
            // Copies first: 3 or 4 may be one of these very files.
            let (a, b) = (libc::fcntl(i, libc::F_DUPFD, 10), libc::fcntl(o, libc::F_DUPFD, 10));
            if a < 0 || b < 0 || libc::dup2(a, 3) < 0 || libc::dup2(b, 4) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            libc::close(a);
            libc::close(b);
            Ok(())
        });
    }
    Ok((our_out, our_in, [their_in, their_out]))
}

#[cfg(windows)]
fn ends(c: &mut Command) -> Result<(File, File, [File; 2])> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use windows_sys::Win32::Foundation::{SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT};
    use windows_sys::Win32::System::Pipes::CreatePipe;
    let pair = || -> Result<(File, File)> {
        let (mut r, mut w): (HANDLE, HANDLE) = (std::ptr::null_mut(), std::ptr::null_mut());
        // SAFETY: both places are valid; on success we own the two handles.
        unsafe {
            if CreatePipe(&mut r, &mut w, std::ptr::null(), 1 << 20) == 0 {
                bail!("no pipe: {}", std::io::Error::last_os_error());
            }
            Ok((File::from_raw_handle(r as _), File::from_raw_handle(w as _)))
        }
    };
    let (their_in, our_out) = pair()?;
    let (our_in, their_out) = pair()?;
    for f in [&their_in, &their_out] {
        // SAFETY: a handle we own.
        unsafe { SetHandleInformation(f.as_raw_handle() as _, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) };
    }
    c.arg(format!(
        "--remote-debugging-io-pipes={},{}",
        their_in.as_raw_handle() as usize,
        their_out.as_raw_handle() as usize
    ));
    Ok((our_out, our_in, [their_in, their_out]))
}
