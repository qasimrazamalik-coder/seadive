use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::safety::{Autonomy, Mode};

/// How the model writes pixel targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CoordSpace {
    /// Whatever the model in use writes: SeaDive knows the common families.
    Auto,
    /// Pixels of the image the model was shown.
    Pixels,
    /// 0..=1000 on both axes (Qwen3-VL, Gemini and several grounding models).
    #[serde(rename = "norm-1000", alias = "norm1000")]
    Norm1000,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Planner model as `vendor:model`, e.g. `ollama:qwen3-vl:8b`.
    pub planner: String,
    /// Tried in order when the planner fails: another local model, then an API, for example.
    pub fallbacks: Vec<String>,
    /// Optional fast decider as `vendor:model`. It must return first-token logprobs.
    pub decider: Option<String>,
    /// `desktop`, `phone` (the helper app, over Wi-Fi), `android` or `android:<serial>` (cable).
    pub device: String,
    pub mode: Mode,
    pub autonomy: Autonomy,
    /// 0 means no limit: it keeps going until done or until you stop it.
    pub max_steps: u32,
    /// After you touch the mouse or keyboard it pauses, then carries on once you
    /// have been idle this long. 0 stops the task instead.
    pub resume_after_idle_ms: u64,
    /// Retries per model before moving to the next fallback.
    pub model_retries: u32,
    /// Where shell commands run and relative paths start. Defaults to your home folder.
    pub workdir: Option<PathBuf>,
    pub shell_timeout_s: u64,
    /// Show the plan first, so you can change the steps before a job starts.
    pub plan_first: bool,
    /// The day's report at this time, e.g. "20:00", in the app and on your phone.
    pub report_at: Option<String>,
    /// Browser control. 0 is a private line that no other program can use; a number opens
    /// that port instead. Then: headless or visible, and the browser to start.
    pub browser_port: u16,
    pub browser_headless: bool,
    pub browser_path: Option<String>,
    /// Work in the background: SeaDive uses only its own hidden browser, files
    /// and the shell, never your mouse and keyboard, so you keep using the computer.
    pub background: bool,
    /// Languages for reading text on the screen with Tesseract, e.g. "eng+urd+ara".
    /// Windows and macOS use their own OCR, which follows your system languages.
    pub ocr_languages: String,
    /// Save a video of every task (needs ffmpeg) in the recordings folder.
    pub record_tasks: bool,
    /// Every this many minutes, look at the screen and offer one suggestion. 0 = never.
    pub suggest_every_min: u64,
    /// Show where SeaDive is about to click on the screen.
    pub overlay: bool,
    /// The small bar that floats under the camera (Windows and Linux with X11).
    pub bar: bool,
    /// It hides after this many seconds of quiet. 0 = always stay, 1 = right away.
    pub bar_hide_s: u64,
    /// The keys that bring it out from anywhere. Once to write, twice to speak.
    pub bar_shortcut: String,
    /// Let the bar be seen in screenshots, videos and shared screens (Windows). While SeaDive works it then steps aside.
    pub bar_in_pictures: bool,
    /// Where it is, as shares of the screen. Dragging it changes this.
    pub bar_at: Option<[f32; 2]>,
    /// Listen for "Hey SeaDive" while the app is open. The microphone stays on.
    pub wake_word: bool,
    /// Language of the bar: `auto`, `en` or `ur`. The app sets it.
    pub ui_language: String,
    /// Do a job it has done before again without asking the AI for every step.
    pub repeat_known: bool,
    /// How long the ring stays before each click. Lower is faster.
    pub overlay_ms: u64,
    /// When every model stops answering in the middle of a task (internet or
    /// server down), keep trying for this many minutes. 0 = give up at once.
    pub wait_for_model_min: u64,
    /// Which screen it sees and uses: "primary", "all" (every monitor as one
    /// desktop) or a number. On Linux X11 it always sees the whole desktop.
    pub monitor: String,
    /// Width of the screenshot the model sees.
    pub max_width: u32,
    pub jpeg_quality: u8,
    pub coords: CoordSpace,
    /// Run the model's shell commands where SeaDive's own folder does not exist.
    pub locked_space: bool,
    /// Before clicking a small target by position, look at it again in close-up.
    pub zoom: bool,
    /// Check with a fresh screenshot that the task is really finished.
    pub verify: bool,
    /// A stronger model that takes over for a few steps when the usual one is stuck.
    pub strong: Option<String>,
    /// A cheaper or faster model for easy steps: reading files, pages and command output.
    pub cheap: Option<String>,
    /// Leave the picture out of a step that only needs text just read. Faster.
    pub skip_pictures: bool,
    /// Where phone alerts go: an ntfy address such as https://ntfy.sh/seadive-<long random name>.
    pub phone_alerts: Option<String>,
    /// Lets you answer questions from the phone. Whoever knows the address can answer too.
    pub phone_answers: bool,
    /// Tasks shorter than this many seconds send no alert.
    pub phone_after_s: u64,
    /// Ask GitHub once a day whether there is a newer SeaDive. Nothing is installed by itself.
    pub check_updates: bool,
    /// Tasks that may run in the background next to the one on your screen.
    pub parallel: usize,
    /// Draw numbered boxes on accessible elements so the model can say `click #7`.
    pub marks: bool,
    pub max_elements: usize,
    /// Wait for the screen to settle after an action, at most this long.
    pub settle_timeout_ms: u64,
    /// Most command lines run from one model reply.
    pub max_lines_per_turn: usize,
    pub temperature: f64,
    pub max_tokens: u32,
    pub request_timeout_s: u64,
    /// Speak `say` and `answer` lines out loud.
    pub speak: bool,
    /// The voice: `system`, `system:<name>`, `gemini:<model>/<voice>`, `openai:<model>/<voice>`,
    /// `piper:<voice.onnx>` or `compat:<model>/<voice>@<base url>`.
    pub tts: String,
    /// Another voice for Urdu, when `tts` cannot speak it.
    pub tts_urdu: Option<String>,
    /// How it sounds: `auto` fits the words, or your own, e.g. "calm and warm".
    pub voice_tone: String,
    /// The accent, e.g. "Pakistani" or "British". Empty = the voice's own.
    pub voice_accent: String,
    /// Real-time voice: the Gemini Live model and its voice (Kore, Puck, Charon, Aoede...).
    pub live_model: String,
    pub live_voice: String,
    /// 1.0 is normal speed.
    pub voice_speed: f32,
    /// Speech to text as `vendor:model`, e.g. `compat:whisper-1@http://127.0.0.1:8000/v1`.
    pub stt: Option<String>,
    /// Language for spoken and written replies, e.g. "English" or "Roman Urdu".
    pub reply_language: String,
    /// Address of the HTTP API.
    pub api_bind: String,
    /// Where timing logs go. Defaults to the platform data folder.
    pub log_dir: Option<PathBuf>,
    /// Use and grow memory: notes about you and how tasks were done before.
    pub memory: bool,
    /// Where memory lives (any drive). Defaults to the memory folder in the data folder.
    pub memory_dir: Option<PathBuf>,
    /// Most notes given to the model per task.
    pub memory_notes: usize,
    /// A GitHub repository memory syncs with after each finished task, e.g. "you/seadive-memory".
    pub memory_github: Option<String>,
    /// Keep the audit log of every action.
    pub audit: bool,
    /// Where it goes. Defaults to the audit folder in the data folder.
    pub audit_dir: Option<PathBuf>,
    /// The vault file. Defaults to vault.sdv in the data folder.
    pub vault_path: Option<PathBuf>,
    /// How SeaDive proves it is you before opening the vault, tried in order:
    /// `windows-hello` (face or fingerprint), `fingerprint` (Linux fprintd),
    /// `command` (your face or voice check, see `vault_unlock_command`),
    /// `passphrase` (typed or spoken in the web app).
    pub vault_unlock: Vec<String>,
    /// A command that checks it is you and exits 0 when it is, e.g. a face
    /// check with your webcam or a speaker check on your voice.
    pub vault_unlock_command: Option<String>,
    /// How long the vault stays open after one check. 0 = until SeaDive exits.
    pub vault_unlock_minutes: u64,
    /// Type saved values into matching sites and apps with no question.
    pub vault_auto_fill: bool,
    /// A saved value with no site or app yet: ask before typing it.
    pub vault_ask_unbound: bool,
    /// The file this came from; settings changed in the app are saved there.
    #[serde(skip)]
    pub path: Option<PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            planner: "ollama:qwen3-vl:8b".into(),
            fallbacks: Vec::new(),
            decider: None,
            device: "desktop".into(),
            mode: Mode::Drive,
            autonomy: Autonomy::Full,
            max_steps: 0,
            resume_after_idle_ms: 2500,
            model_retries: 2,
            workdir: None,
            shell_timeout_s: 120,
            plan_first: false,
            report_at: None,
            browser_port: 0,
            browser_headless: false,
            browser_path: None,
            ocr_languages: String::new(),
            record_tasks: false,
            suggest_every_min: 0,
            overlay: true,
            bar: true,
            bar_hide_s: 30,
            bar_shortcut: "Ctrl+Alt+Space".into(),
            bar_in_pictures: false,
            bar_at: None,
            wake_word: false,
            ui_language: "auto".into(),
            repeat_known: true,
            overlay_ms: 90,
            wait_for_model_min: 30,
            background: false,
            monitor: "primary".into(),
            max_width: 1280,
            jpeg_quality: 70,
            coords: CoordSpace::Auto,
            zoom: true,
            locked_space: true,
            verify: true,
            strong: None,
            cheap: None,
            skip_pictures: true,
            phone_alerts: None,
            phone_answers: false,
            phone_after_s: 60,
            check_updates: true,
            parallel: 2,
            marks: true,
            max_elements: 120,
            settle_timeout_ms: 1200,
            max_lines_per_turn: 8,
            temperature: 0.1,
            max_tokens: 400,
            request_timeout_s: 120,
            speak: false,
            tts: "system".into(),
            tts_urdu: None,
            voice_tone: "auto".into(),
            voice_accent: String::new(),
            live_model: "gemini-3.8-live".into(),
            live_voice: "Kore".into(),
            voice_speed: 1.0,
            stt: None,
            reply_language: "auto".into(),
            api_bind: "127.0.0.1:8770".into(),
            log_dir: None,
            memory: true,
            memory_dir: None,
            memory_notes: 6,
            memory_github: None,
            audit: true,
            audit_dir: None,
            vault_path: None,
            vault_unlock: vec!["windows-hello".into(), "fingerprint".into(), "command".into(), "passphrase".into()],
            vault_unlock_command: None,
            vault_unlock_minutes: 60,
            vault_auto_fill: true,
            vault_ask_unbound: true,
            path: None,
        }
    }
}

