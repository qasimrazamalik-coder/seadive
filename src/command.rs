//! The command grammar: one command per line, so each line can run the moment
//! the model finishes writing it. Also the instant commands, which turn common
//! requests ("scroll down", "new tab", "neeche scroll karo") into commands with
//! no model call at all.

use std::fmt;
use std::sync::LazyLock;

use anyhow::{anyhow, bail, Result};
use regex::Regex;
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Btn {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Target {
    /// A point in the coordinate space of the image the model saw.
    Point { x: f32, y: f32 },
    /// An accessible element from the numbered list.
    Element { id: usize },
    /// Wherever the pointer is now.
    Here,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ScrollDir {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Cmd {
    Click { target: Target, button: Btn, count: u32, label: Option<String> },
    Move { target: Target },
    Drag { from: Target, to: Target },
    Type { text: String, enter: bool },
    Press { chord: String },
    Scroll { dir: ScrollDir, amount: i32, at: Option<Target> },
    Open { target: String },
    Wait { ms: u64 },
    Say { text: String },
    Answer { text: String },
    Done { summary: String },
    Ask { question: String },
}

impl Cmd {
    /// Whether the command sends input to the computer.
    pub fn is_input(&self) -> bool {
        matches!(
            self,
            Cmd::Click { .. }
                | Cmd::Move { .. }
                | Cmd::Drag { .. }
                | Cmd::Type { .. }
                | Cmd::Press { .. }
                | Cmd::Scroll { .. }
                | Cmd::Open { .. }
        )
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Target::Point { x, y } => write!(f, "{} {}", x.round(), y.round()),
            Target::Element { id } => write!(f, "#{id}"),
            Target::Here => write!(f, "here"),
        }
    }
}

fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n"))
}

impl fmt::Display for Cmd {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Cmd::Click { target, button, count, label } => {
                let verb = match (button, count) {
                    (Btn::Left, 2) => "double_click",
                    (Btn::Left, _) => "click",
                    (Btn::Right, _) => "right_click",
                    (Btn::Middle, _) => "middle_click",
                };
                write!(f, "{verb} {target}")?;
                if let Some(l) = label {
                    write!(f, " {}", quote(l))?;
                }
                Ok(())
            }
            Cmd::Move { target } => write!(f, "move {target}"),
            Cmd::Drag { from, to } => write!(f, "drag {from} {to}"),
            Cmd::Type { text, enter } => {
                write!(f, "type {}", quote(text))?;
                if *enter {
                    write!(f, " enter")?;
                }
                Ok(())
            }
            Cmd::Press { chord } => write!(f, "press {chord}"),
            Cmd::Scroll { dir, amount, at } => {
                let d = match dir {
                    ScrollDir::Up => "up",
                    ScrollDir::Down => "down",
                    ScrollDir::Left => "left",
                    ScrollDir::Right => "right",
                };
                write!(f, "scroll {d} {amount}")?;
                if let Some(t) = at {
                    write!(f, " at {t}")?;
                }
                Ok(())
            }
            Cmd::Open { target } => write!(f, "open {}", quote(target)),
            Cmd::Wait { ms } => write!(f, "wait {ms}"),
            Cmd::Say { text } => write!(f, "say {}", quote(text)),
            Cmd::Answer { text } => write!(f, "answer {}", quote(text)),
            Cmd::Done { summary } => write!(f, "done {}", quote(summary)),
            Cmd::Ask { question } => write!(f, "ask {}", quote(question)),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Word(String),
    Str(String),
}

fn tokenize(line: &str) -> Result<Vec<Tok>> {
    let mut out = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() || c == ',' || c == '(' || c == ')' {
            chars.next();
            continue;
        }
        if c == '"' || c == '\u{201c}' || c == '\u{201d}' || c == '\'' {
            let close = if c == '\u{201c}' { '\u{201d}' } else { c };
            chars.next();
            let mut s = String::new();
            let mut closed = false;
            while let Some(c2) = chars.next() {
                if c2 == '\\' {
                    match chars.next() {
                        Some('n') => s.push('\n'),
                        Some('t') => s.push('\t'),
                        Some(o) => s.push(o),
                        None => {}
                    }
                } else if c2 == close || (close == '"' && c2 == '\u{201d}') {
                    closed = true;
                    break;
                } else {
                    s.push(c2);
                }
            }
            if !closed {
                bail!("unclosed quote");
            }
            out.push(Tok::Str(s));
            continue;
        }
        let mut w = String::new();
        while let Some(&c2) = chars.peek() {
            if c2.is_whitespace() || c2 == ',' || c2 == '(' || c2 == ')' || c2 == '"' {
                break;
            }
            w.push(c2);
            chars.next();
        }
        out.push(Tok::Word(w));
    }
    Ok(out)
}

