//! Speaking out loud and turning recorded speech into text.
//!
//! Voices (`tts` in the config, or Voice in the app):
//! - `system` or `system:<name>`: a voice built into the OS. Offline.
//! - `gemini:<model>/<voice>`: 30 voices that follow a tone and an accent, with a free tier.
//! - `openai:<model>/<voice>`: OpenAI speech, also with tone and accent.
//! - `piper:<voice.onnx>`: Piper, a fast offline neural voice on the CPU. `seadive voice get urdu`
//!   downloads the program and an Urdu voice.
//! - `compat:<model>/<voice>@<base url>`: any OpenAI-compatible speech server,
//!   such as Kokoro-FastAPI on your own GPU: `compat:kokoro/af_heart@http://127.0.0.1:8880/v1`.
//! - `off`.
//!
//! A sentence may start with its tone in brackets, `[excited] It works!`; the
//! tone goes to voices that can act it and is never read out.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};

/// Name and character of Gemini's voices.
pub const GEMINI_VOICES: &[(&str, &str)] = &[
    ("Sulafat", "warm"),
    ("Aoede", "breezy"),
    ("Achird", "friendly"),
    ("Kore", "firm"),
    ("Puck", "upbeat"),
    ("Charon", "informative"),
    ("Zephyr", "bright"),
    ("Fenrir", "excitable"),
    ("Leda", "youthful"),
    ("Orus", "firm"),
    ("Callirrhoe", "easy-going"),
    ("Autonoe", "bright"),
    ("Enceladus", "breathy"),
    ("Iapetus", "clear"),
    ("Umbriel", "easy-going"),
    ("Algieba", "smooth"),
    ("Despina", "smooth"),
    ("Erinome", "clear"),
    ("Algenib", "gravelly"),
    ("Rasalgethi", "informative"),
    ("Laomedeia", "upbeat"),
    ("Achernar", "soft"),
    ("Alnilam", "firm"),
    ("Schedar", "even"),
    ("Gacrux", "mature"),
    ("Pulcherrima", "forward"),
    ("Zubenelgenubi", "casual"),
    ("Vindemiatrix", "gentle"),
    ("Sadachbia", "lively"),
    ("Sadaltager", "knowledgeable"),
];
const GEMINI_TTS: &str = "gemini-3.8-flash-tts";
const OPENAI_VOICES: &[&str] =
    &["alloy", "ash", "ballad", "coral", "echo", "fable", "nova", "onyx", "sage", "shimmer", "verse"];

/// How SeaDive sounds. Changes from the app apply to the next sentence.
#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub engine: String,
    pub urdu: Option<String>,
    pub tone: String,
    pub accent: String,
    pub speed: f32,
}

impl Style {
    pub fn of(cfg: &crate::config::Config) -> Self {
        Self {
            engine: cfg.tts.trim().to_string(),
            urdu: cfg.tts_urdu.clone().filter(|u| !u.trim().is_empty()),
            tone: cfg.voice_tone.clone(),
            accent: cfg.voice_accent.clone(),
            speed: cfg.voice_speed.clamp(0.5, 2.0),
        }
    }

    fn is_off(&self) -> bool {
        matches!(self.engine.as_str(), "" | "off" | "none")
    }

    /// The voice for this text.
    fn engine_for(&self, text: &str) -> String {
        if !is_urdu(text) {
            return self.engine.clone();
        }
        if let Some(u) = &self.urdu {
            return u.clone();
        }
        // These read Urdu themselves; the others need a downloaded Urdu voice.
        if self.engine.starts_with("gemini:") || self.engine.starts_with("openai:") {
            return self.engine.clone();
        }
        if self.engine.starts_with("piper:") && self.engine.contains("ur_PK") {
            return self.engine.clone();
        }
        match installed_piper().into_iter().find(|p| p.contains("ur_PK")) {
            Some(p) if urdu_script(text) => format!("piper:{p}"),
            _ => self.engine.clone(),
        }
    }

    /// The direction for voices that can act: tone, then accent.
    fn direction(&self, tag: Option<&str>, text: &str) -> String {
        let tone = match tag {
            Some(t) => t.to_string(),
            None if self.tone.trim().is_empty() || self.tone == "auto" => tone_of(text).to_string(),
            None => self.tone.clone(),
        };
        let accent = match self.accent.trim() {
            "" if is_urdu(text) => "Pakistani Urdu".to_string(),
            a => a.to_string(),
        };
        let mut d = tone;
        if !accent.is_empty() {
            d.push_str(&format!(", with a natural {accent} accent"));
        }
        if self.speed > 1.12 {
            d.push_str(", a little fast");
        } else if self.speed < 0.88 {
            d.push_str(", slowly and clearly");
        }
        d
    }
}

fn urdu_script(text: &str) -> bool {
    let letters = text.chars().filter(|c| c.is_alphabetic()).count();
    let arabic = text.chars().filter(|c| ('\u{0600}'..='\u{06FF}').contains(c) && c.is_alphabetic()).count();
    letters > 0 && arabic * 3 >= letters
}

/// Urdu in its own script or in Latin letters ("ho gaya, file bhej di").
pub fn is_urdu(text: &str) -> bool {
    const ROMAN: &[&str] = &[
        "hai", "hain", "nahi", "nahin", "kya", "kar", "karo", "karna", "karein", "raha", "rahi", "gaya", "gayi", "aap",
        "mein", "aur", "yeh", "woh", "ko", "ka", "ki", "ke", "tha", "thi", "bhi", "acha", "theek", "kholo", "band",
        "diya", "liya", "mera", "meri", "apna", "abhi", "bohat", "bahut", "kuch", "kaise", "kahan", "hoon", "gya",
        "wala",
    ];
    if urdu_script(text) {
        return true;
    }
    let low = text.to_lowercase();
    let words: Vec<&str> = low.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let hits = words.iter().filter(|w| ROMAN.contains(w)).count();
    let kinds = ROMAN.iter().filter(|r| words.contains(r)).count();
    kinds >= 2 && hits * 4 >= words.len()
}

/// A tone that fits the words, when nobody chose one.
fn tone_of(text: &str) -> &'static str {
    let t = text.to_lowercase();
    let has = |ws: &[&str]| ws.iter().any(|w| t.contains(w));
    if has(&[
        "sorry",
        "could not",
        "couldn't",
        "failed",
        "unfortunately",
        "afsos",
        "nahi ho",
        "معذرت",
        "افسوس",
        "نہیں ہو",
    ]) {
        "gentle and apologetic"
    } else if has(&["careful", "warning", "delete", "are you sure", "khabardar", "احتیاط", "خبردار", "واقعی"])
    {
        "calm and serious"
    } else if t.contains('?') || t.contains('؟') {
        "friendly and curious"
    } else if has(&[
        "done",
        "finished",
        "ready",
        "great",
        "ho gaya",
        "ho gayi",
        "mubarak",
        "ہو گیا",
        "ہو گئی",
        "مکمل",
        "مبارک",
    ]) {
        "cheerful and pleased"
    } else {
        "warm and natural"
    }
}