impl Config {
    /// Writes settings changed in the app into the config file. Everything else in
    /// the file, comments included, stays as it is.
    pub fn save(&self, keys: &[&str]) -> Result<()> {
        let Some(path) = &self.path else { return Ok(()) };
        let mine: toml_edit::DocumentMut = self.to_toml().parse()?;
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let mut doc: toml_edit::DocumentMut =
            text.parse().with_context(|| format!("{} is not valid", path.display()))?;
        for k in keys {
            match mine.get(k) {
                Some(v) => doc[k] = v.clone(),
                None => {
                    doc.remove(k);
                }
            }
        }
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = path.with_extension("toml.new");
        std::fs::write(&tmp, doc.to_string())?;
        std::fs::rename(&tmp, path).with_context(|| format!("saving {}", path.display()))
    }

    /// Where everything lives when you chose a place for it: the `SEADIVE_HOME`
    /// folder (the installer sets it, e.g. D:\SeaDive), or a `data` folder next
    /// to the program when a file named `portable` sits there too.
    pub fn home() -> Option<PathBuf> {
        if let Some(h) = std::env::var_os("SEADIVE_HOME").filter(|h| !h.is_empty()) {
            return Some(PathBuf::from(h));
        }
        let exe_dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
        exe_dir.join("portable").exists().then(|| exe_dir.join("data"))
    }

