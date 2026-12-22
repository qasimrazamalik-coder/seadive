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
    /// The tab in use.
    tab: Option<String>,
    dialog_rule: DialogRule,
    /// Pop-ups the page showed since the last command, for the model.
    dialogs: Vec<String>,
}

/// What a target resolved to, before anything is clicked.
#[derive(Debug, Clone)]
pub struct Located {
    pub desc: String,
    pub x: f64,
    pub y: f64,
}

/// Shared page helpers. The walk goes through open shadow roots and frames of
/// the same site, where many modern pages keep their buttons and fields.
const LIB_JS: &str = r#"
const roots = (() => { const out = [];
  const walk = (root, depth) => { out.push(root); if (depth > 8) return;
    for (const e of root.querySelectorAll('*')) {
      if (e.shadowRoot) walk(e.shadowRoot, depth + 1);
      if (e.tagName === 'IFRAME' || e.tagName === 'FRAME') { let d = null; try { d = e.contentDocument; } catch (_) {} if (d && d.documentElement) walk(d, depth + 1); }
    } };
  walk(document, 0); return out; })();
const all = sel => roots.flatMap(r => Array.from(r.querySelectorAll(sel)));
const norm = s => (s || '').replace(/\s+/g, ' ').trim();
const secret = e => e.type === 'password' || /one-time-code|cc-number|cc-csc/.test(e.autocomplete || '');
const labelOf = e => { try { const l = e.labels && e.labels[0]; if (!l) return ''; const c = l.cloneNode(true); c.querySelectorAll('select,textarea,script,style').forEach(x => x.remove()); return c.textContent; } catch (_) { return ''; } };
const byId = e => { const id = e.getAttribute('aria-labelledby'); if (!id) return ''; const r = e.getRootNode(); return id.split(/\s+/).map(i => { const x = r.getElementById && r.getElementById(i); return x ? x.innerText : ''; }).join(' '); };
const isField = e => /^(INPUT|TEXTAREA|SELECT)$/.test(e.tagName);
const name = e => norm(e.getAttribute('aria-label') || byId(e) || (isField(e) ? labelOf(e) : e.innerText) || e.placeholder || e.title || (e.tagName === 'INPUT' && /^(submit|button|reset)$/.test(e.type) ? e.value : '') || e.name || e.alt || (e.querySelector && e.querySelector('img[alt]') ? e.querySelector('img[alt]').alt : '') || e.getAttribute('href') || '');
const vis = e => { const r = e.getBoundingClientRect(); const s = e.ownerDocument.defaultView.getComputedStyle(e);
  return r.width > 1 && r.height > 1 && s.visibility !== 'hidden' && s.display !== 'none'; };
const abs = e => { const r = e.getBoundingClientRect(); let x = r.left, y = r.top, w = e.ownerDocument.defaultView;
  while (w && w.frameElement) { const f = w.frameElement, q = f.getBoundingClientRect(); x += q.left + f.clientLeft; y += q.top + f.clientTop; w = f.ownerDocument.defaultView; }
  return { x: x + r.width / 2, y: y + r.height / 2 }; };
const kind = e => { const t = e.tagName.toLowerCase(); return t === 'input' ? 'input:' + (e.type || 'text') : t; };
const state = e => { const s = [];
  if (e.disabled || e.getAttribute('aria-disabled') === 'true') s.push('disabled');
  if (e.type === 'checkbox' || e.type === 'radio') s.push(e.checked ? 'checked' : 'not checked');
  else if (e.getAttribute('aria-checked')) s.push('checked=' + e.getAttribute('aria-checked'));
  if (e.getAttribute('aria-expanded')) s.push(e.getAttribute('aria-expanded') === 'true' ? 'open' : 'closed');
  if (e.tagName === 'SELECT') { s.push('chosen "' + norm(e.selectedOptions[0] ? e.selectedOptions[0].text : '') + '"'); s.push('options: ' + Array.from(e.options).slice(0, 12).map(o => norm(o.text)).join(' | ')); }
  else if (isField(e) && !/^(checkbox|radio|submit|button|file|image|reset)$/.test(e.type) && e.value) s.push(secret(e) ? 'filled' : 'value "' + norm(e.value).slice(0, 60) + '"');
  return s.length ? ' (' + s.join(', ') + ')' : ''; };