/// Splits `[excited] It works!` into the tone and the words.
pub fn split_tone(text: &str) -> (Option<String>, String) {
    let t = text.trim();
    if let Some((tag, rest)) = t.strip_prefix('[').and_then(|r| r.split_once(']')) {
        let ok = |c: char| c.is_alphabetic() || c == ' ' || c == ',' || c == '-';
        if !tag.is_empty() && tag.len() <= 40 && tag.chars().all(ok) && !rest.trim().is_empty() {
            return (Some(tag.trim().to_lowercase()), rest.trim().to_string());
        }
    }
    (None, t.to_string())
}

/// English words in Urdu sentences, written the way an Urdu voice reads them right.
const URDU_WORDS: &[(&str, &str)] = &[
    ("seadive", "سی ڈائیو"),
    ("ai", "اے آئی"),
    ("file", "فائل"),
    ("files", "فائلیں"),
    ("folder", "فولڈر"),
    ("email", "ای میل"),
    ("gmail", "جی میل"),
    ("google", "گوگل"),
    ("whatsapp", "واٹس ایپ"),
    ("facebook", "فیس بک"),
    ("youtube", "یوٹیوب"),
    ("chrome", "کروم"),
    ("browser", "براؤزر"),
    ("website", "ویب سائٹ"),
    ("internet", "انٹرنیٹ"),
    ("computer", "کمپیوٹر"),
    ("laptop", "لیپ ٹاپ"),
    ("screen", "سکرین"),
    ("button", "بٹن"),
    ("password", "پاس ورڈ"),
    ("download", "ڈاؤن لوڈ"),
    ("downloads", "ڈاؤن لوڈز"),
    ("upload", "اپ لوڈ"),
    ("desktop", "ڈیسک ٹاپ"),
    ("excel", "ایکسل"),
    ("word", "ورڈ"),
    ("pdf", "پی ڈی ایف"),
    ("github", "گٹ ہب"),
    ("ok", "اوکے"),
    ("okay", "اوکے"),
    ("app", "ایپ"),
    ("link", "لنک"),
    ("message", "میسج"),
    ("video", "ویڈیو"),
    ("photo", "فوٹو"),
    ("online", "آن لائن"),
    ("error", "ایرر"),
    ("task", "ٹاسک"),
    ("click", "کلک"),
    ("save", "سیو"),
    ("search", "سرچ"),
    ("tab", "ٹیب"),
    ("windows", "ونڈوز"),
    ("instagram", "انسٹاگرام"),
    ("tiktok", "ٹک ٹاک"),
    ("linkedin", "لنکڈ اِن"),
    ("twitter", "ٹوئٹر"),
    ("chatgpt", "چیٹ جی پی ٹی"),
    ("gemini", "جیمنائی"),
    ("claude", "کلاڈ"),
    ("microsoft", "مائیکروسافٹ"),
    ("edge", "ایج"),
    ("calendar", "کیلنڈر"),
    ("drive", "ڈرائیو"),
    ("meeting", "میٹنگ"),
    ("report", "رپورٹ"),
    ("invoice", "انوائس"),
    ("draft", "ڈرافٹ"),
    ("inbox", "ان باکس"),
    ("reply", "ریپلائی"),
    ("send", "سینڈ"),
    ("delete", "ڈیلیٹ"),
    ("copy", "کاپی"),
    ("paste", "پیسٹ"),
    ("open", "اوپن"),
    ("close", "کلوز"),
    ("settings", "سیٹنگز"),
    ("install", "انسٹال"),
    ("update", "اپ ڈیٹ"),
    ("version", "ورژن"),
    ("login", "لاگ اِن"),
    ("account", "اکاؤنٹ"),
    ("page", "پیج"),
    ("form", "فارم"),
    ("image", "امیج"),
    ("picture", "پکچر"),
    ("screenshot", "سکرین شاٹ"),
    ("mouse", "ماؤس"),
    ("keyboard", "کی بورڈ"),
    ("microphone", "مائیکروفون"),
    ("mic", "مائیک"),
    ("speaker", "سپیکر"),
    ("battery", "بیٹری"),
    ("wifi", "وائی فائی"),
    ("wi-fi", "وائی فائی"),
    ("bluetooth", "بلوٹوتھ"),
    ("printer", "پرنٹر"),
    ("print", "پرنٹ"),
    ("table", "ٹیبل"),
    ("list", "لسٹ"),
    ("code", "کوڈ"),
    ("project", "پروجیکٹ"),
    ("office", "آفس"),
    ("bank", "بینک"),
    ("order", "آرڈر"),
    ("price", "پرائس"),
    ("free", "فری"),
    ("skill", "سکل"),
    ("plan", "پلان"),
    ("step", "سٹیپ"),
    ("steps", "سٹیپس"),
    ("notepad", "نوٹ پیڈ"),
    ("powerpoint", "پاور پوائنٹ"),
    ("zoom", "زوم"),
    ("camera", "کیمرا"),
    ("music", "میوزک"),
    ("song", "گانا"),
    ("channel", "چینل"),
    ("cv", "سی وی"),
    ("job", "جاب"),
    ("jobs", "جابز"),
    ("gb", "جی بی"),
    ("mb", "ایم بی"),
    ("kb", "کے بی"),
];

/// Short names made of capitals are said letter by letter: "CSV" is "سی ایس وی".
fn spelled(word: &str) -> Option<String> {
    const LETTERS: [&str; 26] = [
        "اے",
        "بی",
        "سی",
        "ڈی",
        "ای",
        "ایف",
        "جی",
        "ایچ",
        "آئی",
        "جے",
        "کے",
        "ایل",
        "ایم",
        "این",
        "او",
        "پی",
        "کیو",
        "آر",
        "ایس",
        "ٹی",
        "یو",
        "وی",
        "ڈبلیو",
        "ایکس",
        "وائی",
        "زیڈ",
    ];
    let ok = (2..=5).contains(&word.len()) && word.bytes().all(|b| b.is_ascii_uppercase());
    ok.then(|| word.bytes().map(|b| LETTERS[(b - b'A') as usize]).collect::<Vec<_>>().join(" "))
}

