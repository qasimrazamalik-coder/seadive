//! Android phones and tablets over ADB, from any Windows, macOS or Linux
//! computer: USB, or Wi-Fi with `adb pair` / `adb connect`. The screen comes
//! from `screencap`, controls from the `uiautomator` accessibility dump, and
//! input from `input tap/swipe/text/keyevent`. No app on the phone and no root.

use std::process::Command;

use anyhow::{anyhow, bail, Context, Result};
use regex::Regex;

use crate::command::Btn;
use crate::desk::{Capture, Desktop, Element};

pub struct Android {
    adb: String,
    serial: Option<String>,
    cursor: (i32, i32),
    pressed_at: Option<(i32, i32)>,
    size: (i32, i32),
}

impl Android {
    pub fn new(serial: Option<String>) -> Result<Self> {
        let adb = std::env::var("SEADIVE_ADB").unwrap_or_else(|_| "adb".into());
        let mut a = Self { adb, serial, cursor: (0, 0), pressed_at: None, size: (1080, 2400) };
        let devices = a.raw(&["devices"]).context("running adb (install Android platform-tools and add it to PATH)")?;
        let ready: Vec<&str> = devices
            .lines()
            .skip(1)
            .filter(|l| l.ends_with("\tdevice"))
            .map(|l| l.split('\t').next().unwrap_or(""))
            .collect();
        match (&a.serial, ready.len()) {
            (None, 0) => {
                bail!("no Android device: enable USB debugging and accept the prompt on the phone, or use adb connect")
            }
            (None, 1) => {}
            (None, _) => {
                bail!("several devices are connected ({}); pick one with --device android:<serial>", ready.join(", "))
            }
            (Some(s), _) if !ready.contains(&s.as_str()) => {
                bail!("device {s} is not connected (have: {})", ready.join(", "))
            }
            _ => {}
        }
        if let Ok(out) = a.shell("wm size") {
            if let Some((w, h)) = parse_wm_size(&out) {
                a.size = (w, h);
                a.cursor = (w / 2, h / 2);
            }
        }
        Ok(a)
    }

    fn cmd(&self) -> Command {
        let mut c = Command::new(&self.adb);
        if let Some(s) = &self.serial {
            c.args(["-s", s]);
        }
        c
    }

    fn raw(&self, args: &[&str]) -> Result<String> {
        let out = self.cmd().args(args).output()?;
        if !out.status.success() {
            bail!("adb {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    fn bytes(&self, args: &[&str]) -> Result<Vec<u8>> {
        let out = self.cmd().args(args).output()?;
        if !out.status.success() {
            bail!("adb {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(out.stdout)
    }

    fn shell(&self, line: &str) -> Result<String> {
        self.raw(&["shell", line])
    }
}

/// Texts of the phone's recent messages and notifications, newest first where
/// the phone says so. Reads the SMS inbox when the shell may, and always the
/// notification list (which also has codes from WhatsApp, email and apps).
pub fn phone_texts(serial: Option<&str>) -> Result<Vec<String>> {
    let adb = std::env::var("SEADIVE_ADB").unwrap_or_else(|_| "adb".into());
    let run = |args: &[&str]| -> Option<String> {
        let mut c = Command::new(&adb);
        if let Some(s) = serial {
            c.args(["-s", s]);
        }
        let out = c.args(args).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    };
    let mut texts = vec![];
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64 - 15 * 60 * 1000)
        .unwrap_or(0);
    if let Some(out) = run(&[
        "shell",
        &format!("content query --uri content://sms/inbox --projection body:date --where \"date>{since}\" --sort \"date DESC\""),
    ]) {
        texts.extend(parse_sms_rows(&out));
    }
    let out = run(&["shell", "dumpsys notification --noredact"])
        .ok_or_else(|| anyhow!("could not read the phone's notifications: is it connected with adb?"))?;
    texts.extend(parse_notification_texts(&out));
    Ok(texts)
}

pub fn parse_sms_rows(out: &str) -> Vec<String> {
    out.lines()
        .filter_map(|l| {
            l.split_once("body=").map(|(_, b)| b.rsplit_once(", date=").map(|(b, _)| b).unwrap_or(b).to_string())
        })
        .collect()
}

pub fn parse_notification_texts(out: &str) -> Vec<String> {
    static RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r"(?m)(?:android\.(?:text|bigText|title)|tickerText)=(?:String \()?(.+?)\)?\s*$").unwrap()
    });
    RE.captures_iter(out).map(|c| c[1].to_string()).filter(|t| t != "null").collect()
}

