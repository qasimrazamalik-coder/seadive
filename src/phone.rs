//! An Android phone without a cable: SeaDive's helper app on the phone, over your
//! own Wi-Fi. The address and code it shows are typed in once. The line is
//! encrypted with that code in both directions (see `Line.java`); a wrong code gets
//! silence.

use std::io::{BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::time::Duration;

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use anyhow::{anyhow, bail, Context, Result};
use base64::Engine as _;
use hmac::{Hmac, Mac};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::command::Btn;
use crate::desk::{Capture, Desktop, Element};

const PORT: u16 = 8771;

/// The phone was chosen but did not answer at the start, so this computer is used.
pub static AWAY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

struct Line {
    out: TcpStream,
    inn: BufReader<TcpStream>,
    ours: Aes256Gcm,
    theirs: Aes256Gcm,
    n: u64,
}

fn key(secret: &[u8], hello: &[u8], way: &str) -> Aes256Gcm {
    let mut m = <Hmac<Sha256> as Mac>::new_from_slice(secret).expect("any length");
    m.update(hello);
    m.update(way.as_bytes());
    Aes256Gcm::new(&m.finalize().into_bytes())
}

fn number(n: u64) -> [u8; 12] {
    let mut b = [0u8; 12];
    b[4..].copy_from_slice(&n.to_be_bytes());
    b
}

impl Line {
    fn open(address: &str, code: &str) -> Result<Self> {
        let at = if address.contains(':') { address.to_string() } else { format!("{address}:{PORT}") };
        let to = at.to_socket_addrs().ok().and_then(|mut a| a.next());
        let to = to.with_context(|| format!("{address:?} is not an address like 192.168.1.7"))?;
        let away = "the phone does not answer: open SeaDive Helper on it, check that it says On, and that both are on the same Wi-Fi";
        let out = TcpStream::connect_timeout(&to, Duration::from_secs(5)).context(away)?;
        out.set_nodelay(true)?;
        out.set_read_timeout(Some(Duration::from_secs(20)))?;
        out.set_write_timeout(Some(Duration::from_secs(20)))?;
        let mut inn = BufReader::new(out.try_clone()?);
        let mut hello = [0u8; 16];
        inn.read_exact(&mut hello).context(away)?;
        let code: String = code.to_uppercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        let secret = Sha256::digest(format!("seadive phone {code}"));
        Ok(Self { out, inn, ours: key(&secret, &hello, "computer"), theirs: key(&secret, &hello, "phone"), n: 0 })
    }

    fn ask(&mut self, q: &Value) -> Result<Value> {
        let nonce = number(self.n);
        let nonce = Nonce::from_slice(&nonce);
        let data = self.ours.encrypt(nonce, q.to_string().as_bytes()).map_err(|_| anyhow!("could not encrypt"))?;
        let mut all = (data.len() as u32).to_be_bytes().to_vec();
        all.extend(data);
        self.out.write_all(&all)?;
        let mut len = [0u8; 4];
        self.inn.read_exact(&mut len)?;
        let len = u32::from_be_bytes(len) as usize;
        if len > 64 << 20 {
            bail!("that is not SeaDive Helper");
        }
        let mut data = vec![0u8; len];
        self.inn.read_exact(&mut data)?;
        let plain = self.theirs.decrypt(nonce, data.as_slice()).map_err(|_| anyhow!("that is not your phone"))?;
        self.n += 1;
        Ok(serde_json::from_slice(&plain)?)
    }
}

fn file() -> PathBuf {
    crate::config::Config::data_dir().join("phone.dat")
}

/// The address and code typed in the app.
pub fn saved() -> Option<(String, String)> {
    let v: Value = serde_json::from_slice(&crate::vault::unprotect(&std::fs::read(file()).ok()?).ok()?).ok()?;
    Some((v["address"].as_str()?.into(), v["code"].as_str()?.into()))
}

/// Tries the phone and keeps its address and code. Gives the name of the phone.
pub fn pair(address: &str, code: &str) -> Result<String> {
    let (address, code) = (address.trim(), code.trim());
    if code.chars().filter(|c| c.is_ascii_alphanumeric()).count() != 16 {
        bail!("the code has 16 letters and numbers; it is on the phone in SeaDive Helper");
    }
    let mut p =
        Phone { address: address.into(), code: code.into(), line: None, cursor: (0, 0), down: None, size: (0, 0) };
    let v = p.hello()?;
    let v2 = json!({"address": address, "code": code}).to_string();
    crate::keys::write_private(&file(), &crate::vault::protect(v2.as_bytes())?)?;
    Ok(v["phone"].as_str().unwrap_or("the phone").to_string())
}

pub fn forget() -> Result<()> {
    match std::fs::remove_file(file()) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

pub struct Phone {
    address: String,
    code: String,
    line: Option<Line>,
    cursor: (i32, i32),
    down: Option<(i32, i32)>,
    size: (i32, i32),
}

impl Phone {
    pub fn new() -> Result<Self> {
        let (address, code) = saved().context("no phone yet: in SeaDive, Settings, My phone")?;
        let mut p = Self { address, code, line: None, cursor: (0, 0), down: None, size: (0, 0) };
        p.hello()?;
        Ok(p)
    }

    fn hello(&mut self) -> Result<Value> {
        let v = self.ask(json!({"do": "hello"}))?;
        self.size = (v["w"].as_i64().unwrap_or(1080) as i32, v["h"].as_i64().unwrap_or(2400) as i32);
        self.cursor = (self.size.0 / 2, self.size.1 / 2);
        Ok(v)
    }

    fn ask(&mut self, q: Value) -> Result<Value> {
        let looks = matches!(q["do"].as_str(), Some("hello" | "tree" | "screen" | "news"));
        for attempt in 0..2 {
            let fresh = self.line.is_none();
            if fresh {
                self.line = Some(Line::open(&self.address, &self.code)?);
            }
            match self.line.as_mut().unwrap().ask(&q) {
                Ok(v) => {
                    if let Some(e) = v["error"].as_str() {
                        bail!("the phone says: {e}");
                    }
                    return Ok(v);
                }
                Err(e) => {
                    self.line = None;
                    // A line that was open may have gone to sleep. A tap whose answer got
                    // lost is not sent again: it may have worked.
                    if attempt == 0 && !fresh && looks {
                        continue;
                    }
                    if fresh {
                        return Err(e).context("the phone hung up: check that the code is the one it shows now");
                    }
                    return Err(e).context("the connection to the phone was lost; look at the screen before going on");
                }
            }
        }
        unreachable!()
    }

    fn swipe(&mut self, a: (i32, i32), b: (i32, i32), ms: u32) -> Result<()> {
        self.ask(json!({"do": "swipe", "x": a.0, "y": a.1, "x2": b.0, "y2": b.1, "ms": ms})).map(|_| ())
    }

    fn key(&mut self, k: &str) -> Result<()> {
        self.ask(json!({"do": "key", "key": k})).map(|_| ())
    }
}

/// Recent notifications, for one-time codes.
pub fn news() -> Result<Vec<String>> {
    let v = Phone::new()?.ask(json!({"do": "news"}))?;
    Ok(v["news"].as_array().into_iter().flatten().filter_map(|n| n.as_str().map(String::from)).collect())
}

fn elements(v: &Value, limit: usize) -> Vec<Element> {
    let mut out: Vec<Element> = Vec::new();
    for n in v["nodes"].as_array().into_iter().flatten().take(limit) {
        let s = |k: &str| n[k].as_str().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
        let i = |k: &str| n[k].as_i64().unwrap_or(0) as i32;
        let id = s("id");
        let short = id.rsplit('/').next().unwrap_or("").replace('_', " ");
        let name = [s("text"), s("about"), short].into_iter().find(|t| !t.is_empty()).unwrap_or_default();
        out.push(Element {
            id: out.len() + 1,
            role: s("class").rsplit('.').next().unwrap_or("view").to_lowercase(),
            name: crate::tools::clip(&name, 60).replace('\n', " "),
            x: i("x"),
            y: i("y"),
            w: i("w"),
            h: i("h"),
            enabled: n["on"] != false,
        });
    }
    out
}

impl Desktop for Phone {
    fn name(&self) -> &'static str {
        "android (Wi-Fi)"
    }
    fn capture(&mut self) -> Result<Capture> {
        let v = self.ask(json!({"do": "screen"}))?;
        let jpeg = base64::engine::general_purpose::STANDARD.decode(v["jpeg"].as_str().unwrap_or(""))?;
        let img = image::load_from_memory(&jpeg).context("the picture from the phone")?.to_rgba8();
        self.size = (img.width() as i32, img.height() as i32);
        Ok(Capture { img, origin: (0, 0) })
    }
    fn elements(&mut self, limit: usize) -> Result<Vec<Element>> {
        let v = self.ask(json!({"do": "tree", "limit": limit}))?;
        Ok(elements(&v, limit))
    }
    fn window_app(&mut self) -> Option<String> {
        self.ask(json!({"do": "tree", "limit": 1})).ok()?["app"].as_str().map(String::from)
    }
    fn focus_is_password(&mut self) -> Option<bool> {
        self.ask(json!({"do": "tree", "limit": 1})).ok()?["secret"].as_bool()
    }
    fn move_to(&mut self, x: i32, y: i32) -> Result<()> {
        self.cursor = (x, y);
        Ok(())
    }
    fn button(&mut self, b: Btn, down: bool) -> Result<()> {
        if b != Btn::Left {
            return Ok(());
        }
        if down {
            self.down = Some(self.cursor);
            return Ok(());
        }
        let (from, to) = (self.down.take().unwrap_or(self.cursor), self.cursor);
        let tap = (to.0 - from.0).abs() + (to.1 - from.1).abs() < 8;
        self.swipe(if tap { to } else { from }, to, if tap { 60 } else { 350 })
    }
    fn click(&mut self, b: Btn, count: u32) -> Result<()> {
        // A right click becomes a long press.
        let ms = if b == Btn::Right { 650 } else { 60 };
        (0..if b == Btn::Right { 1 } else { count.max(1) }).try_for_each(|_| self.swipe(self.cursor, self.cursor, ms))
    }
    fn scroll(&mut self, dx: i32, dy: i32) -> Result<()> {
        let (w, h) = self.size;
        let step = (h / 8).max(60);
        let from = self.cursor;
        // Scrolling down means the finger moves up.
        let to = ((from.0 - dx * step).clamp(1, w - 1), (from.1 - dy * step).clamp(1, h - 1));
        self.swipe(from, to, 300)
    }
    fn chord(&mut self, keys: &[String]) -> Result<()> {
        let k: Vec<&str> = keys.iter().map(|k| k.as_str()).collect();
        let name = match k.as_slice() {
            ["escape"] => "back",
            ["app_switch"] => "recents",
            ["ctrl" | "cmd", "a"] => "select_all",
            ["ctrl" | "cmd", "c"] => "copy",
            ["ctrl" | "cmd", "v"] => "paste",
            ["ctrl" | "cmd", "x"] => "cut",
            [k @ ("back" | "home" | "recents" | "notifications" | "enter" | "backspace")] => k,
            [k] if k.chars().count() == 1 => return self.type_text(k),
            ["space"] => return self.type_text(" "),
            _ => bail!("the phone has no key for {}", keys.join("+")),
        };
        self.key(name)
    }
    fn type_text(&mut self, text: &str) -> Result<()> {
        self.ask(json!({"do": "type", "text": text})).map(|_| ())
    }
    fn cursor(&mut self) -> Result<(i32, i32)> {
        Ok(self.cursor)
    }
    fn open(&mut self, target: &str) -> Result<()> {
        // A name nobody here knows may still be an app on the phone.
        let what = match crate::android::android_target(target) {
            Ok(crate::android::OpenTarget::Url(u)) => u,
            Ok(crate::android::OpenTarget::Package(p)) => p,
            Err(_) => target.trim().to_string(),
        };
        self.ask(json!({"do": "open", "what": what})).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_get_names_and_roles() {
        let v = json!({"nodes": [
            {"text": " Search  settings ", "about": "", "id": "a:id/x", "class": "android.widget.TextView", "x": 1, "y": 2, "w": 30, "h": 40, "on": true},
            {"text": "", "about": "", "id": "com.app:id/send_button", "class": "android.widget.ImageButton", "x": 1, "y": 2, "w": 30, "h": 40, "on": false},
            {"text": "", "about": "", "id": "", "class": "password", "x": 1, "y": 2, "w": 30, "h": 40, "on": true}]});
        let e = elements(&v, 10);
        assert_eq!(
            (e[0].name.as_str(), e[0].role.as_str(), e[1].name.as_str(), e[1].enabled),
            ("Search settings", "textview", "send button", false)
        );
        assert_eq!(e[2].role, "password");
    }
}