    pub fn default_path() -> PathBuf {
        match Self::home() {
            Some(h) => h.join("config.toml"),
            None => dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("seadive").join("config.toml"),
        }
    }

    /// Loads the file if it exists, then applies `SEADIVE_*` environment overrides.
    pub fn load(path: Option<&PathBuf>) -> Result<Self> {
        let path = path.cloned().unwrap_or_else(Self::default_path);
        let mut cfg = if path.exists() {
            let text = std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
            let mut odd = Vec::new();
            let cfg = serde_ignored::deserialize(toml::Deserializer::new(&text), |k| odd.push(k.to_string()))
                .with_context(|| format!("parsing {}", path.display()))?;
            if !odd.is_empty() {
                eprintln!("{}: not a setting, so it does nothing: {}", path.display(), odd.join(", "));
            }
            cfg
        } else {
            Config::default()
        };
        // Up to 0.9 every settings file had this port written in it, without anybody choosing it.
        if cfg.browser_port == 9333 {
            cfg.browser_port = 0;
        }
        cfg.path = Some(path);
        cfg.apply_env();
        Ok(cfg)
    }

    fn apply_env(&mut self) {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        if let Some(v) = var("SEADIVE_PLANNER") {
            self.planner = v;
        }
        if let Some(v) = var("SEADIVE_FALLBACKS") {
            self.fallbacks = v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        }
        if let Some(v) = var("SEADIVE_DEVICE") {
            self.device = v;
        }
        if let Some(v) = var("SEADIVE_DECIDER") {
            self.decider = Some(v);
        }
        if let Some(v) = var("SEADIVE_TTS") {
            self.tts = v;
        }
        if let Some(v) = var("SEADIVE_STT") {
            self.stt = Some(v);
        }
        if let Some(v) = var("SEADIVE_REPLY_LANGUAGE") {
            self.reply_language = v;
        }
        if let Some(v) = var("SEADIVE_SPEAK") {
            self.speak = matches!(v.as_str(), "1" | "true" | "yes");
        }
        if let Some(m) = var("SEADIVE_MODE").and_then(|v| v.parse().ok()) {
            self.mode = m;
        }
        if let Some(v) = var("SEADIVE_BACKGROUND") {
            self.background = matches!(v.as_str(), "1" | "true" | "yes");
        }
        if let Some(v) = var("SEADIVE_MONITOR") {
            self.monitor = v;
        }
        if let Some(v) = var("SEADIVE_VAULT") {
            self.vault_path = Some(PathBuf::from(v));
        }
        if let Some(v) = var("SEADIVE_VAULT_UNLOCK") {
            self.vault_unlock = v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        }
        if let Some(v) = var("SEADIVE_VAULT_UNLOCK_COMMAND") {
            self.vault_unlock_command = Some(v);
        }
        if let Some(a) = var("SEADIVE_AUTONOMY").and_then(|v| v.parse().ok()) {
            self.autonomy = a;
        }
    }

    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).unwrap_or_default()
    }

    pub fn workdir(&self) -> PathBuf {
        self.workdir.clone().unwrap_or_else(crate::tools::home)
    }

    pub fn data_dir() -> PathBuf {
        Self::home().unwrap_or_else(|| dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("seadive"))
    }

    pub fn memory_dir(&self) -> PathBuf {
        self.memory_dir.clone().unwrap_or_else(crate::memory::Memory::default_dir)
    }

    pub fn vault_path(&self) -> PathBuf {
        self.vault_path.clone().unwrap_or_else(crate::vault::Vault::default_path)
    }

    pub fn log_dir(&self) -> PathBuf {
        self.log_dir.clone().unwrap_or_else(|| Self::data_dir().join("runs"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_config_parses() {
        let text = include_str!("../seadive.example.toml");
        let cfg: Config = toml::from_str(text).expect("example parses");
        assert_eq!(cfg.planner, "ollama:qwen3-vl:8b");
        let n: Config = toml::from_str("coords = \"norm-1000\"").unwrap();
        assert_eq!(n.coords, CoordSpace::Norm1000);
        let n: Config = toml::from_str("coords = \"norm1000\"").unwrap();
        assert_eq!(n.coords, CoordSpace::Norm1000);
    }

    #[test]
    fn saving_keeps_the_rest_of_the_file() {
        let p = std::env::temp_dir().join(format!("seadive-cfg-{}.toml", uuid::Uuid::new_v4().simple()));
        std::fs::write(&p, "# mine\nplanner = \"ollama:x\"\nmarks = false # no boxes\n").unwrap();
        let mut c = Config::load(Some(&p)).unwrap();
        c.planner = "free".into();
        c.tts_urdu = Some("gemini:/Kore".into());
        c.save(&["planner", "tts_urdu"]).unwrap();
        let t = std::fs::read_to_string(&p).unwrap();
        assert!(t.contains("# mine") && t.contains("marks = false # no boxes"), "{t}");
        assert!(t.contains("planner = \"free\"") && !t.contains("jpeg_quality"), "{t}");
        c.tts_urdu = None;
        c.save(&["tts_urdu"]).unwrap();
        assert!(!std::fs::read_to_string(&p).unwrap().contains("tts_urdu"));
        std::fs::remove_file(&p).unwrap();
    }
}