struct Args {
    toks: Vec<Tok>,
    i: usize,
}

impl Args {
    fn peek_word(&self) -> Option<&str> {
        match self.toks.get(self.i) {
            Some(Tok::Word(w)) => Some(w.as_str()),
            _ => None,
        }
    }
    fn done(&self) -> bool {
        self.i >= self.toks.len()
    }
    fn text(&mut self) -> Result<String> {
        // The rest of the line is the text. A quoted string is taken as is,
        // bare words are joined, so `type hello world` also works.
        match self.toks.get(self.i).cloned() {
            Some(Tok::Str(s)) => {
                self.i += 1;
                Ok(s)
            }
            Some(Tok::Word(_)) => {
                let mut parts = Vec::new();
                while let Some(Tok::Word(w)) = self.toks.get(self.i) {
                    parts.push(w.clone());
                    self.i += 1;
                }
                Ok(parts.join(" "))
            }
            None => bail!("missing text"),
        }
    }
    fn opt_str(&mut self) -> Option<String> {
        if let Some(Tok::Str(s)) = self.toks.get(self.i).cloned() {
            self.i += 1;
            Some(s)
        } else {
            None
        }
    }
    fn number(&mut self) -> Option<f32> {
        let w = self.peek_word()?;
        let v: f32 = w.trim_end_matches("px").parse().ok()?;
        self.i += 1;
        Some(v)
    }
    fn target(&mut self) -> Result<Target> {
        if let Some(w) = self.peek_word() {
            if let Some(id) = w.strip_prefix('#') {
                let id = id.parse().map_err(|_| anyhow!("bad element id {w}"))?;
                self.i += 1;
                return Ok(Target::Element { id });
            }
            if w.eq_ignore_ascii_case("here") {
                self.i += 1;
                return Ok(Target::Here);
            }
            if w.eq_ignore_ascii_case("at") {
                self.i += 1;
                return self.target();
            }
        }
        let x = self.number().ok_or_else(|| anyhow!("expected x y or #id"))?;
        let y = self.number().ok_or_else(|| anyhow!("expected y"))?;
        Ok(Target::Point { x, y })
    }
    fn opt_target(&mut self) -> Result<Option<Target>> {
        if self.done() || matches!(self.toks.get(self.i), Some(Tok::Str(_))) {
            return Ok(None);
        }
        self.target().map(Some)
    }
}