pub fn parse_wm_size(out: &str) -> Option<(i32, i32)> {
    // "Physical size: 1080x2400" and maybe "Override size: 720x1600"; the override wins.
    let re = Regex::new(r"(\d+)x(\d+)").ok()?;
    let line = out.lines().find(|l| l.starts_with("Override")).or_else(|| out.lines().find(|l| l.contains("size")))?;
    let c = re.captures(line)?;
    Some((c[1].parse().ok()?, c[2].parse().ok()?))
}

/// Text for `input text`: spaces become %s and shell characters are escaped.
pub fn escape_input_text(s: &str) -> Result<String> {
    let mut out = String::new();
    for ch in s.chars() {
        match ch {
            ' ' => out.push_str("%s"),
            '\n' => bail!("newlines are typed as separate Enter presses"),
            c if !c.is_ascii() => {
                bail!("adb cannot type {c:?}; install a keyboard like ADBKeyBoard for non-ASCII text")
            }
            '\\' | '"' | '\'' | '`' | '$' | '&' | '|' | ';' | '<' | '>' | '(' | ')' | '*' | '~' | '#' | '?' | '['
            | ']' | '{' | '}' | '!' | '%' => {
                out.push('\\');
                out.push(ch);
            }
            c => out.push(c),
        }
    }
    Ok(out)
}

pub fn keycode(name: &str) -> Option<u32> {
    Some(match name {
        "enter" => 66,
        "back" | "escape" => 4,
        "home" => 3,
        "recents" | "app_switch" => 187,
        "tab" => 61,
        "backspace" => 67,
        "delete" => 112,
        "space" => 62,
        "up" => 19,
        "down" => 20,
        "left" => 21,
        "right" => 22,
        "menu" => 82,
        "power" => 26,
        "volume_up" => 24,
        "volume_down" => 25,
        "search" => 84,
        "pageup" => 92,
        "pagedown" => 93,
        _ => return None,
    })
}