/// Makes a text sayable: web addresses, symbols and, in Urdu, English words.
pub fn for_the_ear(text: &str) -> String {
    use std::sync::LazyLock;
    static LINK: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"(?i)\bhttps?://(www\.)?([^\s/]+)\S*").unwrap());
    static WORD: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"[A-Za-z0-9@._-]*[A-Za-z][A-Za-z0-9@._-]*").unwrap());
    let quiet =
        |c: &char| matches!(c, '*' | '`' | '#' | '\u{1F000}'..='\u{1FAFF}' | '\u{2600}'..='\u{27BF}' | '\u{FE0F}');
    let t: String = LINK.replace_all(text, "$2").chars().filter(|c| !quiet(c)).collect();
    if !urdu_script(text) {
        return t.trim().to_string();
    }
    let t = t
        .replace('%', " فیصد")
        .replace('&', " اور ")
        .replace("Rs.", "روپے")
        .replace("PKR", "روپے")
        .replace('$', " ڈالر ");
    let t = WORD.replace_all(&t, |c: &regex::Captures| {
        // The sentence mark is not part of the word.
        let word = c[0].trim_end_matches(['.', '-', '_']);
        let w = word.to_lowercase();
        URDU_WORDS
            .iter()
            .find(|x| x.0 == w)
            .map(|x| x.1.to_string())
            .or_else(|| spelled(word))
            .map(|x| format!("{x}{}", &c[0][word.len()..]))
            .unwrap_or_else(|| c[0].to_string())
    });
    t.trim().to_string()
}