const deepActive = () => { let e = document.activeElement;
  for (let i = 0; e && i < 12; i++) { if (e.shadowRoot && e.shadowRoot.activeElement) { e = e.shadowRoot.activeElement; continue; }
    if (e.tagName === 'IFRAME' || e.tagName === 'FRAME') { let d = null; try { d = e.contentDocument; } catch (_) {} if (d && d.activeElement && d.activeElement !== d.body) { e = d.activeElement; continue; } }
    break; }
  return e; };
const find = t => { const m = t.match(/^\[?(\d+)\]?$/);
  if (m) return all('[data-seadive="' + m[1] + '"]')[0] || null;
  let el = null; try { for (const r of roots) { el = r.querySelector(t); if (el) break; } } catch (_) { el = null; }
  if (!el) { const want = norm(t).toLowerCase(); const low = e => name(e).toLowerCase();
    const c = all('a,button,input,textarea,select,summary,label,[role],[contenteditable],[onclick]').filter(vis);
    el = c.find(e => low(e) === want) || c.find(e => low(e).startsWith(want)) || c.find(e => low(e).includes(want)) || null;
    if (el && el.tagName === 'LABEL' && el.control) el = el.control; }
  return el; };
"#;

const CLEAR_MARKS: &str = "all('[data-seadive]').forEach(e => e.removeAttribute('data-seadive'));";

const READ_JS: &str = r#"
all('[data-seadive]').forEach(e => e.removeAttribute('data-seadive'));
const sel = 'a[href],button,input:not([type=hidden]),textarea,select,summary,[role=button],[role=link],[role=tab],[role=menuitem],[role=checkbox],[role=radio],[role=switch],[role=option],[role=combobox],[role=searchbox],[role=textbox],[contenteditable=""],[contenteditable=true]';
const found = all(sel).filter(e => vis(e) || e.type === 'file');
const inView = e => { const p = abs(e); return p.y > -50 && p.y < innerHeight + 50; };
// What is in view comes first, so a long page never pushes it off the list.
const els = found.filter(inView).concat(found.filter(e => !inView(e))).slice(0, 160);
const controls = els.map((e, i) => { e.setAttribute('data-seadive', String(i + 1)); return `[${i + 1}] ${kind(e)} "${name(e).slice(0, 80)}"${state(e)}`; });
const text = roots.map(r => r.body ? r.body.innerText : (r.host ? Array.from(r.children).map(c => c.innerText || '').join('\n') : '')).join('\n').replace(/\n{3,}/g, '\n\n').trim();
const foreign = all('iframe').filter(f => { try { return !f.contentDocument; } catch (_) { return true; } }).filter(vis).map(f => f.src).filter(Boolean).slice(0, 6);
const h = document.documentElement;
return JSON.stringify({ title: document.title, url: location.href, controls, more: found.length - els.length, text, foreign,
  scroll: h.scrollHeight > innerHeight + 4 ? Math.round(100 * (scrollY + innerHeight) / h.scrollHeight) : 100 });
"#;

const LOCATE_JS: &str = r#"
const el = find(T);
if (!el) return JSON.stringify({ ok: false, error: 'nothing on the page matches ' + T + '; run browser_read for the numbered list' });
el.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' });
const p = abs(el);
return JSON.stringify({ ok: true, desc: `${kind(el)} "${name(el).slice(0, 60)}"`, x: p.x, y: p.y });
"#;

fn page_js(body: &str) -> String {
    format!("(() => {{ {LIB_JS} {body} }})()")
}

fn page_js_for(target: &str, body: &str) -> Result<String> {
    Ok(page_js(&format!("const T = {}; {body}", serde_json::to_string(target)?)))
}

