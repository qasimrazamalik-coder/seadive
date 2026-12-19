//! Browser control over the Chrome DevTools Protocol, for Chrome, Edge, Brave
//! and Chromium. Reading the page's own DOM is faster and far more exact than
//! reading pixels: every link, button and field gets a number, and clicks are
//! real mouse events, so React and other framework apps react as they would
//! to a person.
//!
//! SeaDive starts the browser with its own profile folder, so your everyday
//! profile is never exposed. Sign in once inside that window and it stays
//! signed in.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub struct Browser {
    pub port: u16,
    pub headless: bool,
    pub exe: Option<String>,
    pub profile: PathBuf,
    http: reqwest::Client,
    ws: Option<Ws>,
    next_id: u64,
    child: Option<std::process::Child>,
}

/// What a target resolved to, before anything is clicked.
#[derive(Debug, Clone)]
pub struct Located {
    pub desc: String,
    pub x: f64,
    pub y: f64,
}

const CLEAR_MARKS: &str =
    "document.querySelectorAll('[data-seadive]').forEach(e => e.removeAttribute('data-seadive'));";

const READ_JS: &str = r#"(() => {
  document.querySelectorAll('[data-seadive]').forEach(e => e.removeAttribute('data-seadive'));
  const vis = el => { const r = el.getBoundingClientRect(); const s = getComputedStyle(el);
    return r.width > 1 && r.height > 1 && s.visibility !== 'hidden' && s.display !== 'none'; };
  const sel = 'a[href],button,input:not([type=hidden]),textarea,select,summary,[role=button],[role=link],[role=tab],[role=menuitem],[role=checkbox],[role=option],[role=combobox],[role=searchbox],[contenteditable=""],[contenteditable=true]';
  const els = Array.from(document.querySelectorAll(sel)).filter(vis).slice(0, 160);
  const name = el => (el.getAttribute('aria-label') || el.innerText || (el.type === 'password' ? '' : el.value) || el.placeholder || el.title || el.name || el.getAttribute('href') || '').replace(/\s+/g, ' ').trim().slice(0, 80);
  const controls = els.map((el, i) => {
    el.setAttribute('data-seadive', String(i + 1));
    const tag = el.tagName.toLowerCase();
    const type = tag === 'input' ? ':' + (el.type || 'text') : '';
    return `[${i + 1}] ${tag}${type} "${name(el)}"`;
  });
  const text = (document.body ? document.body.innerText : '').replace(/\n{3,}/g, '\n\n').trim();
  return JSON.stringify({ title: document.title, url: location.href, controls, text });
})()"#;

const LOCATE_JS: &str = r#"((t) => {
  let el = null;
  const m = t.match(/^\[?(\d+)\]?$/);
  if (m) el = document.querySelector(`[data-seadive="${m[1]}"]`);
  if (!el && !m) { try { el = document.querySelector(t); } catch (e) {} }
  const norm = s => (s || '').replace(/\s+/g, ' ').trim().toLowerCase();
  const name = e => norm(e.getAttribute('aria-label') || e.innerText || (e.type === 'password' ? '' : e.value) || e.placeholder || e.title || e.name);
  if (!el && !m) {
    const want = norm(t);
    const cands = Array.from(document.querySelectorAll('a,button,input,textarea,select,summary,label,[role],[contenteditable],[onclick]'))
      .filter(e => { const r = e.getBoundingClientRect(); return r.width > 1 && r.height > 1; });
    el = cands.find(e => name(e) === want) || cands.find(e => name(e).startsWith(want)) || cands.find(e => name(e).includes(want));
    if (el && el.tagName === 'LABEL' && el.control) el = el.control;
  }
  if (!el) return JSON.stringify({ ok: false, error: 'nothing on the page matches ' + t + '; run browser_read for the numbered list' });
  el.scrollIntoView({ block: 'center', inline: 'center' });
  const r = el.getBoundingClientRect();
  const tag = el.tagName.toLowerCase();
  const type = tag === 'input' ? ':' + (el.type || 'text') : '';
  const label = (el.getAttribute('aria-label') || el.innerText || (el.type === 'password' ? '' : el.value) || el.placeholder || el.name || '').replace(/\s+/g, ' ').trim().slice(0, 60);
  return JSON.stringify({ ok: true, desc: `${tag}${type} "${label}"`, x: r.left + r.width / 2, y: r.top + r.height / 2 });
})"#;