/// Parses one line. `Ok(None)` for blank lines, comments and prose the model
/// should not have written; `Err` for a command with bad arguments.
pub fn parse_line(raw: &str) -> Result<Option<Cmd>> {
    let line = raw.trim().trim_start_matches(['-', '*', '>', '`']).trim().trim_end_matches('`').trim();
    if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
        return Ok(None);
    }
    // Tolerate "1. click 10 20" numbering.
    let line = match line.split_once(". ") {
        Some((n, rest)) if n.chars().all(|c| c.is_ascii_digit()) => rest,
        _ => line,
    };
    let toks = tokenize(line)?;
    let verb = match toks.first() {
        Some(Tok::Word(w)) => w.to_ascii_lowercase().trim_end_matches(':').to_string(),
        _ => return Ok(None),
    };
    let mut a = Args { toks, i: 1 };
    let click = |a: &mut Args, button: Btn, count: u32| -> Result<Cmd> {
        let target = if a.done() { Target::Here } else { a.target()? };
        let label = a.opt_str();
        Ok(Cmd::Click { target, button, count, label })
    };
    let cmd = match verb.as_str() {
        "click" | "left_click" | "tap" => click(&mut a, Btn::Left, 1)?,
        "double_click" | "doubleclick" | "dblclick" => click(&mut a, Btn::Left, 2)?,
        "triple_click" => click(&mut a, Btn::Left, 3)?,
        "right_click" | "rightclick" => click(&mut a, Btn::Right, 1)?,
        "middle_click" => click(&mut a, Btn::Middle, 1)?,
        "move" | "point" | "hover" | "mouse_move" => Cmd::Move { target: a.target()? },
        "drag" => {
            let from = a.target()?;
            if a.peek_word().map(|w| w.eq_ignore_ascii_case("to")).unwrap_or(false) {
                a.i += 1;
            }
            let to = a.target()?;
            Cmd::Drag { from, to }
        }
        "type" | "write" => {
            let text = a.text()?;
            let enter = a
                .peek_word()
                .map(|w| matches!(w.to_ascii_lowercase().as_str(), "enter" | "submit" | "return"))
                .unwrap_or(false);
            Cmd::Type { text, enter }
        }
        "press" | "key" | "hotkey" | "keys" => {
            let chord = a.text()?.to_ascii_lowercase().replace(' ', "+");
            if chord.is_empty() {
                bail!("missing key");
            }
            Cmd::Press { chord }
        }
        "scroll" => {
            let dir = match a.peek_word().map(|w| w.to_ascii_lowercase()) {
                Some(d) if d == "up" => ScrollDir::Up,
                Some(d) if d == "down" => ScrollDir::Down,
                Some(d) if d == "left" => ScrollDir::Left,
                Some(d) if d == "right" => ScrollDir::Right,
                _ => bail!("scroll needs up, down, left or right"),
            };
            a.i += 1;
            let amount = a.number().map(|n| n as i32).unwrap_or(3).clamp(1, 50);
            let at = a.opt_target()?;
            Cmd::Scroll { dir, amount, at }
        }
        "open" | "launch" | "goto" | "go_to" | "navigate" => Cmd::Open { target: a.text()? },
        "wait" | "sleep" => {
            let ms = a.number().unwrap_or(500.0);
            // Accept seconds when the model writes "wait 2".
            let ms = if ms < 30.0 { ms * 1000.0 } else { ms };
            Cmd::Wait { ms: (ms as u64).min(10_000) }
        }
        "say" | "speak" => Cmd::Say { text: a.text()? },
        "answer" | "reply" => Cmd::Answer { text: a.text()? },
        "done" | "finish" | "finished" | "complete" => {
            Cmd::Done { summary: if a.done() { String::new() } else { a.text()? } }
        }
        "ask" | "question" => Cmd::Ask { question: a.text()? },
        _ => return Ok(None),
    };
    Ok(Some(cmd))
}

/// The modifier that means "command" on this platform: cmd on macOS, ctrl elsewhere.
pub fn platform_mod() -> &'static str {
    if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    }
}

/// Whether `k` (already normalised by `split_chord`) names a key.
pub fn is_key_name(k: &str) -> bool {
    const NAMED: &[&str] = &[
        "ctrl",
        "shift",
        "alt",
        "cmd",
        "mod",
        "enter",
        "tab",
        "escape",
        "space",
        "backspace",
        "delete",
        "home",
        "end",
        "pageup",
        "pagedown",
        "up",
        "down",
        "left",
        "right",
        "capslock",
        "plus",
        "minus",
        "f1",
        "f2",
        "f3",
        "f4",
        "f5",
        "f6",
        "f7",
        "f8",
        "f9",
        "f10",
        "f11",
        "f12",
    ];
    NAMED.contains(&k) || k.chars().count() == 1
}