/// Controls from a `uiautomator dump`: clickable or labelled nodes with bounds.
pub fn parse_ui_dump(xml: &str, limit: usize) -> Vec<Element> {
    let node = Regex::new(r"<node\b[^>]*>").unwrap();
    let attr = |n: &str, k: &str| -> String {
        let pat = format!(r#"\b{k}="([^"]*)""#);
        Regex::new(&pat).ok().and_then(|r| r.captures(n).map(|c| c[1].to_string())).unwrap_or_default()
    };
    let bounds = Regex::new(r"\[(-?\d+),(-?\d+)\]\[(-?\d+),(-?\d+)\]").unwrap();
    let mut out = Vec::new();
    for m in node.find_iter(xml) {
        let n = m.as_str();
        let text = unxml(&attr(n, "text"));
        let desc = unxml(&attr(n, "content-desc"));
        let clickable =
            attr(n, "clickable") == "true" || attr(n, "long-clickable") == "true" || attr(n, "checkable") == "true";
        let editable = attr(n, "class").contains("EditText");
        if !clickable && !editable && text.trim().is_empty() && desc.trim().is_empty() {
            continue;
        }
        let bstr = attr(n, "bounds");
        let Some(b) = bounds.captures(&bstr) else { continue };
        let (x1, y1, x2, y2): (i32, i32, i32, i32) = (
            b[1].parse().unwrap_or(0),
            b[2].parse().unwrap_or(0),
            b[3].parse().unwrap_or(0),
            b[4].parse().unwrap_or(0),
        );
        if x2 - x1 < 4 || y2 - y1 < 4 {
            continue;
        }
        let class = attr(n, "class");
        let role = class.rsplit('.').next().unwrap_or("view").to_lowercase();
        let rid = attr(n, "resource-id");
        let mut name = if !text.trim().is_empty() {
            text
        } else if !desc.trim().is_empty() {
            desc
        } else {
            rid.rsplit('/').next().unwrap_or("").replace('_', " ")
        };
        name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        if name.chars().count() > 60 {
            name = name.chars().take(57).collect::<String>() + "...";
        }
        out.push(Element {
            id: out.len() + 1,
            role,
            name,
            x: x1,
            y: y1,
            w: x2 - x1,
            h: y2 - y1,
            enabled: attr(n, "enabled") != "false",
        });
        if out.len() >= limit {
            break;
        }
    }
    out
}

fn unxml(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#10;", " ")
}

impl Desktop for Android {
    fn name(&self) -> &'static str {
        "android"
    }
    fn capture(&mut self) -> Result<Capture> {
        let png = self.bytes(&["exec-out", "screencap", "-p"])?;
        let img = image::load_from_memory(&png).map_err(|e| anyhow!("screencap: {e}"))?.to_rgba8();
        self.size = (img.width() as i32, img.height() as i32);
        Ok(Capture { img, origin: (0, 0) })
    }
    fn elements(&mut self, limit: usize) -> Result<Vec<Element>> {
        let xml = self.raw(&["exec-out", "uiautomator", "dump", "/dev/tty"])?;
        Ok(parse_ui_dump(&xml, limit))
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
            self.pressed_at = Some(self.cursor);
            return Ok(());
        }
        let (x0, y0) = self.pressed_at.take().unwrap_or(self.cursor);
        let (x1, y1) = self.cursor;
        if (x1 - x0).abs() + (y1 - y0).abs() < 8 {
            self.shell(&format!("input tap {x1} {y1}"))?;
        } else {
            self.shell(&format!("input swipe {x0} {y0} {x1} {y1} 350"))?;
        }
        Ok(())
    }
    fn click(&mut self, b: Btn, count: u32) -> Result<()> {
        let (x, y) = self.cursor;
        match b {
            // A right click becomes a long press.
            Btn::Right => self.shell(&format!("input swipe {x} {y} {x} {y} 650")).map(|_| ()),
            _ => {
                for _ in 0..count.max(1) {
                    self.shell(&format!("input tap {x} {y}"))?;
                }
                Ok(())
            }
        }
    }
    fn scroll(&mut self, dx: i32, dy: i32) -> Result<()> {
        let (w, h) = self.size;
        let (cx, cy) = if self.cursor == (0, 0) { (w / 2, h / 2) } else { self.cursor };
        let step = (h / 8).max(60);
        // Scrolling down means the finger moves up.
        let (ex, ey) = (cx - dx * step, cy - dy * step);
        let (ex, ey) = (ex.clamp(1, w - 1), ey.clamp(1, h - 1));
        self.shell(&format!("input swipe {cx} {cy} {ex} {ey} 300")).map(|_| ())
    }
    fn chord(&mut self, keys: &[String]) -> Result<()> {
        match keys {
            [k] => match keycode(k) {
                Some(code) => self.shell(&format!("input keyevent {code}")).map(|_| ()),
                None if k.chars().count() == 1 => self.type_text(k),
                None => bail!("no Android key for {k:?}"),
            },
            [m, k] if (m == "ctrl" || m == "cmd") && k.len() == 1 => {
                let code = match k.as_str() {
                    "a" => 29,
                    "c" => 31,
                    "v" => 50,
                    "x" => 52,
                    "z" => 54,
                    _ => bail!("no Android shortcut for {}", keys.join("+")),
                };
                self.shell(&format!("input keycombination 113 {code}")).map(|_| ())
            }
            _ => bail!("no Android shortcut for {}", keys.join("+")),
        }
    }
    fn type_text(&mut self, text: &str) -> Result<()> {
        for (i, part) in text.split('\n').enumerate() {
            if i > 0 {
                self.shell("input keyevent 66")?;
            }
            if !part.is_empty() {
                self.shell(&format!("input text {}", escape_input_text(part)?))?;
            }
        }
        Ok(())
    }
    fn cursor(&mut self) -> Result<(i32, i32)> {
        Ok(self.cursor)
    }
    fn open(&mut self, target: &str) -> Result<()> {
        match android_target(target)? {
            OpenTarget::Url(url) => {
                let esc = url.replace('\'', "");
                self.shell(&format!("am start -a android.intent.action.VIEW -d '{esc}'")).map(|_| ())
            }
            OpenTarget::Package(pkg) => {
                self.shell(&format!("monkey -p {pkg} -c android.intent.category.LAUNCHER 1")).map(|_| ())
            }
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum OpenTarget {
    Url(String),
    Package(String),
}

/// A URL, a package name like com.whatsapp, or a common app name.
pub fn android_target(target: &str) -> Result<OpenTarget> {
    let t = target.trim();
    let lower = t.to_lowercase();
    let known = [
        ("settings", "com.android.settings"),
        ("chrome", "com.android.chrome"),
        ("youtube", "com.google.android.youtube"),
        ("whatsapp", "com.whatsapp"),
        ("gmail", "com.google.android.gm"),
        ("maps", "com.google.android.apps.maps"),
        ("play store", "com.android.vending"),
        ("camera", "com.android.camera"),
        ("instagram", "com.instagram.android"),
        ("snapchat", "com.snapchat.android"),
        ("spotify", "com.spotify.music"),
    ];
    if let Some((_, pkg)) = known.iter().find(|(n, _)| *n == lower) {
        return Ok(OpenTarget::Package(pkg.to_string()));
    }
    if t.contains("://") {
        return Ok(OpenTarget::Url(t.to_string()));
    }
    let is_pkg =
        ["com.", "org.", "net.", "io.", "app.", "in.", "me.", "dev.", "tv."].iter().any(|p| lower.starts_with(p))
            && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_');
    if is_pkg {
        return Ok(OpenTarget::Package(t.to_string()));
    }
    if t.contains('.') && !t.contains(' ') {
        return Ok(OpenTarget::Url(format!("https://{t}")));
    }
    bail!("open on Android needs a URL, a package name (com.example.app) or a common app name")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_screen_size() {
        assert_eq!(parse_wm_size("Physical size: 1080x2400\n"), Some((1080, 2400)));
        assert_eq!(parse_wm_size("Physical size: 1440x3200\nOverride size: 1080x2400\n"), Some((1080, 2400)));
    }

    #[test]
    fn escapes_text_for_input() {
        assert_eq!(escape_input_text("hello world").unwrap(), "hello%sworld");
        assert_eq!(escape_input_text("a&b(c)").unwrap(), r"a\&b\(c\)");
        assert!(escape_input_text("salaam ✓").is_err());
    }

    #[test]
    fn parses_uiautomator_dump() {
        let xml = r#"<?xml version='1.0' encoding='UTF-8' standalone='yes' ?><hierarchy rotation="0">
<node index="0" text="" resource-id="" class="android.widget.FrameLayout" content-desc="" clickable="false" enabled="true" bounds="[0,0][1080,2400]">
<node index="1" text="Search settings" resource-id="com.android.settings:id/search_action_bar" class="android.widget.TextView" content-desc="" clickable="true" enabled="true" bounds="[42,180][1038,312]" />
<node index="2" text="" resource-id="com.android.settings:id/wifi_toggle" class="android.widget.Switch" content-desc="Wi&#8209;Fi" clickable="true" enabled="true" bounds="[900,400][1040,480]" />
<node index="3" text="" resource-id="com.app:id/send_button" class="android.widget.ImageButton" content-desc="" clickable="true" enabled="false" bounds="[960,2200][1060,2300]" />
<node index="4" text="" resource-id="" class="android.view.View" content-desc="" clickable="false" enabled="true" bounds="[0,0][10,10]" />
</node></hierarchy>UI hierchary dumped to: /dev/tty"#;
        let els = parse_ui_dump(xml, 50);
        assert_eq!(els.len(), 3, "{els:?}");
        assert_eq!(
            (els[0].name.as_str(), els[0].role.as_str(), els[0].x, els[0].w),
            ("Search settings", "textview", 42, 996)
        );
        assert_eq!(els[1].role, "switch");
        assert_eq!((els[2].name.as_str(), els[2].enabled), ("send button", false));
        assert_eq!(els[2].id, 3);
    }

    #[test]
    fn open_targets() {
        assert_eq!(android_target("github.com").unwrap(), OpenTarget::Url("https://github.com".into()));
        assert_eq!(android_target("com.whatsapp").unwrap(), OpenTarget::Package("com.whatsapp".into()));
        assert_eq!(
            android_target("org.telegram.messenger").unwrap(),
            OpenTarget::Package("org.telegram.messenger".into())
        );
        assert_eq!(android_target("Settings").unwrap(), OpenTarget::Package("com.android.settings".into()));
        assert!(android_target("my cool app").is_err());
    }

    #[test]
    fn finds_codes_on_the_phone() {
        let sms = "Row: 0 body=Your verification code is 731904, date=1766170000000\nRow: 1 body=hello, date=1";
        assert_eq!(parse_sms_rows(sms), vec!["Your verification code is 731904", "hello"]);
        let dump = "  extras={\n      android.title=String (Google)\n      android.text=String (G-482913 is your Google verification code.)\n      android.subText=null\n";
        let t = parse_notification_texts(dump);
        assert!(t.iter().any(|x| crate::vault::code_in_text(x).as_deref() == Some("482913")), "{t:?}");
    }

    #[test]
    fn maps_keys() {
        assert_eq!(keycode("enter"), Some(66));
        assert_eq!(keycode("back"), Some(4));
        assert_eq!(keycode("home"), Some(3));
        assert_eq!(keycode("nope"), None);
    }
}