/// Sentences, joined up to a comfortable length: the first one starts playing
/// while the next one is still being made.
fn pieces(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    for c in text.chars() {
        cur.push(c);
        let end = matches!(c, '.' | '!' | '?' | '\n' | '۔' | '؟' | '。');
        if (end && cur.chars().count() > 60) || (c == ' ' && cur.chars().count() > 320) {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.trim().is_empty() {
        match out.last_mut() {
            Some(l) if cur.chars().count() < 25 => l.push_str(&cur),
            _ => out.push(cur),
        }
    }
    out.into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

/// What the app's animation follows: talking or not, and the loudness 0-100
/// every 50 ms (empty for voices of the OS, which do not tell).
pub type Levels = Arc<dyn Fn(bool, Vec<u8>) + Send + Sync>;

pub struct Speaker {
    style: RwLock<Style>,
    current: Arc<Mutex<Option<Child>>>,
    /// Goes up whenever speech is cut off; older sentences then stay silent.
    turn: Arc<AtomicU64>,
    talking: Arc<AtomicU64>,
    client: reqwest::Client,
    levels: RwLock<Option<Levels>>,
}

impl Speaker {
    pub fn new(style: Style) -> Self {
        Self {
            style: RwLock::new(style),
            current: Arc::new(Mutex::new(None)),
            turn: Arc::new(AtomicU64::new(0)),
            talking: Arc::new(AtomicU64::new(0)),
            client: reqwest::Client::builder().timeout(Duration::from_secs(60)).build().unwrap_or_default(),
            levels: RwLock::new(None),
        }
    }

    pub fn set_style(&self, s: Style) {
        *self.style.write().unwrap() = s;
    }

    pub fn style(&self) -> Style {
        self.style.read().unwrap().clone()
    }

    pub fn on_levels(&self, f: Levels) {
        *self.levels.write().unwrap() = Some(f);
    }

    pub fn enabled(&self) -> bool {
        !self.style.read().unwrap().is_off()
    }

    /// Whether something is being said right now.
    pub fn is_speaking(&self) -> bool {
        self.talking.load(Ordering::SeqCst) > 0
    }

    /// Stops whatever is being said.
    pub fn stop(&self) {
        self.turn.fetch_add(1, Ordering::SeqCst);
        if let Some(mut c) = self.current.lock().unwrap().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    /// Starts speaking and returns once the first sentence is ready. A new text interrupts the last one.
    pub async fn say(&self, text: &str) -> Result<()> {
        self.start(text, self.style()).await.map(|_| ())
    }

    pub async fn say_as(&self, text: &str, style: Style) -> Result<()> {
        self.start(text, style).await.map(|_| ())
    }

    /// Speaks and waits until done. For the CLI `say` command.
    pub async fn say_and_wait(&self, text: &str) -> Result<()> {
        if let Some(h) = self.start(text, self.style()).await? {
            h.await??;
        }
        Ok(())
    }

    /// Waits until everything has been said, or two minutes.
    pub async fn finish(&self) {
        let t = std::time::Instant::now();
        while self.is_speaking() && t.elapsed().as_secs() < 120 {
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }

    /// The first part of a text as a WAV, for an app on another device to play. `None`
    /// for voices of the OS, which only play on this computer.
    pub async fn wav(&self, text: &str, style: Style) -> Result<Option<Vec<u8>>> {
        let (tag, text) = split_tone(text);
        let text = for_the_ear(&text);
        let engine = style.engine_for(&text);
        if text.is_empty() || style.is_off() || engine == "system" || engine.starts_with("system:") {
            return Ok(None);
        }
        let how = style.direction(tag.as_deref(), &text);
        let clip: String = text.chars().take(1500).collect();
        synthesize(&self.client, &engine, &clip, &how, style.speed).await.map(Some)
    }

    async fn start(&self, text: &str, style: Style) -> Result<Option<tokio::task::JoinHandle<Result<()>>>> {
        let (tag, text) = split_tone(text);
        let text = for_the_ear(&text);
        if text.is_empty() || style.is_off() {
            return Ok(None);
        }
        self.stop();
        let turn = self.turn.load(Ordering::SeqCst);
        let engine = style.engine_for(&text);
        let how = style.direction(tag.as_deref(), &text);
        let talk = Talk {
            turn,
            now: self.turn.clone(),
            current: self.current.clone(),
            levels: self.levels.read().unwrap().clone(),
            _on: On::new(&self.talking, self.levels.read().unwrap().clone()),
        };
        if engine == "system" || engine.starts_with("system:") {
            let name = engine.strip_prefix("system:").unwrap_or("").to_string();
            let child = system_voice(&text, &name, style.speed)?;
            if let Some(f) = &talk.levels {
                f(true, Vec::new());
            }
            return Ok(Some(tokio::task::spawn_blocking(move || talk.wait(child))));
        }
        let parts = pieces(&text);
        let client = self.client.clone();
        let first = synthesize(&client, &engine, &parts[0], &how, style.speed).await?;
        Ok(Some(tokio::spawn(async move {
            let talk = Arc::new(talk);
            let mut sound = Some(first);
            for i in 0..parts.len() {
                let Some(wav) = sound.take() else { break };
                let t = talk.clone();
                let play = tokio::task::spawn_blocking(move || t.play(&wav));
                let next = async {
                    match parts.get(i + 1) {
                        Some(p) if !talk.cut() => synthesize(&client, &engine, p, &how, style.speed).await.map(Some),
                        _ => Ok(None),
                    }
                };
                let (played, next) = tokio::join!(play, next);
                played??;
                if talk.cut() {
                    break;
                }
                sound = next?;
            }
            Ok(())
        })))
    }
}

struct On(Arc<AtomicU64>, Option<Levels>);
impl On {
    fn new(n: &Arc<AtomicU64>, l: Option<Levels>) -> Self {
        n.fetch_add(1, Ordering::SeqCst);
        Self(n.clone(), l)
    }
}
impl Drop for On {
    fn drop(&mut self) {
        if self.0.fetch_sub(1, Ordering::SeqCst) == 1 {
            if let Some(f) = &self.1 {
                f(false, Vec::new());
            }
        }
    }
}

/// One text being spoken.
struct Talk {
    turn: u64,
    now: Arc<AtomicU64>,
    current: Arc<Mutex<Option<Child>>>,
    levels: Option<Levels>,
    _on: On,
}

impl Talk {
    fn cut(&self) -> bool {
        self.now.load(Ordering::SeqCst) != self.turn
    }

    fn wait(&self, child: Child) -> Result<()> {
        *self.current.lock().unwrap() = Some(child);
        loop {
            {
                let mut c = self.current.lock().unwrap();
                match c.as_mut().map(|c| c.try_wait()) {
                    Some(Ok(None)) if !self.cut() => {}
                    _ => {
                        if !self.cut() {
                            c.take();
                        }
                        return Ok(());
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    fn play(&self, wav: &[u8]) -> Result<()> {
        if self.cut() {
            return Ok(());
        }
        let (rate, pcm) = read_wav(wav)?;
        if let Some(f) = &self.levels {
            f(true, loudness(&pcm, rate));
        }
        match play_pcm(rate, &pcm, &|| self.cut()) {
            Ok(()) => Ok(()),
            Err(e) => {
                tracing::debug!("audio device: {e}; using a player program");
                let path = std::env::temp_dir().join(format!("seadive-say-{}.wav", uuid::Uuid::new_v4().simple()));
                std::fs::write(&path, wav)?;
                let r = play_file(&path).and_then(|c| self.wait(c));
                let _ = std::fs::remove_file(&path);
                r
            }
        }
    }
}

/// Mono samples of a 16-bit WAV.
fn read_wav(b: &[u8]) -> Result<(u32, Vec<f32>)> {
    let u16at = |i: usize| b.get(i..i + 2).map(|x| u16::from_le_bytes([x[0], x[1]]));
    let u32at = |i: usize| b.get(i..i + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]));
    if b.get(..4) != Some(b"RIFF") {
        bail!("the voice sent something that is not a WAV");
    }
    let (mut i, mut rate, mut ch) = (12, 24000, 1usize);
    while let (Some(id), Some(len)) = (b.get(i..i + 4), u32at(i + 4)) {
        if id == b"fmt " {
            ch = u16at(i + 10).unwrap_or(1).max(1) as usize;
            rate = u32at(i + 12).unwrap_or(24000).max(8000);
            if u16at(i + 22) != Some(16) {
                bail!("only 16-bit sound is supported");
            }
        } else if id == b"data" {
            // Streaming servers write a wrong length; the file's end is the truth.
            let end = (i + 8).saturating_add(len as usize).min(b.len());
            let s = b[i + 8..end].chunks_exact(2 * ch);
            let one = |f: &[u8]| f.chunks_exact(2).map(|x| i16::from_le_bytes([x[0], x[1]]) as f32).sum::<f32>();
            return Ok((rate, s.map(|f| one(f) / (ch as f32 * 32768.0)).collect()));
        }
        i = (i + 8).saturating_add(len as usize + (len as usize & 1));
    }
    bail!("the voice sent no sound")
}

fn to_wav(rate: u32, pcm: &[u8]) -> Vec<u8> {
    let mut w = Vec::with_capacity(44 + pcm.len());
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + pcm.len() as u32).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    w.extend_from_slice(&rate.to_le_bytes());
    w.extend_from_slice(&(rate * 2).to_le_bytes());
    w.extend_from_slice(b"\x02\0\x10\0data");
    w.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    w.extend_from_slice(pcm);
    w
}

fn loudness(pcm: &[f32], rate: u32) -> Vec<u8> {
    pcm.chunks((rate / 20).max(1) as usize)
        .map(|c| ((c.iter().map(|s| s * s).sum::<f32>() / c.len() as f32).sqrt() * 330.0).min(100.0) as u8)
        .collect()
}

/// Plays through the default sound output, starting at once.
fn play_pcm(rate: u32, pcm: &[f32], cut: &dyn Fn() -> bool) -> Result<()> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let dev = cpal::default_host().default_output_device().context("no sound output")?;
    let sup = dev.default_output_config()?;
    let (ch, step) = (sup.channels() as usize, rate as f64 / sup.sample_rate().0 as f64);
    let data: Arc<Vec<f32>> = Arc::new(pcm.to_vec());
    let frames = Arc::new(AtomicU64::new(0));
    let failed = Arc::new(AtomicU64::new(0));
    let total = (pcm.len() as f64 / step) as u64;
    macro_rules! stream {
        ($t:ty, $conv:expr) => {{
            let (d, n, bad) = (data.clone(), frames.clone(), failed.clone());
            dev.build_output_stream(
                &sup.config(),
                move |out: &mut [$t], _: &cpal::OutputCallbackInfo| {
                    for f in out.chunks_mut(ch) {
                        let x = n.fetch_add(1, Ordering::Relaxed) as f64 * step;
                        let (i, r) = (x as usize, (x.fract()) as f32);
                        let a = d.get(i).copied().unwrap_or(0.0);
                        let v = a + (d.get(i + 1).copied().unwrap_or(0.0) - a) * r;
                        f.fill($conv(v));
                    }
                },
                move |_| {
                    bad.store(1, Ordering::Relaxed);
                },
                None,
            )?
        }};
    }
    let s = match sup.sample_format() {
        cpal::SampleFormat::F32 => stream!(f32, |v: f32| v),
        cpal::SampleFormat::I16 => stream!(i16, |v: f32| (v.clamp(-1.0, 1.0) * 32767.0) as i16),
        cpal::SampleFormat::U16 => stream!(u16, |v: f32| ((v.clamp(-1.0, 1.0) + 1.0) * 32767.0) as u16),
        f => bail!("sound format {f:?}"),
    };
    s.play()?;
    let started = std::time::Instant::now();
    // A little past the end, so the device's buffer is heard too.
    while frames.load(Ordering::Relaxed) < total + sup.sample_rate().0 as u64 / 10 {
        if cut() {
            return Ok(());
        }
        let stuck = started.elapsed().as_secs() > 3 && frames.load(Ordering::Relaxed) == 0;
        if failed.load(Ordering::Relaxed) == 1 || stuck {
            bail!("the sound output stopped");
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    Ok(())
}

/// Makes the sound for one piece of text, as a WAV.
async fn synthesize(http: &reqwest::Client, engine: &str, text: &str, how: &str, speed: f32) -> Result<Vec<u8>> {
    let (vendor, rest) = engine.split_once(':').ok_or_else(|| anyhow!("unknown voice {engine:?}"))?;
    match vendor {
        "piper" => return piper(rest, text, speed).await,
        "gemini" => return gemini(http, rest, text, how).await,
        _ => {}
    }
    let (spec, base, key) = match vendor {
        "openai" => (rest.to_string(), "https://api.openai.com/v1".to_string(), crate::keys::get("OPENAI_API_KEY")),
        "compat" => {
            let (spec, url) = rest.rsplit_once('@').ok_or_else(|| anyhow!("use compat:<model>/<voice>@<base url>"))?;
            (spec.to_string(), url.trim_end_matches('/').to_string(), std::env::var("SEADIVE_TTS_KEY").ok())
        }
        v => bail!("unknown voice vendor {v:?}"),
    };
    let (model, voice) = spec.split_once('/').unwrap_or((spec.as_str(), "alloy"));
    let model = if model.is_empty() { "gpt-4o-mini-tts" } else { model };
    let mut body = json!({"model": model, "voice": voice, "input": text, "response_format": "wav", "speed": speed});
    if vendor == "openai" && model.starts_with("gpt") {
        body["instructions"] = format!("Speak in a {how} way.").into();
    }
    let mut rb = http.post(format!("{base}/audio/speech")).json(&body);
    if let Some(k) = key.filter(|k| !k.is_empty()) {
        rb = rb.bearer_auth(k);
    }
    let resp = rb.send().await.context("speech server")?;
    if !resp.status().is_success() {
        bail!("speech server returned {}", resp.status());
    }
    Ok(resp.bytes().await?.to_vec())
}

fn gemini_base() -> String {
    std::env::var("GEMINI_BASE_URL")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "https://generativelanguage.googleapis.com/v1beta".into())
}

async fn gemini_error(r: reqwest::Response, what: &str) -> anyhow::Error {
    let st = r.status();
    let v: Value = r.json().await.unwrap_or_default();
    let msg = v["error"]["message"].as_str().unwrap_or("").chars().take(160).collect::<String>();
    if st.as_u16() == 429 {
        anyhow!("today's free limit for the Gemini {what} is used up, or too many requests in a minute")
    } else {
        anyhow!("Gemini {what} returned {st}: {msg}")
    }
}

async fn gemini(http: &reqwest::Client, spec: &str, text: &str, how: &str) -> Result<Vec<u8>> {
    use base64::Engine as _;
    let (model, voice) = spec.split_once('/').unwrap_or((GEMINI_TTS, spec));
    let model = if model.is_empty() { GEMINI_TTS } else { model };
    let key = crate::keys::get("GEMINI_API_KEY").context("this voice needs a free Gemini key: add it in the app")?;
    let body = json!({
        "model": model,
        "input": [{"type": "user_input", "content": [{
            "type": "text", "text": text,
            "annotations": [{"type": "speech_metadata", "style": how}],
        }]}],
        "response_format": {"type": "audio"},
        "generation_config": {"speech_config": [{"voice": voice}]},
    });
    let r = http.post(format!("{}/interactions", gemini_base())).header("x-goog-api-key", key).json(&body).send();
    let r = r.await.context("connecting to Gemini")?;
    if !r.status().is_success() {
        return Err(gemini_error(r, "voice").await);
    }
    let v: Value = r.json().await?;
    let part = v["steps"].as_array().into_iter().flatten().flat_map(|s| s["content"].as_array().into_iter().flatten());
    let data = part.filter_map(|c| c["data"].as_str()).next().context("Gemini sent no sound")?;
    let raw = base64::engine::general_purpose::STANDARD.decode(data)?;
    Ok(if raw.starts_with(b"RIFF") { raw } else { to_wav(24000, &raw) })
}

// ---------------------------------------------------------------- Piper

fn piper_dir() -> PathBuf {
    crate::config::Config::data_dir().join("voices")
}

fn piper_bin() -> PathBuf {
    if let Some(p) = std::env::var_os("SEADIVE_PIPER") {
        return p.into();
    }
    let own = piper_dir().join("piper").join(if cfg!(windows) { "piper.exe" } else { "piper" });
    if own.is_file() {
        own
    } else {
        crate::brains::program("piper").unwrap_or_else(|| "piper".into())
    }
}

/// Voices downloaded with `seadive voice get`.
pub fn installed_piper() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(piper_dir())
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "onnx"))
        .map(|p| p.display().to_string())
        .collect();
    v.sort();
    v
}

/// Offline voices that can be downloaded, all under a licence that allows any use (MIT or public domain): name, folder in the voice collection, what it is.
pub const PIPER_VOICES: &[(&str, &str, &str)] = &[
    ("urdu", "ur/ur_PK/fasih/medium/ur_PK-fasih-medium", "Fasih, Urdu (Pakistan), male"),
    ("english", "en/en_US/ljspeech/high/en_US-ljspeech-high", "English (US), female"),
    ("english-male", "en/en_US/norman/medium/en_US-norman-medium", "Norman, English (US), male"),
];

/// Downloads Piper itself, once, and one of its voices. Returns the engine to use.
pub async fn get_piper(name: &str, progress: impl Fn(f32) + Send + Sync) -> Result<String> {
    let (_, path, _) = PIPER_VOICES.iter().find(|v| v.0 == name).with_context(|| {
        format!("choose one of: {}", PIPER_VOICES.iter().map(|v| v.0).collect::<Vec<_>>().join(", "))
    })?;
    let dir = piper_dir();
    std::fs::create_dir_all(&dir)?;
    let http = reqwest::Client::builder().connect_timeout(Duration::from_secs(20)).build()?;
    if !piper_bin().is_file() {
        let rel = "https://github.com/rhasspy/piper/releases/download/2023.11.14-2";
        // With the fingerprint each file had when this was written: a changed one is refused.
        let (file, sum) = match (std::env::consts::OS, std::env::consts::ARCH) {
            ("windows", _) => {
                ("piper_windows_amd64.zip", "f3c58906402b24f3a96d92145f58acba6d86c9b5db896d207f78dc80811efcea")
            }
            ("linux", "aarch64") => {
                ("piper_linux_aarch64.tar.gz", "fea0fd2d87c54dbc7078d0f878289f404bd4d6eea6e7444a77835d1537ab88eb")
            }
            ("linux", _) => {
                ("piper_linux_x86_64.tar.gz", "a50cb45f355b7af1f6d758c1b360717877ba0a398cc8cbe6d2a7a3a26e225992")
            }
            _ => bail!("Piper has no ready program for this system; use another voice"),
        };
        let data = fetch(&http, &format!("{rel}/{file}"), &|p| progress(p * 0.3)).await?;
        use sha2::Digest;
        let got: String = sha2::Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
        if got != sum {
            bail!("the Piper download is not the expected file, so it was not used");
        }
        let d = dir.clone();
        tokio::task::spawn_blocking(move || unpack(&data, file, &d)).await??;
    }
    // A fixed version: the collection is retrained often, and these files are known to work.
    let base = "https://huggingface.co/rhasspy/piper-voices/resolve/6f75de497640247e030d7607ac2a5fe335b6f8e9";
    let stem = path.rsplit('/').next().unwrap_or(name);
    let conf = fetch(&http, &format!("{base}/{path}.onnx.json"), &|_| {}).await?;
    let mut model = fetch(&http, &format!("{base}/{path}.onnx"), &|p| progress(0.3 + p * 0.7)).await?;
    std::fs::write(dir.join(format!("{stem}.onnx.json")), plain_sounds(&conf)?)?;
    older_format(&mut model);
    let out = dir.join(format!("{stem}.onnx"));
    std::fs::write(&out, model)?;
    Ok(format!("piper:{}", out.display()))
}

/// Newer voices also list pairs of sounds such as "aɪ", and this Piper crashes on
/// them. Each half is listed too, so the pairs can go.
fn plain_sounds(conf: &[u8]) -> Result<Vec<u8>> {
    let mut v: Value = serde_json::from_slice(conf).context("the voice's settings")?;
    if let Some(m) = v["phoneme_id_map"].as_object_mut() {
        m.retain(|k, _| k.chars().count() == 1);
    }
    Ok(serde_json::to_vec(&v)?)
}

/// This Piper reads ONNX files up to format 8. Newer exports say 9 or 10 but use
/// nothing new, so the number (the file's first field) is set back.
fn older_format(model: &mut [u8]) {
    if let [0x08, v @ 9..=12, ..] = model {
        *v = 8;
    }
}

async fn fetch(http: &reqwest::Client, url: &str, progress: &(dyn Fn(f32) + Send + Sync)) -> Result<Vec<u8>> {
    use futures_util::StreamExt;
    let r = http.get(url).send().await?.error_for_status().with_context(|| format!("downloading {url}"))?;
    let total = r.content_length().unwrap_or(0) as f32;
    let mut out = Vec::new();
    let mut s = r.bytes_stream();
    while let Some(c) = s.next().await {
        out.extend_from_slice(&c?);
        if total > 0.0 {
            progress(out.len() as f32 / total);
        }
    }
    Ok(out)
}

fn unpack(data: &[u8], file: &str, dir: &Path) -> Result<()> {
    if file.ends_with(".zip") {
        zip::ZipArchive::new(std::io::Cursor::new(data))?.extract(dir)?;
        return Ok(());
    }
    let tmp = dir.join(file);
    std::fs::write(&tmp, data)?;
    let st = Command::new("tar").arg("-xzf").arg(&tmp).arg("-C").arg(dir).status()?;
    let _ = std::fs::remove_file(&tmp);
    if !st.success() {
        bail!("could not unpack Piper");
    }
    Ok(())
}

/// Synthesises with Piper. The text goes in on stdin.
async fn piper(model: &str, text: &str, speed: f32) -> Result<Vec<u8>> {
    use tokio::io::AsyncWriteExt;
    let bin = piper_bin();
    let out = std::env::temp_dir().join(format!("seadive-piper-{}.wav", uuid::Uuid::new_v4().simple()));
    let mut c = tokio::process::Command::new(&bin);
    c.args(["--model", model, "--length_scale", &format!("{:.2}", 1.0 / speed), "--output_file"])
        .arg(&out)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    crate::brains::hide_window(c.as_std_mut());
    let mut child = c
        .spawn()
        .map_err(|e| anyhow!("could not start {}: {e} (`seadive voice get urdu` downloads it)", bin.display()))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(text.replace('\n', " ").as_bytes()).await?;
    }
    let st = child.wait().await?;
    let wav = std::fs::read(&out);
    let _ = std::fs::remove_file(&out);
    if !st.success() {
        bail!("piper failed with {st}");
    }
    wav.context("Piper made no sound")
}

// ---------------------------------------------------------------- system voices

fn quiet(mut c: Command) -> Result<Child> {
    crate::brains::hide_window(&mut c);
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    c.spawn().map_err(|e| anyhow!("could not start the voice: {e}"))
}

/// The OS voice. The text goes in an argument or an environment variable, never into a script.
fn system_voice(text: &str, name: &str, speed: f32) -> Result<Child> {
    #[cfg(target_os = "windows")]
    {
        let mut c = Command::new("powershell");
        c.args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
             if ($env:SEADIVE_VOICE) { try { $s.SelectVoice($env:SEADIVE_VOICE) } catch {} }; \
             $s.Rate = [int]$env:SEADIVE_RATE; $s.Speak($env:SEADIVE_SAY)",
        ])
        .env("SEADIVE_VOICE", name)
        .env("SEADIVE_RATE", (((speed - 1.0) * 8.0).round() as i32).clamp(-10, 10).to_string())
        .env("SEADIVE_SAY", text);
        return quiet(c);
    }
    #[cfg(target_os = "macos")]
    {
        let mut c = Command::new("say");
        if !name.is_empty() {
            c.args(["-v", name]);
        }
        c.args(["-r", &format!("{:.0}", 180.0 * speed), "--"]).arg(text);
        return quiet(c);
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let lang = if urdu_script(text) { "ur" } else { name };
        for bin in ["espeak-ng", "espeak", "spd-say"] {
            let mut c = Command::new(bin);
            if bin == "spd-say" {
                c.arg("-w");
            } else {
                c.args(["-s", &format!("{:.0}", 165.0 * speed)]);
                if !lang.is_empty() {
                    c.args(["-v", lang]);
                }
            }
            c.arg("--").arg(text);
            if let Ok(child) = quiet(c) {
                return Ok(child);
            }
        }
        bail!("no system voice found: install espeak-ng or choose another voice")
    }
}

/// Names of the voices the OS has.
fn system_voices() -> Vec<String> {
    let run = |prog: &str, args: &[&str]| {
        let mut c = Command::new(prog);
        c.args(args);
        crate::brains::hide_window(&mut c);
        c.output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
    };
    let list = if cfg!(windows) {
        run(
            "powershell",
            &[
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Add-Type -AssemblyName System.Speech; (New-Object System.Speech.Synthesis.SpeechSynthesizer).GetInstalledVoices() | % { $_.VoiceInfo.Name }",
            ],
        )
    } else if cfg!(target_os = "macos") {
        run("say", &["-v", "?"]).lines().filter_map(|l| l.split("  ").next()).collect::<Vec<_>>().join("\n")
    } else {
        String::new()
    };
    list.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
}

/// Every voice to choose from: id for `tts`, name, group, and whether it is ready.
pub fn catalog() -> Value {
    static SYSTEM: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    let sys = SYSTEM.get_or_init(system_voices);
    let mut v = Vec::new();
    let gem = crate::keys::get("GEMINI_API_KEY").is_some();
    for (n, c) in GEMINI_VOICES {
        v.push(
            json!({"id": format!("gemini:{GEMINI_TTS}/{n}"), "name": n, "about": c, "group": "gemini", "ready": gem}),
        );
    }
    let have = installed_piper();
    for (key, path, about) in PIPER_VOICES {
        let stem = path.rsplit('/').next().unwrap_or("");
        let file = have.iter().find(|f| f.contains(stem));
        let id = file.map(|f| format!("piper:{f}")).unwrap_or_else(|| format!("get:{key}"));
        v.push(json!({"id": id, "name": about, "about": "offline", "group": "piper", "ready": file.is_some()}));
    }
    v.push(json!({"id": "system", "name": "Default", "about": "", "group": "system", "ready": true}));
    for n in sys {
        v.push(json!({"id": format!("system:{n}"), "name": n, "about": "", "group": "system", "ready": true}));
    }
    let oa = crate::keys::get("OPENAI_API_KEY").is_some();
    for n in OPENAI_VOICES {
        v.push(json!({"id": format!("openai:gpt-4o-mini-tts/{n}"), "name": n, "about": "paid", "group": "openai", "ready": oa}));
    }
    Value::Array(v)
}

fn play_file(path: &Path) -> Result<Child> {
    #[cfg(target_os = "windows")]
    {
        let mut c = Command::new("powershell");
        c.args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "(New-Object Media.SoundPlayer $env:SEADIVE_WAV).PlaySync()",
        ])
        .env("SEADIVE_WAV", path);
        return quiet(c);
    }
    #[cfg(target_os = "macos")]
    {
        let mut c = Command::new("afplay");
        c.arg(path);
        return quiet(c);
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        for bin in ["paplay", "aplay", "pw-play"] {
            let mut c = Command::new(bin);
            c.arg(path);
            if let Ok(child) = quiet(c) {
                return Ok(child);
            }
        }
        bail!("no audio player found (paplay, aplay or pw-play)")
    }
}