/// Requests that need no model. Returns the commands, or `None` to go to the model.
pub fn instant(request: &str) -> Option<Vec<Cmd>> {
    let r = request.trim().trim_end_matches(['.', '!']).to_lowercase();
    let r = r.as_str();
    let m = platform_mod();
    let press = |c: &str| vec![Cmd::Press { chord: c.replace("mod", m) }];

    let fixed: &[(&[&str], &str)] = &[
        (&["new tab", "open a new tab", "naya tab", "naya tab kholo"], "mod+t"),
        (&["next tab", "agla tab"], "ctrl+tab"),
        (&["previous tab", "prev tab", "pichla tab"], "ctrl+shift+tab"),
        (&["reopen tab", "reopen closed tab"], "mod+shift+t"),
        (&["zoom in"], "mod+="),
        (&["zoom out"], "mod+-"),
        (&["reset zoom", "actual size"], "mod+0"),
        (&["copy", "copy that"], "mod+c"),
        (&["paste", "paste it"], "mod+v"),
        (&["cut"], "mod+x"),
        (&["undo"], "mod+z"),
        (&["redo"], "mod+shift+z"),
        (&["select all"], "mod+a"),
        (&["save", "save it", "save file"], "mod+s"),
        (&["find", "find on page", "open find"], "mod+f"),
        (&["go back", "back", "wapis jao"], "alt+left"),
        (&["go forward", "forward"], "alt+right"),
        (&["refresh", "reload", "refresh page"], "f5"),
        (&["press enter", "enter", "hit enter"], "enter"),
        (&["escape", "press escape"], "escape"),
        (&["address bar", "focus address bar"], "mod+l"),
    ];
    for (phrases, chord) in fixed {
        if phrases.contains(&r) {
            return Some(press(chord));
        }
    }

    static RE_SCROLL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:scroll|page)\s+(up|down|left|right)(?:\s+(?:a\s+)?(little|lot|bit|more))?(?:\s+(\d+))?$")
            .unwrap()
    });
    static RE_URDU: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:thora\s+)?(neeche|neechay|niche|upar|oopar)(?:\s+scroll)?(?:\s+(?:karo|kro|kar do))?$")
            .unwrap()
    });
    static RE_OPEN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:open|go to|visit|kholo)\s+((?:https?://)?[a-z0-9][a-z0-9.-]*\.[a-z]{2,}(?:/\S*)?)$").unwrap()
    });
    let re_scroll = &*RE_SCROLL;
    if let Some(c) = re_scroll.captures(r) {
        let dir = match &c[1] {
            "up" => ScrollDir::Up,
            "down" => ScrollDir::Down,
            "left" => ScrollDir::Left,
            _ => ScrollDir::Right,
        };
        let mut amount = c.get(3).and_then(|n| n.as_str().parse().ok()).unwrap_or(5);
        match c.get(2).map(|m| m.as_str()) {
            Some("little") | Some("bit") => amount = 2,
            Some("lot") => amount = 15,
            _ => {}
        }
        return Some(vec![Cmd::Scroll { dir, amount, at: None }]);
    }
    // Roman Urdu: "neeche scroll karo", "upar scroll karo", "thora neeche".
    let re_urdu = &*RE_URDU;
    if let Some(c) = re_urdu.captures(r) {
        let dir = if c[1].starts_with('n') { ScrollDir::Down } else { ScrollDir::Up };
        let amount = if r.starts_with("thora") { 2 } else { 5 };
        return Some(vec![Cmd::Scroll { dir, amount, at: None }]);
    }
    if let Some(rest) = r.strip_prefix("press ") {
        let chord = rest.replace("control", "ctrl").replace(" and ", "+").replace(' ', "+");
        // Only real key names: "press the search button" is a job for the model.
        if crate::desk::split_chord(&chord).iter().all(|k| is_key_name(k)) {
            return Some(press(&chord));
        }
        return None;
    }
    // Only quoted text: "type a letter to Ali in notepad" is a task, not text.
    if let Some(rest) = request.trim().strip_prefix("type ").or_else(|| request.trim().strip_prefix("Type ")) {
        let rest = rest.trim();
        if rest.len() >= 2 && rest.starts_with('"') && rest.ends_with('"') {
            let text = rest[1..rest.len() - 1].to_string();
            if !text.is_empty() {
                return Some(vec![Cmd::Type { text, enter: false }]);
            }
        }
    }
    let re_open = &*RE_OPEN;
    if let Some(c) = re_open.captures(r) {
        let mut url = c[1].to_string();
        if !url.starts_with("http") {
            url = format!("https://{url}");
        }
        return Some(vec![Cmd::Open { target: url }]);
    }
    if matches!(r, "click" | "click here" | "yahan click karo") {
        return Some(vec![Cmd::Click { target: Target::Here, button: Btn::Left, count: 1, label: None }]);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Cmd {
        parse_line(s).unwrap().unwrap()
    }

    #[test]
    fn parses_the_grammar() {
        assert_eq!(
            p("click 640 360 \"Send\""),
            Cmd::Click {
                target: Target::Point { x: 640.0, y: 360.0 },
                button: Btn::Left,
                count: 1,
                label: Some("Send".into())
            }
        );
        assert_eq!(
            p("click #12"),
            Cmd::Click { target: Target::Element { id: 12 }, button: Btn::Left, count: 1, label: None }
        );
        assert_eq!(p("double_click 1, 2").to_string(), "double_click 1 2");
        assert_eq!(p("type \"hello \\\"you\\\"\" enter"), Cmd::Type { text: "hello \"you\"".into(), enter: true });
        assert_eq!(p("type hello world"), Cmd::Type { text: "hello world".into(), enter: false });
        assert_eq!(p("press Ctrl+Shift+T"), Cmd::Press { chord: "ctrl+shift+t".into() });
        assert_eq!(
            p("scroll down 4 at 100 200"),
            Cmd::Scroll { dir: ScrollDir::Down, amount: 4, at: Some(Target::Point { x: 100.0, y: 200.0 }) }
        );
        assert_eq!(
            p("scroll up #3"),
            Cmd::Scroll { dir: ScrollDir::Up, amount: 3, at: Some(Target::Element { id: 3 }) }
        );
        assert_eq!(
            p("drag 1 2 to 3 4"),
            Cmd::Drag { from: Target::Point { x: 1.0, y: 2.0 }, to: Target::Point { x: 3.0, y: 4.0 } }
        );
        assert_eq!(p("wait 2"), Cmd::Wait { ms: 2000 });
        assert_eq!(p("- done \"ok\""), Cmd::Done { summary: "ok".into() });
        assert_eq!(p("2. open \"notepad\""), Cmd::Open { target: "notepad".into() });
        assert_eq!(p("click"), Cmd::Click { target: Target::Here, button: Btn::Left, count: 1, label: None });
    }

    #[test]
    fn ignores_prose_and_rejects_bad_args() {
        assert!(parse_line("I will now click the button").unwrap().is_none());
        assert!(parse_line("").unwrap().is_none());
        assert!(parse_line("click #x").is_err());
        assert!(parse_line("type \"unclosed").is_err());
        assert!(parse_line("scroll sideways").is_err());
    }

    #[test]
    fn display_round_trips() {
        for s in
            ["click 10 20 \"OK\"", "type \"a\\nb\" enter", "scroll left 2 at #4", "press alt+f4", "ask \"which one?\""]
        {
            assert_eq!(p(s).to_string(), s);
            assert_eq!(p(&p(s).to_string()), p(s));
        }
    }

    #[test]
    fn instant_commands() {
        assert_eq!(
            instant("Scroll down a little"),
            Some(vec![Cmd::Scroll { dir: ScrollDir::Down, amount: 2, at: None }])
        );
        assert_eq!(
            instant("neeche scroll karo"),
            Some(vec![Cmd::Scroll { dir: ScrollDir::Down, amount: 5, at: None }])
        );
        assert_eq!(instant("upar"), Some(vec![Cmd::Scroll { dir: ScrollDir::Up, amount: 5, at: None }]));
        assert_eq!(instant("press control and c"), Some(vec![Cmd::Press { chord: "ctrl+c".into() }]));
        assert_eq!(instant("open github.com"), Some(vec![Cmd::Open { target: "https://github.com".into() }]));
        assert!(instant("book me a flight to Dubai").is_none());
        assert!(instant("press the search button").is_none());
        assert!(instant("type a letter to Ali in notepad").is_none());
        assert_eq!(instant("type \"hello\""), Some(vec![Cmd::Type { text: "hello".into(), enter: false }]));
        assert_eq!(instant("press alt f4"), Some(vec![Cmd::Press { chord: "alt+f4".into() }]));
        assert!(instant("open the settings and turn on dark mode").is_none());
        let tab = instant("new tab").unwrap();
        assert_eq!(tab, vec![Cmd::Press { chord: format!("{}+t", platform_mod()) }]);
    }
}
