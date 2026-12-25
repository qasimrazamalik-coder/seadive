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
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::line::{self, Line};

pub struct Browser {
    pub port: u16,
    pub headless: bool,
    pub exe: Option<String>,
    pub profile: PathBuf,
    line: Option<Arc<Line>>,
    /// The attached tab: its session and the pop-ups it shows.
    session: Option<(String, UnboundedReceiver<Value>)>,
    /// The signed-in profile is in use by another SeaDive program.
    apart: bool,
    /// The tab in use.
    tab: Option<String>,
    /// Hidden browsers are shared by all background tasks, so each keeps to the
    /// tabs it opened itself.
    mine: Vec<String>,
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
const els = found.filter(inView).concat(found.filter(e => !inView(e))).slice(0, 1200);
// The part of the page a control belongs to: its menu, form, dialog or last heading.
const heads = all('h1,h2,h3,legend,caption').filter(vis).map(e => ({ y: abs(e).y, t: norm(e.innerText).slice(0, 60) })).filter(h => h.t).sort((a, b) => a.y - b.y);
const place = e => { const p = e.closest('[role=dialog],dialog,nav,[role=navigation],header,footer,aside,form[aria-label],form[name]');
  const n = p ? norm(p.getAttribute('aria-label') || p.getAttribute('name') || '') : '';
  if (p) { const t = p.tagName.toLowerCase(); const k = /dialog/.test(t + p.getAttribute('role')) ? 'pop-up' : (t === 'nav' || p.getAttribute('role') === 'navigation') ? 'menu' : t === 'header' ? 'top of page' : t === 'footer' ? 'bottom of page' : t === 'aside' ? 'side' : 'form'; return k + (n ? ' ' + n.slice(0, 40) : ''); }
  const y = abs(e).y; let h = null; for (const x of heads) { if (x.y <= y + 4) h = x; else break; } return h ? h.t : ''; };
// Forty links that all say the same thing help nobody: say how many there are.
const seen = new Map();
const controls = els.map((e, i) => { e.setAttribute('data-seadive', String(i + 1)); const t = `${kind(e)} "${name(e).slice(0, 80)}"${state(e)}`; seen.set(t, (seen.get(t) || 0) + 1); return [seen.get(t) > 3 && e.tagName === 'A' ? '' : place(e), `[${i + 1}] ${t}`, seen.get(t) > 3 && e.tagName === 'A']; }).filter(c => !c[2]).map(c => [c[0], c[1]]);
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
window.__sd_at = el;
const p = abs(el);
return JSON.stringify({ ok: true, desc: `${kind(el)} "${name(el).slice(0, 60)}"`, x: p.x, y: p.y });
"#;

fn page_js(body: &str) -> String {
    format!("(() => {{ {LIB_JS} {body} }})()")
}

fn page_js_for(target: &str, body: &str) -> Result<String> {
    Ok(page_js(&format!("const T = {}; {body}", serde_json::to_string(target)?)))
}

/// Two tasks that start together must not start two browsers, and one that ends
/// must not close the browser under one that is just starting.
static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Tabs in use by this program. In the hidden browser, any other tab was left by
/// a SeaDive that was closed in the middle of a task.
static IN_USE: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// The empty page of a tab in use; the one a browser starts with has no name.
const BLANK: &str = "about:blank#seadive";

/// Decides whether a pop-up question of the page ("Leave site?", "Delete?") is accepted.
pub type DialogRule = std::sync::Arc<dyn Fn(&str) -> bool + Send + Sync>;

impl Browser {
    pub fn new(port: u16, headless: bool, exe: Option<String>, profile: PathBuf) -> Self {
        Self {
            port,
            headless,
            exe,
            profile,
            line: None,
            session: None,
            apart: false,
            tab: None,
            mine: Vec::new(),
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

    /// The line, when the browser is still there.
    fn open_line(&self) -> Option<Arc<Line>> {
        self.line.clone().filter(|l| l.alive()).or_else(|| line::open_line(&self.profile))
    }

    /// The line to the browser on our own profile, starting it when needed.
    async fn ensure_running(&mut self) -> Result<Arc<Line>> {
        if let Some(l) = self.line.clone().filter(|l| l.alive()) {
            return Ok(l);
        }
        let exe = match &self.exe {
            Some(e) => e.clone(),
            None => find_browser()
                .ok_or_else(|| anyhow!("no Chrome, Edge, Brave or Chromium found; set browser_path in the config"))?,
        };
        let start = line::Start { exe: &exe, profile: &self.profile, headless: self.headless, port: self.port };
        let (l, profile) = line::get(start).await?;
        if profile != self.profile && !self.apart {
            self.apart = true;
            self.dialogs.push("another SeaDive program is using the signed-in browser, so this one is a separate browser and not signed in anywhere".into());
        }
        self.line = Some(l.clone());
        Ok(l)
    }

    /// The open tabs: id, title, address.
    async fn pages(&self) -> Result<Vec<(String, String, String)>> {
        let l = self.open_line().ok_or_else(|| anyhow!("the browser was closed"))?;
        let list = l.ask("Target.getTargets", json!({})).await?;
        let g = |t: &Value, k: &str| t[k].as_str().unwrap_or("").to_string();
        let mut pages: Vec<_> = list["targetInfos"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| t["type"] == "page" && !g(t, "url").starts_with("devtools://"))
            .map(|t| (g(t, "targetId"), g(t, "title"), g(t, "url")))
            .filter(|p| !self.headless || self.mine.contains(&p.0))
            .collect();
        // Those this task opened, in the order it opened them.
        pages.sort_by_key(|p| self.mine.iter().position(|m| *m == p.0).map_or(0, |i| i + 1));
        Ok(pages)
    }

    async fn new_tab(&mut self, l: &Line) -> Result<String> {
        let t = l.ask("Target.createTarget", json!({"url": BLANK})).await?;
        let id = t["targetId"].as_str().ok_or_else(|| anyhow!("the browser gave no page to attach to"))?.to_string();
        self.mine.push(id.clone());
        IN_USE.lock().unwrap().push(id.clone());
        Ok(id)
    }

    async fn connect(&mut self) -> Result<()> {
        if self.session.is_some() && self.line.as_ref().is_some_and(|l| l.alive()) {
            return Ok(());
        }
        self.session = None;
        let _one = ONE.lock().await;
        let l = self.ensure_running().await?;
        let pages = self.pages().await?;
        let page = pages.iter().find(|p| Some(&p.0) == self.tab.as_ref()).or(pages.first()).map(|p| p.0.clone());
        let page = match page {
            Some(p) => p,
            None => self.new_tab(&l).await?,
        };
        let a = l.ask("Target.attachToTarget", json!({"targetId": page, "flatten": true})).await;
        let a = a.context("attaching to the browser tab")?;
        let session = a["sessionId"].as_str().ok_or_else(|| anyhow!("no session for the tab"))?.to_string();
        let events = l.listen(&session);
        // Page events tell us about pop-ups, which would otherwise freeze every call.
        l.send(Some(&session), "Page.enable", json!({}))?;
        if self.headless {
            // Pages behave as if they were in front, whichever tab is.
            let on = l.send(Some(&session), "Emulation.setFocusEmulationEnabled", json!({"enabled": true}))?;
            // Going to a page while this is still under way crashes the tab.
            let _ = tokio::time::timeout(Duration::from_secs(5), on).await;
        }
        self.session = Some((session, events));
        self.tab = Some(page);
        Ok(())
    }

    /// Lets go of the tab; it stays open.
    fn detach(&mut self) {
        if let (Some(l), Some((s, _))) = (&self.line, self.session.take()) {
            let _ = l.send(None, "Target.detachFromTarget", json!({"sessionId": s}));
        }
    }

    /// Answers an alert / confirm / prompt the page opened.
    fn on_dialog(&mut self, params: &Value) {
        let text = params["message"].as_str().unwrap_or("").to_string();
        let kind = params["type"].as_str().unwrap_or("alert");
        // An alert only informs, and "leave this page?" follows from our own navigation.
        let accept = matches!(kind, "alert" | "beforeunload") || (kind == "confirm" && (self.dialog_rule)(&text));
        if let (Some(l), Some((s, _))) = (&self.line, &self.session) {
            let _ = l.send(Some(s), "Page.handleJavaScriptDialog", json!({"accept": accept}));
        }
        self.dialogs.push(format!(
            "the page showed a pop-up ({kind}): \"{}\"; it was {}",
            crate::tools::clip(&text, 300),
            if accept { "accepted" } else { "dismissed" }
        ));
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        'again: for attempt in 0..3 {
            self.connect().await?;
            let l = self.line.clone().ok_or_else(|| anyhow!("no browser"))?;
            let session = self.session.as_ref().map(|s| s.0.clone()).unwrap_or_default();
            let Ok(mut answer) = l.send(Some(&session), method, params.clone()) else {
                self.session = None;
                continue;
            };
            let end = tokio::time::sleep(Duration::from_secs(30));
            tokio::pin!(end);
            while let Some((_, events)) = self.session.as_mut() {
                tokio::select! {
                    biased;
                    a = &mut answer => match a {
                        // The session went with its tab.
                        Ok(v) if v["error"]["code"] == -32001 => { self.session = None; break }
                        Ok(v) => return line::result(method, v),
                        Err(_) => { self.session = None; break }
                    },
                    e = events.recv() => match e {
                        // Browsers do crash. The tab stays and answers nothing until it loads again.
                        Some(v) if v["method"] == "Inspector.targetCrashed" => {
                            tracing::warn!("the page crashed; loading it again");
                            let _ = l.send(Some(&session), "Page.reload", json!({}));
                            tokio::time::sleep(Duration::from_millis(700)).await;
                            if method != "Runtime.evaluate" || attempt == 2 {
                                bail!("the page crashed and was loaded again; look at it before going on");
                            }
                            continue 'again;
                        }
                        Some(v) => { let p = v["params"].clone(); self.on_dialog(&p) }
                        None => { self.session = None; break }
                    },
                    _ = &mut end => bail!("the browser did not answer {method} in 30 s"),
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
        let r = self.call("Page.navigate", json!({"url": url})).await?;
        // A download also ends as "aborted", and that one worked.
        if let Some(e) = r["errorText"].as_str().filter(|e| !e.is_empty() && !e.contains("ABORTED")) {
            // The browser's own error page has to be there before anything else is asked.
            let e = e.to_string();
            self.wait_loaded().await;
            bail!("{url} did not open: {e}");
        }
        self.wait_loaded().await;
        self.eval(&page_js(CLEAR_MARKS)).await.ok();
        let title = self.eval("document.title").await.unwrap_or(Value::Null);
        Ok(format!("opened {url}: {}", title.as_str().unwrap_or("")))
    }

    /// Title, address, numbered controls and the visible text. A long page comes in
    /// parts of `PART` controls, each group under the name of its section.
    pub async fn read(&mut self, part: u32, max_text: usize) -> Result<String> {
        const PART: usize = 60;
        let v = self.eval(&page_js(READ_JS)).await?;
        let v: Value = serde_json::from_str(v.as_str().unwrap_or("{}"))?;
        let controls = v["controls"].as_array().cloned().unwrap_or_default();
        let text: Vec<char> = v["text"].as_str().unwrap_or("").chars().collect();
        let parts = controls.len().div_ceil(PART).max(text.len().div_ceil(max_text)).max(1);
        let part = (part.max(1) as usize).min(parts);
        let mut s = format!("page: {}\nurl: {}\n", v["title"].as_str().unwrap_or(""), v["url"].as_str().unwrap_or(""));
        if parts > 1 {
            s.push_str(&format!(
                "part {part} of {parts}; browser_read {} shows another part, browser_find \"words\" searches all of it\n",
                if part < parts { part + 1 } else { 1 }
            ));
        }
        s.push_str(&format!(
            "controls ({} on the page; use browser_click \"[N]\" or browser_type \"[N]\" \"text\"):\n",
            controls.len()
        ));
        let mut place = "";
        for c in controls.iter().skip((part - 1) * PART).take(PART) {
            let here = c[0].as_str().unwrap_or("");
            if here != place && !here.is_empty() {
                s.push_str(&format!("-- {here}\n"));
            }
            place = here;
            s.push_str(c[1].as_str().unwrap_or(""));
            s.push('\n');
        }
        for f in v["foreign"].as_array().into_iter().flatten().filter_map(|f| f.as_str()) {
            s.push_str(&format!(
                "(a frame from another site is not readable here: {}; use screen commands for it)\n",
                crate::tools::clip(f, 120)
            ));
        }
        if let Some(p) = v["scroll"].as_u64().filter(|p| *p < 100) {
            s.push_str(&format!("(scrolled to {p}% of the page; browser_scroll down loads more on some sites)\n"));
        }
        s.push_str("text:\n");
        s.extend(text.iter().skip((part - 1) * max_text).take(max_text));
        Ok(s)
    }

    /// Controls and sentences that contain the words, from the whole page.
    pub async fn search(&mut self, words: &str) -> Result<String> {
        self.read(1, 200).await?; // numbers everything
        let js = page_js_for(
            words,
            r#"const w = norm(T).toLowerCase(), ws = w.split(' ').filter(x => x.length > 2);
            const hit = s => { s = s.toLowerCase(); return s.includes(w) || (ws.length > 1 && ws.every(x => s.includes(x))); };
            const c = all('[data-seadive]').filter(e => hit(name(e))).slice(0, 25).map(e => `[${e.getAttribute('data-seadive')}] ${kind(e)} "${name(e).slice(0, 100)}"${state(e)}`);
            const t = roots.map(r => r.body ? r.body.innerText : '').join('\n').split(/\n+/).map(norm).filter(l => l && hit(l)).slice(0, 25).map(l => l.slice(0, 300));
            return JSON.stringify({ c, t });"#,
        )?;
        let v = self.eval(&js).await?;
        let v: Value = serde_json::from_str(v.as_str().unwrap_or("{}"))?;
        let l = |k: &str| -> Vec<String> {
            v[k].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect()
        };
        let (c, t) = (l("c"), l("t"));
        if c.is_empty() && t.is_empty() {
            return Ok(format!("{words:?} is not on this page"));
        }
        Ok(format!("found {words:?}\ncontrols:\n{}\ntext:\n{}", c.join("\n"), t.join("\n")))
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
        if self.headless {
            // In the shared browser only a tab that this one opened is ours.
            let t = match self.open_line() {
                Some(l) => l.ask("Target.getTargets", json!({})).await.unwrap_or(Value::Null),
                None => Value::Null,
            };
            for t in t["targetInfos"].as_array().into_iter().flatten().filter(|t| t["type"] == "page") {
                let (id, from) = (t["targetId"].as_str().unwrap_or(""), t["openerId"].as_str().unwrap_or(""));
                if self.mine.iter().any(|m| m == from) && !self.mine.iter().any(|m| m == id) {
                    self.mine.push(id.to_string());
                }
            }
        }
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
        self.detach();
        self.tab = Some(tab.to_string());
        if let Some(l) = self.open_line() {
            l.ask("Target.activateTarget", json!({"targetId": tab})).await.ok();
        }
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
                let l = self.ensure_running().await?;
                let id = self.new_tab(&l).await?;
                self.attach(&id).await?;
            }
            "close" => {
                let gone = self.tab.clone().unwrap_or_default();
                if self.pages().await?.len() < 2 {
                    bail!("this is the only tab");
                }
                let l = self.ensure_running().await?;
                l.ask("Target.closeTarget", json!({"targetId": gone})).await?;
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
        let role = at.desc.split(' ').next().unwrap_or("");
        if role == "button" || role == "a" {
            bail!("{} is not a field; use browser_click for it", at.desc);
        }
        if let Some(t) = role.strip_prefix("input:") {
            if ["checkbox", "radio", "button", "submit", "reset", "image", "file"].contains(&t) {
                bail!(
                    "{} is not a text field; use browser_click{}",
                    at.desc,
                    if t == "file" { " or browser_upload" } else { "" }
                );
            }
        }
        self.eval(&page_js("window.__sd_was = deepActive(); window.__sd_had = new Set(all('input,textarea,[contenteditable]').filter(vis));")).await.ok();
        self.mouse_click(at.x, at.y).await?;
        // Dates, times, colors and sliders take no typed text: they get their value set.
        let js = page_js_for(
            text,
            r#"const e = deepActive(), at = window.__sd_at, was = window.__sd_was, had = window.__sd_had, pair = window.__sd_pair; delete window.__sd_was; delete window.__sd_had;
            if (!e) return 'ERR the click gave no field the focus';
            if (/^(IFRAME|FRAME|CANVAS|OBJECT|EMBED)$/.test(e.tagName)) return '';
            const text = e.tagName === 'TEXTAREA' || e.tagName === 'INPUT' && !/^(checkbox|radio|button|submit|reset|image|file)$/.test(e.type);
            if (!(text || e.isContentEditable)) return 'ERR it takes no text: it is locked, covered or not a field';
            if (e.readOnly || e.disabled) return 'ERR it is locked (read-only)';
            const up = x => { for (let r = x.getRootNode(); r.host; r = r.host.getRootNode()) if (r.host === at || at.contains(r.host)) return true; return false; };
            const mine = !at || e === at || at.contains(e) || e.contains(at) || up(e) || pair && pair[0] === at && pair[1] === e;
            // Another field than the one meant: fine when the click opened it, as search boxes in lists do.
            if (!mine && (e === was || had && had.has(e))) return 'ERR the click did not reach it, so the text would go into ' + (name(e).slice(0, 60) || 'another field');
            if (e.tagName === 'INPUT' && /^(date|time|datetime-local|month|week|color|range)$/.test(e.type)) {
              const old = e.value, set = v => Object.getOwnPropertyDescriptor(e.ownerDocument.defaultView.HTMLInputElement.prototype, 'value').set.call(e, v);
              set(T); const ok = T && (e.type === 'range' ? e.value === T : e.value.toLowerCase().startsWith(T.toLowerCase()));
              if (!ok) set(old);
              e.dispatchEvent(new Event('input', { bubbles: true })); e.dispatchEvent(new Event('change', { bubbles: true }));
              const like = { date: '2026-03-31', time: '14:30', 'datetime-local': '2026-03-31T14:30', month: '2026-03', week: '2026-W13', color: '#ff0000' }[e.type];
              return ok ? 'SET' : 'ERR this ' + e.type + ' field ' + (like ? 'wants a value like ' + like : 'takes ' + (e.min || 0) + ' to ' + (e.max || 100)); }
            window.__sd_field = e; window.__sd_pair = [at, e];
            if (e.select) e.select(); else e.ownerDocument.execCommand('selectAll'); return '';"#,
        )?;
        let v = self.eval(&js).await?;
        match v.as_str().unwrap_or("") {
            "SET" => {}
            "" => {
                self.call("Input.insertText", json!({"text": text})).await?;
                // Code boxes hand over to the next one by themselves; then it worked.
                let left = "const e = window.__sd_field; delete window.__sd_field; return !!e && /^(INPUT|TEXTAREA)$/.test(e.tagName) && e.value === '' && deepActive() === e;";
                if !text.trim().is_empty() && self.eval(&page_js(left)).await?.as_bool() == Some(true) {
                    bail!("{} took no text and is still empty; it may want another format", at.desc);
                }
            }
            e => bail!("nothing was typed into {}: {}", at.desc, e.trim_start_matches("ERR ")),
        }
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
        let how = json!({"format": "jpeg", "quality": 85});
        let r = match self.call("Page.captureScreenshot", how.clone()).await {
            Ok(r) => r,
            // The page was just being changed for another.
            Err(_) => {
                tokio::time::sleep(Duration::from_millis(400)).await;
                self.call("Page.captureScreenshot", how).await?
            }
        };
        let data = r["data"].as_str().ok_or_else(|| anyhow::anyhow!("the browser sent no picture"))?;
        use base64::Engine as _;
        Ok(base64::engine::general_purpose::STANDARD.decode(data)?)
    }

    /// Whether another SeaDive program works in this browser: its tabs have someone attached.
    async fn watched_by_others(&self, l: &Line) -> bool {
        if l.private {
            return false;
        }
        let v = l.ask("Target.getTargets", json!({})).await.unwrap_or(Value::Null);
        v["targetInfos"].as_array().into_iter().flatten().any(|t| {
            let id = t["targetId"].as_str().unwrap_or("");
            t["type"] == "page" && t["attached"] == true && !self.mine.iter().any(|m| m == id)
        })
    }

    /// Closes the tabs this task opened, and the hidden browser itself when no
    /// other task uses it.
    pub async fn leave(&mut self) {
        self.detach();
        let _one = ONE.lock().await;
        // One that a closed SeaDive left behind is not in our hands yet.
        let Some(l) = self.open_line() else { return };
        let all = l.ask("Target.getTargets", json!({})).await.unwrap_or(Value::Null);
        let open = |id: &str| all["targetInfos"].as_array().into_iter().flatten().any(|t| t["targetId"] == id);
        let others = {
            let mut used = IN_USE.lock().unwrap();
            // Tabs of other browsers on this computer count for those browsers only.
            used.retain(|id| !self.mine.contains(id));
            used.iter().any(|id| open(id))
        } || self.watched_by_others(&l).await;
        if others || !hidden(&l).await {
            for id in &self.mine {
                l.ask("Target.closeTarget", json!({"targetId": id})).await.ok();
            }
        } else {
            l.close_browser().await;
        }
        self.mine.clear();
        self.tab = None;
        self.line = None;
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

/// The window for signing in uses the same profile; that one stays open.
async fn hidden(l: &Line) -> bool {
    let v = l.ask("Browser.getVersion", json!({})).await.unwrap_or(Value::Null);
    ["userAgent", "product"].iter().any(|k| v[k].as_str().unwrap_or("").contains("Headless"))
}

/// Opens the hidden browser's profile in a normal window, so you can sign in to
/// sites for background tasks. Close the window when you are done.
pub async fn sign_in(port: u16, exe: Option<String>, profile: PathBuf, url: &str) -> Result<()> {
    let mut b = Browser::new(port, false, exe, profile);
    if let Some(l) = b.open_line() {
        if hidden(&l).await {
            if !IN_USE.lock().unwrap().is_empty() || b.watched_by_others(&l).await {
                bail!("a background task is using that browser; try again when it has finished");
            }
            l.close_browser().await;
        }
    }
    b.open(url).await.map(|_| ())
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