/// Speech to text through an OpenAI-compatible `/audio/transcriptions`
/// endpoint: OpenAI, or a local server such as faster-whisper-server/Speaches
/// or whisper.cpp's OpenAI mode on your GPU. `spec` is `openai:<model>`,
/// `groq:<model>`, `gemini:<model>` or `compat:<model>@<base url>`.
pub async fn transcribe(spec: &str, audio: &std::path::Path, language: Option<&str>) -> Result<String> {
    // whisper.cpp's own server: `whispercpp@http://127.0.0.1:8080` (GPU builds run fully local).
    if let Some(base) = spec.strip_prefix("whispercpp@") {
        let bytes = tokio::fs::read(audio).await.with_context(|| format!("reading {}", audio.display()))?;
        let mut form = reqwest::multipart::Form::new()
            .text("response_format", "json")
            .text("temperature", "0.0")
            .part("file", reqwest::multipart::Part::bytes(bytes).file_name("audio.wav"));
        if let Some(l) = language {
            form = form.text("language", l.to_string());
        }
        let url = format!("{}/inference", base.trim_end_matches('/'));
        let v: serde_json::Value =
            reqwest::Client::new().post(url).multipart(form).send().await?.error_for_status()?.json().await?;
        return v["text"].as_str().map(|s| s.trim().to_string()).ok_or_else(|| anyhow!("no text from whisper.cpp"));
    }
    let (vendor, rest) = spec
        .split_once(':')
        .ok_or_else(|| anyhow!("stt must be gemini:<model>, groq:<model>, openai:<model> or compat:<model>@<url>"))?;
    if vendor == "gemini" {
        return gemini_hears(rest, audio).await;
    }
    let (model, base, key) = match vendor {
        "openai" => (rest.to_string(), "https://api.openai.com/v1".to_string(), crate::keys::get("OPENAI_API_KEY")),
        "groq" => (rest.to_string(), "https://api.groq.com/openai/v1".to_string(), crate::keys::get("GROQ_API_KEY")),
        "compat" => {
            let (m, url) = rest.rsplit_once('@').ok_or_else(|| anyhow!("use compat:<model>@<base url>"))?;
            (m.to_string(), url.trim_end_matches('/').to_string(), std::env::var("SEADIVE_STT_KEY").ok())
        }
        v => bail!("unknown stt vendor {v:?}"),
    };
    let bytes = tokio::fs::read(audio).await.with_context(|| format!("reading {}", audio.display()))?;
    let name = audio.file_name().and_then(|n| n.to_str()).unwrap_or("audio.wav").to_string();
    let mut form = reqwest::multipart::Form::new()
        .text("model", model)
        .part("file", reqwest::multipart::Part::bytes(bytes).file_name(name));
    if let Some(l) = language {
        form = form.text("language", l.to_string());
    }
    let mut rb = reqwest::Client::new().post(format!("{base}/audio/transcriptions")).multipart(form);
    if let Some(k) = key.filter(|k| !k.is_empty()) {
        rb = rb.bearer_auth(k);
    }
    let v: serde_json::Value = rb.send().await?.error_for_status()?.json().await?;
    v["text"].as_str().map(|s| s.trim().to_string()).ok_or_else(|| anyhow!("no text in transcription"))
}

