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
    Click {
        target: Target,
        button: Btn,
        count: u32,
        label: Option<String>,
    },
    Move {
        target: Target,
    },
    Drag {
        from: Target,
        to: Target,
    },
    Type {
        text: String,
        enter: bool,
    },
    Press {
        chord: String,
    },
    Scroll {
        dir: ScrollDir,
        amount: i32,
        at: Option<Target>,
    },
    Open {
        target: String,
    },
    Wait {
        ms: u64,
    },
    Say {
        text: String,
    },
    Answer {
        text: String,
    },
    Done {
        summary: String,
    },
    Ask {
        question: String,
    },
    /// Ask the person for a password, PIN or code and type it. The model never sees it.
    TypeSecret {
        label: String,
        enter: bool,
    },
    /// Type the current authenticator code for a vault entry, or the code
    /// texted to the phone (`sms`). The model never sees the code.
    TypeOtp {
        name: String,
        enter: bool,
    },
    /// Make a strong password, save it in the vault for this site and type it.
    NewPassword {
        name: String,
        enter: bool,
    },
    /// Save an authenticator setup key shown on the screen into the vault.
    SaveTotp {
        name: String,
        key: String,
    },
    /// Read the text on the screen (or a region of it) with OCR.
    ReadText {
        region: Option<(i32, i32, i32, i32)>,
    },
    /// Read what is on the clipboard.
    ClipboardGet,
    /// Put text on the clipboard.
    ClipboardSet {
        text: String,
    },
    /// Run a shell command (PowerShell on Windows, sh elsewhere) and read its output.
    Shell {
        command: String,
    },
    WriteFile {
        path: String,
        content: String,
    },
    ReadFile {
        path: String,
    },
    ListDir {
        path: String,
    },
    MakeDir {
        path: String,
    },
    /// Moves to the Recycle Bin / Trash. Never deletes permanently.
    Delete {
        path: String,
    },
    MoveFile {
        from: String,
        to: String,
    },
    BrowserOpen {
        url: String,
    },
    /// Long pages come in parts, starting with what is in view.
    BrowserRead {
        part: u32,
    },
    /// Looks for words on the page: the controls and the text around them.
    BrowserFind {
        text: String,
    },
    BrowserClick {
        target: String,
    },
    BrowserType {
        target: String,
        text: String,
        enter: bool,
    },
    BrowserBack,
    /// Choose an option of a drop-down by its text.
    BrowserSelect {
        target: String,
        option: String,
    },
    /// Put a file into a file field, with no file dialog.
    BrowserUpload {
        target: String,
        path: String,
    },
    BrowserScroll {
        dir: ScrollDir,
        amount: i32,
    },
    BrowserPress {
        key: String,
    },
    /// Wait until some text is on the page.
    BrowserWait {
        text: String,
    },
    BrowserTabs,
    /// Gmail, Calendar and Drive, by the names in `google.rs`.
    Google {
        what: String,
        args: Vec<String>,
    },
    /// `which`: a number from browser_tabs, `new` or `close`.
    BrowserTab {
        which: String,
    },
    /// List the open windows.
    Windows,
    /// focus, maximize, minimize, restore or close the window whose title has `title`.
    Window {
        action: WinAction,
        title: String,
    },
    /// Keep a fact for the rest of this task.
    Note {
        text: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WinAction {
    Focus,
    Maximize,
    Minimize,
    Restore,
    Close,
}

impl WinAction {
    pub fn name(self) -> &'static str {
        match self {
            WinAction::Focus => "focus",
            WinAction::Maximize => "maximize",
            WinAction::Minimize => "minimize",
            WinAction::Restore => "restore",
            WinAction::Close => "close",
        }
    }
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
                | Cmd::TypeSecret { .. }
                | Cmd::TypeOtp { .. }
                | Cmd::NewPassword { .. }
        )
    }

    /// Whether the command uses the vault.
    pub fn is_vault(&self) -> bool {
        matches!(self, Cmd::TypeSecret { .. } | Cmd::TypeOtp { .. } | Cmd::NewPassword { .. } | Cmd::SaveTotp { .. })
    }

    /// Whether the command works on files, the shell or the browser rather than the screen.
    pub fn is_tool(&self) -> bool {
        matches!(
            self,
            Cmd::Shell { .. }
                | Cmd::WriteFile { .. }
                | Cmd::ReadFile { .. }
                | Cmd::ListDir { .. }
                | Cmd::MakeDir { .. }
                | Cmd::Delete { .. }
                | Cmd::MoveFile { .. }
                | Cmd::BrowserOpen { .. }
                | Cmd::ReadText { .. }
                | Cmd::ClipboardGet
                | Cmd::ClipboardSet { .. }
                | Cmd::BrowserRead { .. }
                | Cmd::BrowserFind { .. }
                | Cmd::BrowserClick { .. }
                | Cmd::BrowserType { .. }
                | Cmd::BrowserBack
                | Cmd::BrowserSelect { .. }
                | Cmd::BrowserUpload { .. }
                | Cmd::BrowserScroll { .. }
                | Cmd::BrowserPress { .. }
                | Cmd::BrowserWait { .. }
                | Cmd::BrowserTabs
                | Cmd::BrowserTab { .. }
                | Cmd::Google { .. }
                | Cmd::Windows
                | Cmd::Window { .. }
        )
    }

    /// Whether the model must read the result before it can write its next line.
    pub fn needs_reading(&self) -> bool {
        matches!(
            self,
            Cmd::Shell { .. }
                | Cmd::ReadFile { .. }
                | Cmd::ListDir { .. }
                | Cmd::ReadText { .. }
                | Cmd::ClipboardGet
                | Cmd::Windows
                | Cmd::BrowserRead { .. }
                | Cmd::BrowserFind { .. }
                | Cmd::BrowserOpen { .. }
                | Cmd::BrowserClick { .. }
                | Cmd::BrowserBack
                | Cmd::BrowserScroll { .. }
                | Cmd::BrowserWait { .. }
                | Cmd::BrowserTabs
                | Cmd::BrowserTab { .. }
                | Cmd::Google { .. }
                | Cmd::BrowserType { enter: true, .. }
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

/// Text arguments: \n, \t and \\ are escapes.
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.peek().copied() {
                Some('n') => {
                    it.next();
                    out.push('\n');
                }
                Some('t') => {
                    it.next();
                    out.push('\t');
                }
                Some('\\') => {
                    it.next();
                    out.push('\\');
                }
                _ => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Path arguments: backslashes are literal, a doubled one counts once.
fn path_arg(s: &str) -> String {
    s.replace("\\\\", "\\")
}

/// Quotes without escaping backslashes, for shell commands.
fn quote_raw(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\\\""))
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
            Cmd::TypeSecret { label, enter } => {
                write!(f, "type_secret {}", quote(label))?;
                if *enter {
                    write!(f, " enter")?;
                }
                Ok(())
            }
            Cmd::TypeOtp { name, enter } => write!(f, "type_otp {}{}", quote(name), if *enter { " enter" } else { "" }),
            Cmd::NewPassword { name, enter } => {
                write!(f, "new_password {}{}", quote(name), if *enter { " enter" } else { "" })
            }
            // The key stays out of logs and the timeline.
            Cmd::SaveTotp { name, .. } => write!(f, "save_totp {} \"***\"", quote(name)),
            Cmd::ReadText { region: None } => write!(f, "read_text"),
            Cmd::ReadText { region: Some((x, y, w, h)) } => write!(f, "read_text {x} {y} {w} {h}"),
            Cmd::ClipboardGet => write!(f, "clipboard_get"),
            Cmd::ClipboardSet { text } => write!(f, "clipboard_set {}", quote(text)),
            Cmd::Shell { command } => write!(f, "run {}", quote_raw(command)),
            Cmd::WriteFile { path, content } => write!(f, "write_file {} {}", quote(path), quote(content)),
            Cmd::ReadFile { path } => write!(f, "read_file {}", quote(path)),
            Cmd::ListDir { path } => write!(f, "list {}", quote(path)),
            Cmd::MakeDir { path } => write!(f, "mkdir {}", quote(path)),
            Cmd::Delete { path } => write!(f, "delete {}", quote(path)),
            Cmd::MoveFile { from, to } => write!(f, "move_file {} {}", quote(from), quote(to)),
            Cmd::Google { what, args } => {
                write!(f, "{what}")?;
                args.iter().try_for_each(|a| write!(f, " {}", quote(a)))
            }
            Cmd::BrowserOpen { url } => write!(f, "browser_open {}", quote(url)),
            Cmd::BrowserRead { part: 1 } => write!(f, "browser_read"),
            Cmd::BrowserRead { part } => write!(f, "browser_read {part}"),
            Cmd::BrowserFind { text } => write!(f, "browser_find {}", quote(text)),
            Cmd::BrowserClick { target } => write!(f, "browser_click {}", quote(target)),
            Cmd::BrowserType { target, text, enter } => {
                write!(f, "browser_type {} {}", quote(target), quote(text))?;
                if *enter {
                    write!(f, " enter")?;
                }
                Ok(())
            }
            Cmd::BrowserBack => write!(f, "browser_back"),
            Cmd::BrowserSelect { target, option } => write!(f, "browser_select {} {}", quote(target), quote(option)),
            Cmd::BrowserUpload { target, path } => write!(f, "browser_upload {} {}", quote(target), quote(path)),
            Cmd::BrowserScroll { dir, amount } => {
                write!(f, "browser_scroll {} {amount}", format!("{dir:?}").to_lowercase())
            }
            Cmd::BrowserPress { key } => write!(f, "browser_press {key}"),
            Cmd::BrowserWait { text } => write!(f, "browser_wait {}", quote(text)),
            Cmd::BrowserTabs => write!(f, "browser_tabs"),
            Cmd::BrowserTab { which } => write!(f, "browser_tab {which}"),
            Cmd::Windows => write!(f, "windows"),
            Cmd::Window { action, title } => write!(f, "{}_window {}", action.name(), quote(title)),
            Cmd::Note { text } => write!(f, "note {}", quote(text)),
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
                    // Strings stay raw here; only an escaped quote or an escaped
                    // backslash pair is consumed together. Each argument decides
                    // later whether \n means a newline (text) or not (paths, shell).
                    match chars.peek().copied() {
                        Some(q) if q == close || q == '"' => {
                            chars.next();
                            s.push(q);
                        }
                        Some('\\') => {
                            chars.next();
                            s.push_str("\\\\");
                        }
                        _ => s.push('\\'),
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
    fn text_esc(&mut self) -> Result<String> {
        self.text().map(|t| unescape(&t))
    }
    fn path(&mut self) -> Result<String> {
        self.text().map(|t| path_arg(&t))
    }
    fn need_str(&mut self, what: &str) -> Result<String> {
        self.opt_str().ok_or_else(|| anyhow!("{what} must be in quotes"))
    }
    fn enter_flag(&mut self) -> bool {
        let yes = self
            .peek_word()
            .map(|w| matches!(w.to_ascii_lowercase().as_str(), "enter" | "submit" | "return"))
            .unwrap_or(false);
        if yes {
            self.i += 1;
        }
        yes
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
    // Shell commands keep their raw text when not quoted: commas, brackets and
    // apostrophes are part of the command.
    if let Some((verb, rest)) = line.split_once(char::is_whitespace) {
        let v = verb.to_ascii_lowercase();
        let rest = rest.trim();
        if matches!(v.as_str(), "run" | "shell" | "exec" | "cmd" | "powershell")
            && !rest.is_empty()
            && !rest.starts_with('"')
        {
            return Ok(Some(Cmd::Shell { command: rest.to_string() }));
        }
    }
    let toks = tokenize(line)?;
    let verb = match toks.first() {
        Some(Tok::Word(w)) => w.to_ascii_lowercase().trim_end_matches(':').to_string(),
        _ => return Ok(None),
    };
    let mut a = Args { toks, i: 1 };
    let click = |a: &mut Args, button: Btn, count: u32| -> Result<Cmd> {
        let target = if a.done() { Target::Here } else { a.target()? };
        let label = a.opt_str().map(|l| unescape(&l));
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
            let text = a.text_esc()?;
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
        "open" | "launch" | "goto" | "go_to" | "navigate" => Cmd::Open { target: a.path()? },
        "wait" | "sleep" => {
            let ms = a.number().unwrap_or(500.0);
            // Accept seconds when the model writes "wait 2".
            let ms = if ms < 30.0 { ms * 1000.0 } else { ms };
            Cmd::Wait { ms: (ms as u64).min(10_000) }
        }
        "say" | "speak" => Cmd::Say { text: a.text_esc()? },
        "answer" | "reply" => Cmd::Answer { text: a.text_esc()? },
        "done" | "finish" | "finished" | "complete" => {
            Cmd::Done { summary: if a.done() { String::new() } else { a.text_esc()? } }
        }
        "ask" | "question" => Cmd::Ask { question: a.text_esc()? },
        "type_secret" | "secret" | "type_password" => {
            let label = a.opt_str().map(|l| unescape(&l)).unwrap_or_else(|| "password".into());
            Cmd::TypeSecret { label, enter: a.enter_flag() }
        }
        "type_otp" | "otp" | "type_code" | "type_2fa" => {
            let name = a.opt_str().map(|l| unescape(&l)).unwrap_or_else(|| "sms".into());
            Cmd::TypeOtp { name, enter: a.enter_flag() }
        }
        "new_password" | "generate_password" | "make_password" => {
            let name = unescape(&a.need_str("name")?);
            Cmd::NewPassword { name, enter: a.enter_flag() }
        }
        "save_totp" | "save_2fa" | "save_authenticator" | "save_otp_key" => {
            let name = unescape(&a.need_str("name")?);
            let key = unescape(&a.need_str("key")?);
            Cmd::SaveTotp { name, key }
        }
        "read_text" | "ocr" | "read_screen" => {
            let mut nums = vec![];
            while let Some(n) = a.number() {
                nums.push(n as i32);
            }
            match nums.as_slice() {
                [] => Cmd::ReadText { region: None },
                [x, y, w, h] => Cmd::ReadText { region: Some((*x, *y, *w, *h)) },
                _ => bail!("read_text takes no numbers, or X Y W H"),
            }
        }
        "clipboard_get" | "get_clipboard" | "read_clipboard" => Cmd::ClipboardGet,
        "clipboard_set" | "set_clipboard" | "copy_text" => Cmd::ClipboardSet { text: a.text_esc()? },
        "run" | "shell" | "exec" | "cmd" | "powershell" => Cmd::Shell { command: a.text()? },
        "write_file" | "create_file" | "save_file" => {
            let path = path_arg(&a.need_str("path")?);
            let content = unescape(&a.opt_str().unwrap_or_default());
            Cmd::WriteFile { path, content }
        }
        "read_file" | "cat" => Cmd::ReadFile { path: a.path()? },
        "list" | "ls" | "dir" | "list_dir" => Cmd::ListDir { path: if a.done() { ".".into() } else { a.path()? } },
        "mkdir" | "make_dir" | "create_folder" | "new_folder" => Cmd::MakeDir { path: a.path()? },
        "delete" | "trash" | "delete_file" | "delete_folder" | "remove" => Cmd::Delete { path: a.path()? },
        "move_file" | "rename" | "mv" => {
            let from = path_arg(&a.need_str("from")?);
            let to = path_arg(&a.need_str("to")?);
            Cmd::MoveFile { from, to }
        }
        "gmail_search" | "gmail_read" | "gmail_draft" | "calendar_list" | "calendar_add" | "drive_search"
        | "drive_read" => {
            let least = match verb.as_str() {
                "calendar_list" => 0,
                "gmail_draft" => 3,
                "calendar_add" => 2,
                _ => 1,
            };
            let mut args = Vec::new();
            while let (Some(t), true) = (a.toks.get(a.i).cloned(), args.len() < 3) {
                a.i += 1;
                args.push(match t {
                    Tok::Str(s) => unescape(&s),
                    Tok::Word(w) => w,
                });
            }
            if args.len() < least {
                bail!("{verb} needs {least} value(s), each in quotes");
            }
            Cmd::Google { what: verb.clone(), args }
        }
        "browser_open" | "browser_goto" | "browse" => Cmd::BrowserOpen { url: a.path()? },
        "browser_read" | "read_page" => Cmd::BrowserRead { part: a.number().map(|n| n.max(1.0) as u32).unwrap_or(1) },
        "browser_find" | "find_on_page" => Cmd::BrowserFind { text: a.text_esc()? },
        "browser_click" => Cmd::BrowserClick { target: a.text_esc()? },
        "browser_type" | "browser_fill" => {
            let target = unescape(&a.need_str("target")?);
            let text = unescape(&a.need_str("text")?);
            Cmd::BrowserType { target, text, enter: a.enter_flag() }
        }
        "browser_back" => Cmd::BrowserBack,
        "browser_select" | "browser_choose" => {
            let target = unescape(&a.need_str("target")?);
            let option = unescape(&a.need_str("option")?);
            Cmd::BrowserSelect { target, option }
        }
        "browser_upload" => {
            let target = unescape(&a.need_str("target")?);
            let path = path_arg(&a.need_str("path")?);
            Cmd::BrowserUpload { target, path }
        }
        "browser_scroll" => {
            let dir = match a.peek_word().map(|w| w.to_ascii_lowercase()).as_deref() {
                Some("up") => ScrollDir::Up,
                Some("left") => ScrollDir::Left,
                Some("right") => ScrollDir::Right,
                _ => ScrollDir::Down,
            };
            if a.peek_word().is_some_and(|w| w.parse::<f32>().is_err()) {
                a.i += 1;
            }
            Cmd::BrowserScroll { dir, amount: a.number().map(|n| n as i32).unwrap_or(1).clamp(1, 50) }
        }
        "browser_press" | "browser_key" => Cmd::BrowserPress { key: a.text()? },
        "browser_wait" | "browser_wait_for" => Cmd::BrowserWait { text: a.text_esc()? },
        "browser_tabs" => Cmd::BrowserTabs,
        "browser_tab" | "browser_new_tab" | "browser_close_tab" => {
            let which = match verb.as_str() {
                "browser_new_tab" => "new".to_string(),
                "browser_close_tab" => "close".to_string(),
                _ => a.text()?.to_lowercase(),
            };
            if !matches!(which.as_str(), "new" | "close") && which.parse::<usize>().is_err() {
                bail!("browser_tab takes a number from browser_tabs, new or close");
            }
            Cmd::BrowserTab { which }
        }
        "windows" | "list_windows" => Cmd::Windows,
        "focus_window" | "switch_to" | "focus" => Cmd::Window { action: WinAction::Focus, title: a.text_esc()? },
        "maximize_window" | "maximize" => Cmd::Window { action: WinAction::Maximize, title: a.text_esc()? },
        "minimize_window" | "minimize" => Cmd::Window { action: WinAction::Minimize, title: a.text_esc()? },
        "restore_window" => Cmd::Window { action: WinAction::Restore, title: a.text_esc()? },
        "close_window" => Cmd::Window { action: WinAction::Close, title: a.text_esc()? },
        "note" | "remember_for_task" => Cmd::Note { text: a.text_esc()? },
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
/// The short commands in Urdu script, as the Latin ones below know them. A sentence
/// with any other word in it stays as it is and goes to the AI.
fn from_urdu(r: &str) -> String {
    if !r.chars().any(|c| ('\u{0600}'..='\u{06ff}').contains(&c)) {
        return r.into();
    }
    // Arabic keyboards write some letters with another code.
    let r = r.replace('ي', "ی").replace('ك', "ک").replace(['۔', '،'], "");
    let words: Vec<&str> = r.split_whitespace().collect();
    match words.join(" ").as_str() {
        "نیا ٹیب" | "نیا ٹیب کھولو" | "نیا ٹیب کھولیں" => return "new tab".into(),
        "اگلا ٹیب" => return "next tab".into(),
        "پچھلا ٹیب" => return "previous tab".into(),
        "کاپی" | "کاپی کرو" | "کاپی کریں" => return "copy".into(),
        "پیسٹ" | "پیسٹ کرو" | "پیسٹ کریں" => return "paste".into(),
        "محفوظ کرو" | "محفوظ کریں" | "سیو کرو" | "سیو کریں" | "سیو" => {
            return "save".into()
        }
        "واپس جاؤ" | "واپس جائیں" | "پیچھے جاؤ" => return "back".into(),
        "تازہ کرو" | "ریفریش" | "ریفریش کرو" | "ریفریش کریں" => {
            return "refresh".into()
        }
        "سب منتخب کرو" | "سب منتخب کریں" | "سب سلیکٹ کرو" | "سب سلیکٹ کریں" => {
            return "select all".into()
        }
        _ => {}
    }
    let known = |w: &&str| ["نیچے", "اوپر", "تھوڑا", "ذرا", "اسکرول", "سکرول", "کرو", "کریں", "جاؤ"].contains(w);
    if words.iter().all(known) {
        let few = if words.iter().any(|w| ["تھوڑا", "ذرا"].contains(w)) { " a little" } else { "" };
        match (words.contains(&"نیچے"), words.contains(&"اوپر")) {
            (true, false) => return format!("scroll down{few}"),
            (false, true) => return format!("scroll up{few}"),
            _ => {}
        }
    }
    r
}

pub fn instant(request: &str) -> Option<Vec<Cmd>> {
    let r = request.trim().trim_end_matches(['.', '!']).to_lowercase();
    let r = from_urdu(&r);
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
    fn parses_tool_commands() {
        assert_eq!(p("run \"git status\""), Cmd::Shell { command: "git status".into() });
        assert_eq!(
            p("write_file \"src/main.rs\" \"fn main() {}\\n\""),
            Cmd::WriteFile { path: "src/main.rs".into(), content: "fn main() {}\n".into() }
        );
        assert_eq!(p("mkdir \"C:/Users/q/demo\""), Cmd::MakeDir { path: "C:/Users/q/demo".into() });
        assert_eq!(p("delete \"old\""), Cmd::Delete { path: "old".into() });
        assert_eq!(p("move_file \"a\" \"b\""), Cmd::MoveFile { from: "a".into(), to: "b".into() });
        assert_eq!(p("list"), Cmd::ListDir { path: ".".into() });
        assert_eq!(
            p("type_secret \"GitHub password\" enter"),
            Cmd::TypeSecret { label: "GitHub password".into(), enter: true }
        );
        assert_eq!(p("browser_open \"https://x.com\""), Cmd::BrowserOpen { url: "https://x.com".into() });
        assert_eq!(p("browser_read"), Cmd::BrowserRead { part: 1 });
        assert_eq!(p("browser_read 3"), Cmd::BrowserRead { part: 3 });
        assert_eq!(p("browser_find \"opening hours\"").to_string(), "browser_find \"opening hours\"");
        assert_eq!(p("browser_click \"[4]\""), Cmd::BrowserClick { target: "[4]".into() });
        assert_eq!(
            p("browser_type \"Search\" \"rust\" enter"),
            Cmd::BrowserType { target: "Search".into(), text: "rust".into(), enter: true }
        );
        assert!(parse_line("move_file a b").is_err());
        assert_eq!(p("run echo it's (a, b)"), Cmd::Shell { command: "echo it's (a, b)".into() });
        assert_eq!(p("mkdir \"C:\\Users\\q\\new folder\""), Cmd::MakeDir { path: "C:\\Users\\q\\new folder".into() });
        assert_eq!(
            p("read_file \"C:\\temp\\new\\notes.txt\""),
            Cmd::ReadFile { path: "C:\\temp\\new\\notes.txt".into() }
        );
        assert_eq!(p("delete \"C:\\\\temp\""), Cmd::Delete { path: "C:\\temp".into() });
        assert_eq!(
            p("run \"findstr \\\"a b\\\" C:\\temp\\x.txt\""),
            Cmd::Shell { command: "findstr \"a b\" C:\\temp\\x.txt".into() }
        );
        for c in [
            Cmd::Shell { command: "dir C:\\temp \"x\"".into() },
            Cmd::Delete { path: "C:\\new\\t.txt".into() },
            Cmd::Type { text: "a\\b\nc".into(), enter: false },
        ] {
            assert_eq!(p(&c.to_string()), c, "{c}");
        }
        for s in [
            "run \"ls -la\"",
            "type_secret \"PIN\"",
            "browser_type \"q\" \"x\" enter",
            "write_file \"a.txt\" \"hi\\nthere\"",
        ] {
            assert_eq!(p(&p(s).to_string()), p(s));
        }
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
        assert_eq!(instant("نیچے اسکرول کرو"), instant("scroll down"));
        assert_eq!(instant("تھوڑا اوپر کریں۔"), instant("scroll up a little"));
        assert_eq!(instant("نیا ٹیب کھولو"), instant("new tab"));
        assert!(instant("نیچے والی فائل کھولو").is_none() && instant("فائل محفوظ کرو اور بند کرو").is_none());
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