/// Decides whether a pop-up question of the page ("Leave site?", "Delete?") is accepted.
pub type DialogRule = std::sync::Arc<dyn Fn(&str) -> bool + Send + Sync>;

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
            tab: None,
            dialog_rule: std::sync::Arc::new(|_| false),
            dialogs: Vec::new(),
        }
    }

    pub fn set_dialog_rule(&mut self, rule: DialogRule) {
        self.dialog_rule = rule;
    }

    /// What pop-ups said and how they were answered, once.
    pub fn take_dialogs(&mut self) -> Vec<String> {
        std::mem::take(&mut self.dialogs)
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

    /// The open tabs: id, title, address, debugger address.
    async fn pages(&self) -> Result<Vec<(String, String, String, String)>> {
        let list: Value = self.http.get(format!("{}/json/list", self.base())).send().await?.json().await?;
        let g = |t: &Value, k: &str| t[k].as_str().unwrap_or("").to_string();
        Ok(list
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| t["type"] == "page" && !g(t, "url").starts_with("devtools://"))
            .map(|t| (g(t, "id"), g(t, "title"), g(t, "url"), g(t, "webSocketDebuggerUrl")))
            .collect())
    }

    async fn connect(&mut self) -> Result<()> {
        if self.ws.is_some() {
            return Ok(());
        }
        self.ensure_running().await?;
        let pages = self.pages().await?;
        let page = pages.iter().find(|p| Some(&p.0) == self.tab.as_ref()).or(pages.first()).cloned();
        let page = match page {
            Some(p) => p,
            None => {
                let t: Value =
                    self.http.put(format!("{}/json/new?about:blank", self.base())).send().await?.json().await?;
                let g = |k: &str| t[k].as_str().unwrap_or("").to_string();
                (g("id"), g("title"), g("url"), g("webSocketDebuggerUrl"))
            }
        };
        if page.3.is_empty() {
            bail!("the browser gave no page to attach to");
        }
        let (mut ws, _) = tokio_tungstenite::connect_async(&page.3).await.context("attaching to the browser tab")?;
        // Page events tell us about pop-ups, which would otherwise freeze every call.
        ws.send(Message::Text(json!({"id": 0, "method": "Page.enable"}).to_string().into())).await?;
        self.ws = Some(ws);
        self.tab = Some(page.0);
        Ok(())
    }

    /// Answers an alert / confirm / prompt the page opened.
    async fn on_dialog(&mut self, params: &Value) {
        let text = params["message"].as_str().unwrap_or("").to_string();
        let kind = params["type"].as_str().unwrap_or("alert");
        // An alert only informs, and "leave this page?" follows from our own navigation.
        let accept = matches!(kind, "alert" | "beforeunload") || (kind == "confirm" && (self.dialog_rule)(&text));
        if let Some(ws) = self.ws.as_mut() {
            let m = json!({"id": 0, "method": "Page.handleJavaScriptDialog", "params": {"accept": accept}});
            let _ = ws.send(Message::Text(m.to_string().into())).await;
        }
        self.dialogs.push(format!(
            "the page showed a pop-up ({kind}): \"{}\"; it was {}",
            crate::tools::clip(&text, 300),
            if accept { "accepted" } else { "dismissed" }
        ));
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
                let Some(ws) = self.ws.as_mut() else { break };
                let next = tokio::time::timeout(left, ws.next()).await;
                match next {
                    Err(_) => bail!("the browser did not answer {method} in 30 s"),
                    Ok(None) | Ok(Some(Err(_))) => {
                        self.ws = None;
                        break;
                    }
                    Ok(Some(Ok(Message::Text(t)))) => {
                        let v: Value = serde_json::from_str(t.as_str()).unwrap_or(Value::Null);
                        if v["method"] == "Page.javascriptDialogOpening" {
                            let params = v["params"].clone();
                            self.on_dialog(&params).await;
                            continue;
                        }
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
        self.eval(&page_js(CLEAR_MARKS)).await.ok();
        let title = self.eval("document.title").await.unwrap_or(Value::Null);
        Ok(format!("opened {url}: {}", title.as_str().unwrap_or("")))
    }

    /// Title, address, numbered controls and the visible text.
    pub async fn read(&mut self, max_text: usize) -> Result<String> {
        let v = self.eval(&page_js(READ_JS)).await?;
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
        if let Some(n) = v["more"].as_u64().filter(|n| *n > 0) {
            s.push_str(&format!("({n} more controls further down are not listed)\n"));
        }
        for f in v["foreign"].as_array().into_iter().flatten().filter_map(|f| f.as_str()) {
            s.push_str(&format!(
                "(a frame from another site is not readable here: {}; use screen commands for it)\n",
                crate::tools::clip(f, 120)
            ));
        }
        if let Some(p) = v["scroll"].as_u64().filter(|p| *p < 100) {
            s.push_str(&format!("(scrolled to {p}% of the page; browser_scroll down shows more)\n"));
        }
        s.push_str("text:\n");
        s.push_str(&crate::tools::clip(v["text"].as_str().unwrap_or(""), max_text));
        Ok(s)
    }

    /// Finds a target without acting: `[N]` from browser_read, a CSS selector, or visible text.
    pub async fn locate(&mut self, target: &str) -> Result<Located> {
        let v = self.eval(&page_js_for(target, LOCATE_JS)?).await?;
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
        let before: Vec<String> = self.pages().await.unwrap_or_default().into_iter().map(|p| p.0).collect();
        self.mouse_click(at.x, at.y).await?;
        tokio::time::sleep(Duration::from_millis(120)).await;
        // A link may open a new tab: follow it, as a person's eyes would.
        let new = self.pages().await.unwrap_or_default().into_iter().find(|p| !before.contains(&p.0));
        if let Some(p) = new.filter(|_| !before.is_empty()) {
            self.attach(&p.0).await?;
            self.wait_loaded().await;
            let url = self.eval("location.href").await.unwrap_or(Value::Null);
            return Ok(format!("clicked {}; it opened a new tab, now in use: {}", at.desc, url.as_str().unwrap_or("")));
        }
        self.wait_loaded().await;
        Ok(format!("clicked {}", at.desc))
    }

    async fn attach(&mut self, tab: &str) -> Result<()> {
        self.ws = None;
        self.tab = Some(tab.to_string());
        self.http.get(format!("{}/json/activate/{tab}", self.base())).send().await.ok();
        self.connect().await
    }

    pub async fn tabs(&mut self) -> Result<String> {
        self.connect().await?;
        let pages = self.pages().await?;
        let mut s = format!("{} tab(s):\n", pages.len());
        for (i, p) in pages.iter().enumerate() {
            let here = if Some(&p.0) == self.tab.as_ref() { " (in use)" } else { "" };
            s.push_str(&format!("{} \"{}\" {}{here}\n", i + 1, p.1, p.2));
        }
        Ok(s)
    }

    /// A tab by its number in `tabs`, `new` or `close`.
    pub async fn tab(&mut self, which: &str) -> Result<String> {
        self.connect().await?;
        match which {
            "new" => {
                let t: Value =
                    self.http.put(format!("{}/json/new?about:blank", self.base())).send().await?.json().await?;
                self.attach(t["id"].as_str().unwrap_or("")).await?;
            }
            "close" => {
                let gone = self.tab.clone().unwrap_or_default();
                if self.pages().await?.len() < 2 {
                    bail!("this is the only tab");
                }
                self.http.get(format!("{}/json/close/{gone}", self.base())).send().await?;
                tokio::time::sleep(Duration::from_millis(150)).await;
                let next = self.pages().await?.into_iter().map(|p| p.0).find(|id| *id != gone);
                self.attach(&next.ok_or_else(|| anyhow!("no tab left"))?).await?;
            }
            n => {
                let pages = self.pages().await?;
                let i: usize = n.parse().unwrap_or(0);
                let p = i.checked_sub(1).and_then(|i| pages.get(i)).ok_or_else(|| anyhow!("there is no tab {n}"))?;
                self.attach(&p.0.clone()).await?;
            }
        }
        self.tabs().await
    }

    /// Chooses an option by its text (or value), and tells the page.
    pub async fn select(&mut self, target: &str, option: &str) -> Result<String> {
        let body = format!(
            r#"const W = {}; const e = find(T); if (!e) return 'ERR nothing on the page matches ' + T;
            if (e.tagName !== 'SELECT') return 'ERR that is not a drop-down list; click it and then click the option';
            const o = Array.from(e.options), w = norm(W).toLowerCase(), t = x => norm(x.text).toLowerCase();
            const hit = o.find(x => t(x) === w) || o.find(x => x.value.toLowerCase() === w) || o.find(x => t(x).includes(w));
            if (!hit) return 'ERR no such option; there are: ' + o.slice(0, 40).map(x => norm(x.text)).join(' | ');
            const set = Object.getOwnPropertyDescriptor(e.ownerDocument.defaultView.HTMLSelectElement.prototype, 'value').set; set.call(e, hit.value); hit.selected = true;
            e.dispatchEvent(new Event('input', {{ bubbles: true }})); e.dispatchEvent(new Event('change', {{ bubbles: true }}));
            return 'chose "' + norm(hit.text) + '" in ' + name(e).slice(0, 60);"#,
            serde_json::to_string(option)?
        );
        let v = self.eval(&page_js_for(target, &body)?).await?;
        let s = v.as_str().unwrap_or("").to_string();
        match s.strip_prefix("ERR ") {
            Some(e) => bail!("{e}"),
            None => Ok(s),
        }
    }

    /// Gives a file to a file field, without the system's file dialog.
    pub async fn upload(&mut self, target: &str, path: &std::path::Path) -> Result<String> {
        if !path.is_file() {
            bail!("{} is not a file", path.display());
        }
        let body = r#"let e = find(T); if (e && !(e.tagName === 'INPUT' && e.type === 'file')) e = (e.querySelector && e.querySelector('input[type=file]')) || (e.control && e.control.type === 'file' ? e.control : null);
            return e || all('input[type=file]')[0] || null;"#;
        let r = self.call("Runtime.evaluate", json!({"expression": page_js_for(target, body)?})).await?;
        let id = r["result"]["objectId"].as_str().ok_or_else(|| anyhow!("no file field on this page"))?.to_string();
        let full = std::fs::canonicalize(path)?.to_string_lossy().trim_start_matches(r"\\?\").to_string();
        self.call("DOM.setFileInputFiles", json!({"files": [full], "objectId": id})).await?;
        self.wait_loaded().await;
        Ok(format!("put {} into the file field", path.display()))
    }

    pub async fn scroll(&mut self, dx: i32, dy: i32) -> Result<String> {
        let js = page_js(&format!(
            r#"const big = [document.scrollingElement, ...all('*').filter(e => e.scrollHeight > e.clientHeight + 40 && e.clientHeight > 200 && /auto|scroll/.test(e.ownerDocument.defaultView.getComputedStyle(e).overflowY))].filter(Boolean);
            const can = e => ({dy} > 0 ? e.scrollTop + e.clientHeight < e.scrollHeight - 2 : e.scrollTop > 2) || {dx} !== 0;
            const e = big.find(can); if (!e) return 'already at the ' + ({dy} > 0 ? 'bottom' : 'top');
            e.scrollBy({{ left: {dx} * innerWidth * .8, top: {dy} * Math.min(e.clientHeight, innerHeight) * .8, behavior: 'instant' }});
            return 'scrolled to ' + Math.round(100 * (e.scrollTop + e.clientHeight) / e.scrollHeight) + '% of the page';"#
        ));
        let v = self.eval(&js).await?;
        tokio::time::sleep(Duration::from_millis(250)).await; // lets lazy content start loading
        Ok(v.as_str().unwrap_or("").to_string())
    }

    /// Presses a named key, with modifiers: `escape`, `arrowdown`, `ctrl+a`.
    pub async fn press(&mut self, chord: &str) -> Result<String> {
        let keys = crate::desk::split_chord(chord);
        let (last, mods) = keys.split_last().ok_or_else(|| anyhow!("no key"))?;
        let m: u32 = mods
            .iter()
            .map(|k| match k.as_str() {
                "alt" => 1,
                "ctrl" => 2,
                "cmd" => 4,
                "shift" => 8,
                _ => 0,
            })
            .sum();
        let (key, code, vk) = match last.as_str() {
            "enter" => ("Enter".to_string(), "Enter".to_string(), 13),
            "escape" => ("Escape".into(), "Escape".into(), 27),
            "tab" => ("Tab".into(), "Tab".into(), 9),
            "backspace" => ("Backspace".into(), "Backspace".into(), 8),
            "delete" => ("Delete".into(), "Delete".into(), 46),
            "space" => (" ".into(), "Space".into(), 32),
            "up" | "arrowup" => ("ArrowUp".into(), "ArrowUp".into(), 38),
            "down" | "arrowdown" => ("ArrowDown".into(), "ArrowDown".into(), 40),
            "left" | "arrowleft" => ("ArrowLeft".into(), "ArrowLeft".into(), 37),
            "right" | "arrowright" => ("ArrowRight".into(), "ArrowRight".into(), 39),
            "pageup" => ("PageUp".into(), "PageUp".into(), 33),
            "pagedown" => ("PageDown".into(), "PageDown".into(), 34),
            "home" => ("Home".into(), "Home".into(), 36),
            "end" => ("End".into(), "End".into(), 35),
            k if k.len() == 1 && k.is_ascii() => {
                let c = k.chars().next().unwrap();
                (k.to_string(), format!("Key{}", c.to_ascii_uppercase()), c.to_ascii_uppercase() as u32)
            }
            k => bail!("unknown key {k:?}"),
        };
        if last == "enter" && m == 0 {
            self.press_enter().await?;
        } else {
            let mut down =
                json!({"type": "rawKeyDown", "key": key, "code": code, "windowsVirtualKeyCode": vk, "modifiers": m});
            if m & !8 == 0 && key.chars().count() == 1 {
                down["type"] = json!("keyDown");
                down["text"] = json!(key);
            }
            if last == "a" && m & 6 != 0 {
                down["commands"] = json!(["selectAll"]);
            }
            self.call("Input.dispatchKeyEvent", down).await?;
            let up = json!({"type": "keyUp", "key": key, "code": code, "windowsVirtualKeyCode": vk, "modifiers": m});
            self.call("Input.dispatchKeyEvent", up).await?;
        }
        self.wait_loaded().await;
        Ok(format!("pressed {chord} in the page"))
    }

    /// Waits until the text is on the page, up to `secs`.
    pub async fn wait_for(&mut self, text: &str, secs: u64) -> Result<String> {
        let js = page_js_for(
            text,
            "const w = norm(T).toLowerCase(); return roots.some(r => norm(r.body ? r.body.innerText : r.textContent).toLowerCase().includes(w));",
        )?;
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(secs) {
            if self.eval(&js).await.unwrap_or(Value::Null) == true {
                return Ok(format!("{text:?} is on the page after {:.1} s", t.elapsed().as_secs_f32()));
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        bail!("{text:?} did not appear on the page within {secs} s")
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
        self.eval(&page_js("const e = deepActive(); if (e && e.select) e.select(); else if (e && e.isContentEditable) e.ownerDocument.execCommand('selectAll');"))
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
        let js = page_js(
            r#"const e = deepActive(); const t = e ? e.tagName.toLowerCase() : '';
            const editable = !!e && (t === 'textarea' || e.isContentEditable || (t === 'input' && !['button','submit','checkbox','radio','file','hidden','image','reset','range','color'].includes((e.type || '').toLowerCase())));
            const own = e ? e.ownerDocument.location.href : ''; const url = /^(https?|file):/.test(own) ? own : location.href;
            return { url, editable, password: !!e && (e.type || '').toLowerCase() === 'password', focused: document.hasFocus() };"#,
        );
        let v = self.eval(&js).await?;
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