async fn gemini_hears(model: &str, audio: &Path) -> Result<String> {
    use base64::Engine as _;
    let key = crate::keys::get("GEMINI_API_KEY").context("hearing with Gemini needs a free Gemini key")?;
    let bytes = tokio::fs::read(audio).await.with_context(|| format!("reading {}", audio.display()))?;
    let mime = match audio.extension().and_then(|e| e.to_str()) {
        Some("mp3") => "audio/mp3",
        Some("ogg") => "audio/ogg",
        Some("flac") => "audio/flac",
        Some("m4a" | "aac") => "audio/aac",
        _ => "audio/wav",
    };
    let model = if model.is_empty() { "gemini-3.5-flash-lite" } else { model };
    let ask = "Write down exactly what is said, in the language it is said in: Urdu in Urdu script, English words in \
Latin letters. Write only those words, no comments. If nobody speaks, write nothing.";
    let body = json!({
        "contents": [{"role": "user", "parts": [
            {"text": ask},
            {"inline_data": {"mime_type": mime, "data": base64::engine::general_purpose::STANDARD.encode(bytes)}},
        ]}],
        "generationConfig": {"temperature": 0.0},
    });
    let http = reqwest::Client::builder().timeout(Duration::from_secs(60)).build()?;
    let url = format!("{}/models/{model}:generateContent", gemini_base());
    let r = http.post(url).header("x-goog-api-key", key).json(&body).send().await.context("connecting to Gemini")?;
    if !r.status().is_success() {
        return Err(gemini_error(r, "hearing").await);
    }
    let v: Value = r.json().await?;
    let parts = v["candidates"][0]["content"]["parts"].as_array().into_iter().flatten();
    let said = parts.filter(|p| p["thought"] != true).filter_map(|p| p["text"].as_str()).collect::<String>();
    Ok(said.trim().to_string())
}

