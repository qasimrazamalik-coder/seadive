use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::safety::{Autonomy, Mode};

/// How the model writes pixel targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CoordSpace {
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
    /// Optional fast decider as `vendor:model`. It must return first-token logprobs.
    pub decider: Option<String>,
    pub mode: Mode,
    pub autonomy: Autonomy,
    pub max_steps: u32,
    /// Width of the screenshot the model sees.
    pub max_width: u32,
    pub jpeg_quality: u8,
    pub coords: CoordSpace,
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
    /// `system`, or `openai:<voice>`, or `compat:<model>/<voice>@<base url>`.
    pub tts: String,
    /// Speech to text as `vendor:model`, e.g. `compat:whisper-1@http://127.0.0.1:8000/v1`.
    pub stt: Option<String>,
    /// Language for spoken and written replies, e.g. "English" or "Roman Urdu".
    pub reply_language: String,
    /// Address of the HTTP API.
    pub api_bind: String,
    /// Where timing logs go. Defaults to the platform data folder.
    pub log_dir: Option<PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            planner: "ollama:qwen3-vl:8b".into(),
            decider: None,
            mode: Mode::Drive,
            autonomy: Autonomy::Balanced,
            max_steps: 30,
            max_width: 1280,
            jpeg_quality: 70,
            coords: CoordSpace::Pixels,
            marks: true,
            max_elements: 120,
            settle_timeout_ms: 1200,
            max_lines_per_turn: 8,
            temperature: 0.1,
            max_tokens: 400,
            request_timeout_s: 120,
            speak: false,
            tts: "system".into(),
            stt: None,
            reply_language: "English".into(),
            api_bind: "127.0.0.1:8770".into(),
            log_dir: None,
        }
    }
}

impl Config {
    pub fn default_path() -> PathBuf {
        dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("shaheen").join("config.toml")
    }

    /// Loads the file if it exists, then applies `SHAHEEN_*` environment overrides.
    pub fn load(path: Option<&PathBuf>) -> Result<Self> {
        let path = path.cloned().unwrap_or_else(Self::default_path);
        let mut cfg = if path.exists() {
            let text = std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
            toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?
        } else {
            Config::default()
        };
        cfg.apply_env();
        Ok(cfg)
    }

    fn apply_env(&mut self) {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        if let Some(v) = var("SHAHEEN_PLANNER") {
            self.planner = v;
        }
        if let Some(v) = var("SHAHEEN_DECIDER") {
            self.decider = Some(v);
        }
        if let Some(v) = var("SHAHEEN_TTS") {
            self.tts = v;
        }
        if let Some(v) = var("SHAHEEN_STT") {
            self.stt = Some(v);
        }
        if let Some(v) = var("SHAHEEN_REPLY_LANGUAGE") {
            self.reply_language = v;
        }
        if let Some(v) = var("SHAHEEN_SPEAK") {
            self.speak = matches!(v.as_str(), "1" | "true" | "yes");
        }
        if let Some(m) = var("SHAHEEN_MODE").and_then(|v| v.parse().ok()) {
            self.mode = m;
        }
        if let Some(a) = var("SHAHEEN_AUTONOMY").and_then(|v| v.parse().ok()) {
            self.autonomy = a;
        }
    }

    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).unwrap_or_default()
    }

    pub fn log_dir(&self) -> PathBuf {
        self.log_dir.clone().unwrap_or_else(|| {
            dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("shaheen").join("runs")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_config_parses() {
        let text = include_str!("../shaheen.example.toml");
        let cfg: Config = toml::from_str(text).expect("example parses");
        assert_eq!(cfg.planner, "ollama:qwen3-vl:8b");
        let n: Config = toml::from_str("coords = \"norm-1000\"").unwrap();
        assert_eq!(n.coords, CoordSpace::Norm1000);
        let n: Config = toml::from_str("coords = \"norm1000\"").unwrap();
        assert_eq!(n.coords, CoordSpace::Norm1000);
    }
}