impl Browser {
    pub fn new(port: u16, headless: bool, exe: Option<String>, profile: PathBuf) -> Self {
        Self {
            port,
            headless,
            exe,
            profile,
            http: reqwest::Client::builder().timeout(Duration::from_secs(5)).no_proxy().build().unwrap_or_default(),
            ws: None,
            next_id: 0,
            child: None,
        }
    }

    fn base(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    async fn alive(&self) -> bool {
        self.http
            .get(format!("{}/json/version", self.base()))
            .send()
            .await
            .map(|r| r.status().is_success())
            .unwrap_or(false)
    }

    /// Starts a browser with remote debugging on our own profile, unless one is already listening.
    async fn ensure_running(&mut self) -> Result<()> {
        if self.alive().await {
            return Ok(());
        }
        // A SeaDive browser may already be open on this profile on another port:
        // Chrome writes the port it listens on into DevToolsActivePort. Use that
        // one, since a second browser on the same profile would only hand off to it.
        if let Ok(text) = std::fs::read_to_string(self.profile.join("DevToolsActivePort")) {
            if let Some(port) = text.lines().next().and_then(|l| l.trim().parse::<u16>().ok()) {
                let old = self.port;
                self.port = port;
                if self.alive().await {
                    tracing::info!("using the SeaDive browser already open on port {port}");
                    return Ok(());
                }
                self.port = old;
            }
        }
        let exe = match &self.exe {
            Some(e) => e.clone(),
            None => find_browser()
                .ok_or_else(|| anyhow!("no Chrome, Edge, Brave or Chromium found; set browser_path in the config"))?,
        };
        std::fs::create_dir_all(&self.profile)?;
        let mut cmd = std::process::Command::new(&exe);
        cmd.arg(format!("--remote-debugging-port={}", self.port))
            .arg(format!("--user-data-dir={}", self.profile.display()))
            .args(["--no-first-run", "--no-default-browser-check", "--window-size=1280,900"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        if self.headless {
            cmd.arg("--headless=new");
        }
        #[cfg(target_os = "linux")]
        if std::env::var("HOME").map(|h| h == "/root").unwrap_or(false) {
            cmd.arg("--no-sandbox");
        }
        cmd.arg("about:blank");
        self.child = Some(cmd.spawn().with_context(|| format!("starting {exe}"))?);
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(15) {
            if self.alive().await {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        bail!(
            "the browser did not open its debugging port {}; if another browser window uses the profile {}, close it and try again",
            self.port,
            self.profile.display()
        )
    }

    async fn connect(&mut self) -> Result<()> {
        if self.ws.is_some() {
            return Ok(());
        }
        self.ensure_running().await?;
        let list: Value = self.http.get(format!("{}/json/list", self.base())).send().await?.json().await?;
        let page = list.as_array().and_then(|a| {
            a.iter()
                .find(|t| t["type"] == "page" && !t["url"].as_str().unwrap_or("").starts_with("devtools://"))
                .cloned()
        });
        let page = match page {
            Some(p) => p,
            None => self.http.put(format!("{}/json/new?about:blank", self.base())).send().await?.json().await?,
        };
        let url =
            page["webSocketDebuggerUrl"].as_str().ok_or_else(|| anyhow!("the browser gave no page to attach to"))?;
        let (ws, _) = tokio_tungstenite::connect_async(url).await.context("attaching to the browser tab")?;
        self.ws = Some(ws);
        Ok(())
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        for attempt in 0..2 {
            self.connect().await?;
            self.next_id += 1;
            let id = self.next_id;
            let msg = json!({"id": id, "method": method, "params": params}).to_string();
            let ws = self.ws.as_mut().unwrap();
            if ws.send(Message::Text(msg.into())).await.is_err() {
                self.ws = None;
                continue;
            }
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                let left = deadline.saturating_duration_since(Instant::now());
                let next = tokio::time::timeout(left, ws.next()).await;
                match next {
                    Err(_) => bail!("the browser did not answer {method} in 30 s"),
                    Ok(None) | Ok(Some(Err(_))) => {
                        self.ws = None;
                        break;
                    }
                    Ok(Some(Ok(Message::Text(t)))) => {
                        let v: Value = serde_json::from_str(t.as_str()).unwrap_or(Value::Null);
                        if v["id"].as_u64() == Some(id) {
                            if let Some(e) = v.get("error") {
                                bail!("{method}: {}", e["message"].as_str().unwrap_or("error"));
                            }
                            return Ok(v["result"].clone());
                        }
                    }
                    Ok(Some(Ok(_))) => {}
                }
            }
            if attempt == 0 {
                tracing::info!("browser tab closed; attaching to another");
            }
        }
        bail!("lost the browser connection")
    }

    async fn eval(&mut self, js: &str) -> Result<Value> {
        let r = self
            .call("Runtime.evaluate", json!({"expression": js, "returnByValue": true, "awaitPromise": true}))
            .await?;
        if let Some(ex) = r.get("exceptionDetails") {
            bail!("page script error: {}", ex["exception"]["description"].as_str().unwrap_or("unknown"));
        }
        Ok(r["result"]["value"].clone())
    }

    async fn wait_loaded(&mut self) {
        let t = Instant::now();
        tokio::time::sleep(Duration::from_millis(120)).await;
        while t.elapsed() < Duration::from_secs(15) {
            if let Ok(v) = self.eval("document.readyState").await {
                if v == "complete" || (v == "interactive" && t.elapsed() > Duration::from_secs(3)) {
                    return;
                }
            }
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
    }

    pub async fn open(&mut self, url: &str) -> Result<String> {
        let url =
            if url.contains("://") || url.starts_with("about:") { url.to_string() } else { format!("https://{url}") };
        self.call("Page.navigate", json!({"url": url})).await?;
        self.wait_loaded().await;
        self.eval(CLEAR_MARKS).await.ok();
        let title = self.eval("document.title").await.unwrap_or(Value::Null);
        Ok(format!("opened {url}: {}", title.as_str().unwrap_or("")))
    }

    /// Title, address, numbered controls and the visible text.
    pub async fn read(&mut self, max_text: usize) -> Result<String> {
        let v = self.eval(READ_JS).await?;
        let v: Value = serde_json::from_str(v.as_str().unwrap_or("{}"))?;
        let mut s = format!("page: {}\nurl: {}\n", v["title"].as_str().unwrap_or(""), v["url"].as_str().unwrap_or(""));
        let controls: Vec<&str> =
            v["controls"].as_array().map(|a| a.iter().filter_map(|c| c.as_str()).collect()).unwrap_or_default();
        s.push_str(&format!(
            "controls ({}; use browser_click \"[N]\" or browser_type \"[N]\" \"text\"):\n",
            controls.len()
        ));
        for c in controls {
            s.push_str(c);
            s.push('\n');
        }
        s.push_str("text:\n");
        s.push_str(&crate::tools::clip(v["text"].as_str().unwrap_or(""), max_text));
        Ok(s)
    }

    /// Finds a target without acting: `[N]` from browser_read, a CSS selector, or visible text.
    pub async fn locate(&mut self, target: &str) -> Result<Located> {
        let js = format!("{LOCATE_JS}({})", serde_json::to_string(target)?);
        let v = self.eval(&js).await?;
        let v: Value = serde_json::from_str(v.as_str().unwrap_or("{}"))?;
        if v["ok"] != true {
            bail!("{}", v["error"].as_str().unwrap_or("not found"));
        }
        Ok(Located {
            desc: v["desc"].as_str().unwrap_or("").to_string(),
            x: v["x"].as_f64().unwrap_or(0.0),
            y: v["y"].as_f64().unwrap_or(0.0),
        })
    }

    async fn mouse_click(&mut self, x: f64, y: f64) -> Result<()> {
        self.call("Input.dispatchMouseEvent", json!({"type": "mouseMoved", "x": x, "y": y})).await?;
        for t in ["mousePressed", "mouseReleased"] {
            self.call(
                "Input.dispatchMouseEvent",
                json!({"type": t, "x": x, "y": y, "button": "left", "clickCount": 1}),
            )
            .await?;
        }
        Ok(())
    }

    pub async fn click(&mut self, at: &Located) -> Result<String> {
        self.mouse_click(at.x, at.y).await?;
        tokio::time::sleep(Duration::from_millis(150)).await;
        self.wait_loaded().await;
        Ok(format!("clicked {}", at.desc))
    }

    pub async fn press_enter(&mut self) -> Result<()> {
        let base = json!({"key": "Enter", "code": "Enter", "windowsVirtualKeyCode": 13, "nativeVirtualKeyCode": 13});
        let mut down = base.clone();
        down["type"] = json!("keyDown");
        down["text"] = json!("\r");
        let mut up = base;
        up["type"] = json!("keyUp");
        self.call("Input.dispatchKeyEvent", down).await?;
        self.call("Input.dispatchKeyEvent", up).await?;
        Ok(())
    }

    /// Clicks the field, replaces its text and optionally presses Enter.
    pub async fn type_into(&mut self, at: &Located, text: &str, enter: bool) -> Result<String> {
        self.mouse_click(at.x, at.y).await?;
        self.eval("(() => { const e = document.activeElement; if (e && e.select) e.select(); else if (e && e.isContentEditable) document.execCommand('selectAll'); })()")
            .await
            .ok();
        self.call("Input.insertText", json!({"text": text})).await?;
        if enter {
            self.press_enter().await?;
            tokio::time::sleep(Duration::from_millis(150)).await;
            self.wait_loaded().await;
        }
        Ok(format!("typed into {}{}", at.desc, if enter { " and pressed Enter" } else { "" }))
    }

    /// The page address and whether a text field has the focus there.
    pub async fn focus(&mut self) -> Result<PageFocus> {
        let v = self
            .eval(
                "(() => { const e = document.activeElement; const t = e && (e.tagName || '').toLowerCase(); \
                 const editable = !!e && (t === 'textarea' || e.isContentEditable || (t === 'input' && !['button','submit','checkbox','radio','file','hidden','image','reset','range','color'].includes((e.type||'').toLowerCase()))); \
                 return { url: location.href, editable, password: !!e && (e.type||'').toLowerCase() === 'password', focused: document.hasFocus() }; })()",
            )
            .await?;
        Ok(PageFocus {
            url: v["url"].as_str().unwrap_or("").to_string(),
            editable: v["editable"].as_bool().unwrap_or(false),
            password: v["password"].as_bool().unwrap_or(false),
            focused: v["focused"].as_bool().unwrap_or(false),
        })
    }

    /// Types into the focused field of the page. Used for saved values, which
    /// then reach exactly the page whose address was checked.
    pub async fn insert_focused(&mut self, text: &str, enter: bool) -> Result<()> {
        self.call("Input.insertText", json!({"text": text})).await?;
        if enter {
            self.press_enter().await?;
            tokio::time::sleep(Duration::from_millis(150)).await;
            self.wait_loaded().await;
        }
        Ok(())
    }

    /// A picture of the page, for background mode.
    pub async fn screenshot(&mut self) -> Result<Vec<u8>> {
        let r = self.call("Page.captureScreenshot", json!({"format": "jpeg", "quality": 85})).await?;
        let data = r["data"].as_str().ok_or_else(|| anyhow::anyhow!("the browser sent no picture"))?;
        use base64::Engine as _;
        Ok(base64::engine::general_purpose::STANDARD.decode(data)?)
    }

    pub fn is_headless(&self) -> bool {
        self.headless
    }

    pub async fn back(&mut self) -> Result<String> {
        self.eval("history.back()").await?;
        tokio::time::sleep(Duration::from_millis(200)).await;
        self.wait_loaded().await;
        let url = self.eval("location.href").await.unwrap_or(Value::Null);
        Ok(format!("went back to {}", url.as_str().unwrap_or("")))
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        // The browser window we started stays open for the person; only the
        // handle is dropped. Headless ones are closed.
        if self.headless {
            if let Some(c) = self.child.as_mut() {
                let _ = c.kill();
            }
        }
    }
}

/// Finds Chrome, Edge, Brave or Chromium.
#[derive(Debug, Clone)]
pub struct PageFocus {
    pub url: String,
    pub editable: bool,
    pub password: bool,
    pub focused: bool,
}

pub fn find_browser() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        let mut c = Vec::new();
        for var in ["ProgramFiles", "ProgramFiles(x86)", "LocalAppData"] {
            if let Ok(base) = std::env::var(var) {
                for rel in [
                    r"Google\Chrome\Application\chrome.exe",
                    r"Microsoft\Edge\Application\msedge.exe",
                    r"BraveSoftware\Brave-Browser\Application\brave.exe",
                    r"Chromium\Application\chrome.exe",
                ] {
                    c.push(PathBuf::from(&base).join(rel));
                }
            }
        }
        return c.into_iter().find(|p| p.exists()).map(|p| p.display().to_string());
    }
    #[cfg(target_os = "macos")]
    {
        return [
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
            "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
            "/Applications/Chromium.app/Contents/MacOS/Chromium",
        ]
        .iter()
        .find(|p| std::path::Path::new(p).exists())
        .map(|p| p.to_string());
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let path = std::env::var_os("PATH")?;
        for name in
            ["google-chrome", "google-chrome-stable", "chromium", "chromium-browser", "microsoft-edge", "brave-browser"]
        {
            for dir in std::env::split_paths(&path) {
                let p = dir.join(name);
                if p.is_file() {
                    return Some(p.display().to_string());
                }
            }
        }
        None
    }
}