/// What turns speech into text: the config's choice, otherwise a service whose
/// key you added. Used when you press the microphone, not for always listening.
pub fn stt_spec(cfg: &crate::config::Config) -> Option<String> {
    let free = [
        ("GROQ_API_KEY", "groq:whisper-large-v3-turbo"),
        ("GEMINI_API_KEY", "gemini:gemini-3.5-flash-lite"),
        ("OPENAI_API_KEY", "openai:whisper-1"),
    ];
    let set = cfg.stt.clone().filter(|s| !s.trim().is_empty());
    set.or_else(|| free.iter().find(|(k, _)| crate::keys::get(k).is_some()).map(|(_, s)| s.to_string()))
}

/// Whether the request asks for a spoken reply ("bol ke batao", "tell me out loud").
pub fn wants_voice(request: &str) -> bool {
    let r = request.to_lowercase();
    [
        "bol ke",
        "bol kar",
        "bolo",
        "sunao",
        "بول کر",
        "بول کے",
        "سناؤ",
        "سنائیں",
        "out loud",
        "aloud",
        "speak",
        "say it",
        "tell me by voice",
        "voice reply",
    ]
    .iter()
    .any(|p| r.contains(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_urdu() {
        for t in ["فائل بھیج دی ہے", "File bhej di hai, ab band kar doon?", "Kaam ho gaya hai"] {
            assert!(is_urdu(t), "{t}");
        }
        for t in ["The file is sent.", "Open the main menu", "Ho ho ho, merry Christmas everyone", "42"] {
            assert!(!is_urdu(t), "{t}");
        }
    }

    #[test]
    fn urdu_is_made_sayable() {
        assert_eq!(for_the_ear("آپ کی file ڈاؤن لوڈ ہو گئی ہے ✅"), "آپ کی فائل ڈاؤن لوڈ ہو گئی ہے");
        assert_eq!(for_the_ear("CSV اور invoice تیار ہے"), "سی ایس وی اور انوائس تیار ہے");
        assert_eq!(for_the_ear("بیٹری 50% ہے"), "بیٹری 50 فیصد ہے");
        assert_eq!(for_the_ear("See https://www.example.com/a/b?c=1 for **more**"), "See example.com for more");
    }

    #[test]
    fn a_tone_is_not_read_out() {
        assert_eq!(split_tone("[excited] It works!"), (Some("excited".into()), "It works!".into()));
        assert_eq!(split_tone("[1] first"), (None, "[1] first".into()));
        assert_eq!(split_tone("plain"), (None, "plain".into()));
        assert_ne!(tone_of("Sorry, that failed"), tone_of("All done!"));
    }

    #[test]
    fn long_text_is_said_in_pieces() {
        let t = "This is the first sentence and it is long enough to stand alone here. ".repeat(6);
        let p = pieces(&t);
        assert!(p.len() > 3 && p.iter().all(|s| s.len() < 330), "{p:?}");
        assert_eq!(p.join(" "), t.trim());
        assert_eq!(pieces("Hi."), ["Hi."]);
        assert_eq!(pieces("کام ہو گیا۔ اب کیا کروں؟").len(), 1);
    }

    #[test]
    fn pairs_of_sounds_are_dropped() {
        let c = r#"{"audio": {"sample_rate": 22050}, "phoneme_id_map": {"a": [14], "ɪ": [74], "aɪ": [161]}}"#;
        let v: Value = serde_json::from_slice(&plain_sounds(c.as_bytes()).unwrap()).unwrap();
        assert_eq!(v["phoneme_id_map"], json!({"a": [14], "ɪ": [74]}));
        assert_eq!(v["audio"]["sample_rate"], 22050);
        let mut m = [8, 10, 18];
        older_format(&mut m);
        assert_eq!(m, [8, 8, 18]);
    }

    #[test]
    fn sound_survives_the_wav() {
        let pcm: Vec<u8> = (0..4800i32).flat_map(|i| (((i % 100) * 300 - 15000) as i16).to_le_bytes()).collect();
        let (rate, s) = read_wav(&to_wav(24000, &pcm)).unwrap();
        assert_eq!((rate, s.len()), (24000, 4800));
        assert_eq!(loudness(&s, rate).len(), 4);
        assert!(read_wav(b"<html>").is_err());
        // Streaming servers do not know the length yet.
        let mut w = to_wav(24000, &pcm);
        w[40..44].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(read_wav(&w).unwrap().1.len(), 4800);
    }

    #[test]
    fn spots_spoken_requests() {
        assert!(super::wants_voice("Mausam kaisa hai, bol ke batao"));
        assert!(super::wants_voice("Read the title out loud"));
        assert!(!super::wants_voice("Open notepad"));
    }
}
