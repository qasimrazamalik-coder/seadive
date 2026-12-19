//! Speaking out loud and turning recorded speech into text.
//!
//! TTS engines (`tts` in the config):
//! - `system`: the voice built into the OS (Windows SAPI, macOS `say`, Linux espeak-ng). Offline.
//! - `piper:<voice.onnx>`: Piper, a fast offline neural voice; natural sounding, runs on CPU.
//!   Get `piper` and a voice from https://github.com/rhasspy/piper (set SEADIVE_PIPER to its path).
//! - `openai:<model>/<voice>`: OpenAI speech, e.g. `openai:gpt-4o-mini-tts/alloy`.
//! - `compat:<model>/<voice>@<base url>`: any OpenAI-compatible speech server,
//!   such as Kokoro-FastAPI on your own GPU: `compat:kokoro/af_heart@http://127.0.0.1:8880/v1`.
//! - `off`.

use std::process::{Child, Command, Stdio};
use std::sync::Mutex;

use anyhow::{anyhow, bail, Context, Result};

pub struct Speaker {
    engine: String,
    current: Mutex<Option<Child>>,
    client: reqwest::Client,
}

impl Speaker {
    pub fn new(engine: &str) -> Self {
        Self { engine: engine.trim().to_string(), current: Mutex::new(None), client: reqwest::Client::new() }
    }

    pub fn enabled(&self) -> bool {
        !matches!(self.engine.as_str(), "" | "off" | "none")
    }

    /// Whether something is being said right now.
    pub fn is_speaking(&self) -> bool {
        self.current.lock().unwrap().as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)))
    }

    /// Stops whatever is being said.
    pub fn stop(&self) {
        if let Some(mut c) = self.current.lock().unwrap().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    /// Starts speaking and returns at once. A new sentence interrupts the last one.
    pub async fn say(&self, text: &str) -> Result<()> {
        let text = text.trim();
        if text.is_empty() || !self.enabled() {
            return Ok(());
        }
        self.stop();
        let child = if self.engine == "system" {
            system_voice(text)?
        } else if let Some(model) = self.engine.strip_prefix("piper:") {
            let path = std::env::temp_dir().join(format!("seadive-say-{}.wav", std::process::id()));
            piper(model, text, &path).await?;
            play_wav(&path)?
        } else {
            let wav = self.synthesize(text).await?;
            let path = std::env::temp_dir().join(format!("seadive-say-{}.wav", std::process::id()));
            std::fs::write(&path, wav)?;
            play_wav(&path)?
        };
        *self.current.lock().unwrap() = Some(child);
        Ok(())
    }

    /// Speaks and waits until done. For the CLI `say` command.
    pub async fn say_and_wait(&self, text: &str) -> Result<()> {
        self.say(text).await?;
        let child = self.current.lock().unwrap().take();
        if let Some(mut c) = child {
            tokio::task::spawn_blocking(move || c.wait()).await??;
        }
        Ok(())
    }

    async fn synthesize(&self, text: &str) -> Result<Vec<u8>> {
        let (vendor, rest) = self.engine.split_once(':').ok_or_else(|| {
            anyhow!("tts must be system, off, openai:<model>/<voice> or compat:<model>/<voice>@<url>")
        })?;
        let (spec, base, key) = match vendor {
            "openai" => {
                (rest.to_string(), "https://api.openai.com/v1".to_string(), std::env::var("OPENAI_API_KEY").ok())
            }
            "compat" => {
                let (spec, url) =
                    rest.rsplit_once('@').ok_or_else(|| anyhow!("use compat:<model>/<voice>@<base url>"))?;
                (spec.to_string(), url.trim_end_matches('/').to_string(), std::env::var("SEADIVE_TTS_KEY").ok())
            }
            v => bail!("unknown tts vendor {v:?}"),
        };
        let (model, voice) = spec.split_once('/').unwrap_or((spec.as_str(), "alloy"));
        let model = if model.is_empty() { "gpt-4o-mini-tts" } else { model };
        let body = serde_json::json!({"model": model, "voice": voice, "input": text, "response_format": "wav"});
        let mut rb = self.client.post(format!("{base}/audio/speech")).json(&body);
        if let Some(k) = key.filter(|k| !k.is_empty()) {
            rb = rb.bearer_auth(k);
        }
        let resp = rb.send().await.context("speech server")?;
        if !resp.status().is_success() {
            bail!("speech server returned {}", resp.status());
        }
        Ok(resp.bytes().await?.to_vec())
    }
}

/// Synthesises with Piper. The text goes in on stdin.
async fn piper(model: &str, text: &str, out: &std::path::Path) -> Result<()> {
    use tokio::io::AsyncWriteExt;
    let bin = std::env::var("SEADIVE_PIPER").unwrap_or_else(|_| "piper".into());
    let mut child = tokio::process::Command::new(&bin)
        .args(["--model", model, "--output_file"])
        .arg(out)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| anyhow!("could not start {bin}: {e} (install Piper or set SEADIVE_PIPER)"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(text.as_bytes()).await?;
    }
    let st = child.wait().await?;
    if !st.success() {
        bail!("piper failed with {st}");
    }
    Ok(())
}

fn quiet(mut c: Command) -> Result<Child> {
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    c.spawn().map_err(|e| anyhow!("could not start the voice: {e}"))
}

/// The OS voice. The text goes in an argument or an environment variable, never into a script.
fn system_voice(text: &str) -> Result<Child> {
    #[cfg(target_os = "windows")]
    {
        let mut c = Command::new("powershell");
        c.args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; $s.Speak($env:SEADIVE_SAY)",
        ])
        .env("SEADIVE_SAY", text);
        return quiet(c);
    }
    #[cfg(target_os = "macos")]
    {
        let mut c = Command::new("say");
        c.arg("--").arg(text);
        return quiet(c);
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        for bin in ["espeak-ng", "espeak", "spd-say"] {
            let mut c = Command::new(bin);
            if bin == "spd-say" {
                c.arg("-w");
            }
            c.arg("--").arg(text);
            if let Ok(child) = quiet(c) {
                return Ok(child);
            }
        }
        bail!("no system voice found: install espeak-ng or set tts to a speech server")
    }
}

fn play_wav(path: &std::path::Path) -> Result<Child> {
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
/// or whisper.cpp's OpenAI mode on your GPU. `spec` is `openai:<model>` or
/// `compat:<model>@<base url>`.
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
    let (vendor, rest) =
        spec.split_once(':').ok_or_else(|| anyhow!("stt must be openai:<model> or compat:<model>@<url>"))?;
    let (model, base, key) = match vendor {
        "openai" => (rest.to_string(), "https://api.openai.com/v1".to_string(), std::env::var("OPENAI_API_KEY").ok()),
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

/// Whether the request asks for a spoken reply ("bol ke batao", "tell me out loud").
pub fn wants_voice(request: &str) -> bool {
    let r = request.to_lowercase();
    ["bol ke", "bol kar", "bolo", "sunao", "out loud", "aloud", "speak", "say it", "tell me by voice", "voice reply"]
        .iter()
        .any(|p| r.contains(p))
}

#[cfg(test)]
mod tests {
    #[test]
    fn spots_spoken_requests() {
        assert!(super::wants_voice("Mausam kaisa hai, bol ke batao"));
        assert!(super::wants_voice("Read the title out loud"));
        assert!(!super::wants_voice("Open notepad"));
    }
}
