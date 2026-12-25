//! "Hey SeaDive": a native, always-on listener. The microphone is read here,
//! speech is cut into sentences by a voice detector, each sentence goes to
//! your speech-to-text server (a local Whisper on your GPU keeps it all on
//! the computer), and anything said after the wake words becomes a task.
//! Say "stop" (or "ruk jao", "bas") to stop a running task; speaking while
//! SeaDive talks cuts it off.

use std::sync::mpsc as std_mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};

use crate::engine::Engine;
use crate::prompt::UiEvent;

pub const RATE: u32 = 16_000;
const FRAME: usize = 480; // 30 ms

/// Cuts a stream of 16 kHz samples into spoken sentences by loudness.
pub struct Vad {
    floor: f32,
    in_speech: bool,
    buf: Vec<f32>,
    pre: std::collections::VecDeque<Vec<f32>>,
    silent_ms: u32,
    voiced_ms: u32,
    loud_frames: u32,
    /// Raised while SeaDive itself is talking, so its own voice does not count.
    pub boost: f32,
    pending: Vec<f32>,
}

impl Default for Vad {
    fn default() -> Self {
        Self {
            floor: 0.004,
            in_speech: false,
            buf: vec![],
            pre: Default::default(),
            silent_ms: 0,
            voiced_ms: 0,
            loud_frames: 0,
            boost: 1.0,
            pending: vec![],
        }
    }
}

pub enum VadEvent {
    Started,
    Utterance(Vec<f32>),
}

impl Vad {
    pub fn push(&mut self, samples: &[f32]) -> Vec<VadEvent> {
        let mut out = vec![];
        self.pending.extend_from_slice(samples);
        while self.pending.len() >= FRAME {
            let frame: Vec<f32> = self.pending.drain(..FRAME).collect();
            let rms = (frame.iter().map(|s| s * s).sum::<f32>() / FRAME as f32).sqrt();
            let thr = (self.floor * 3.0).max(0.012) * self.boost;
            if !self.in_speech {
                self.floor = 0.97 * self.floor + 0.03 * rms.min(0.05);
                self.pre.push_back(frame.clone());
                if self.pre.len() > 10 {
                    self.pre.pop_front();
                }
                self.loud_frames = if rms > thr { self.loud_frames + 1 } else { 0 };
                if self.loud_frames >= 3 {
                    self.in_speech = true;
                    self.buf = self.pre.drain(..).flatten().collect();
                    self.silent_ms = 0;
                    self.voiced_ms = 90;
                    out.push(VadEvent::Started);
                }
                continue;
            }
            self.buf.extend_from_slice(&frame);
            if rms > thr * 0.7 {
                self.voiced_ms += 30;
                self.silent_ms = 0;
            } else {
                self.silent_ms += 30;
            }
            let long = self.buf.len() > RATE as usize * 15;
            if self.silent_ms >= 700 || long {
                self.in_speech = false;
                self.loud_frames = 0;
                let u = std::mem::take(&mut self.buf);
                if self.voiced_ms >= 300 {
                    out.push(VadEvent::Utterance(u));
                }
            }
        }
        out
    }
}

/// 16-bit mono WAV bytes.
pub fn wav(samples: &[f32]) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut v = Vec::with_capacity(44 + data_len as usize);
    v.extend_from_slice(b"RIFF");
    v.extend_from_slice(&(36 + data_len).to_le_bytes());
    v.extend_from_slice(b"WAVEfmt ");
    v.extend_from_slice(&16u32.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&RATE.to_le_bytes());
    v.extend_from_slice(&(RATE * 2).to_le_bytes());
    v.extend_from_slice(&2u16.to_le_bytes());
    v.extend_from_slice(&16u16.to_le_bytes());
    v.extend_from_slice(b"data");
    v.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        v.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    v
}

/// Reads a 16-bit PCM WAV file as 16 kHz mono samples.
pub fn read_wav(bytes: &[u8]) -> Result<Vec<f32>> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        bail!("not a WAV file");
    }
    let (mut channels, mut rate, mut bits) = (1u16, RATE, 16u16);
    let mut i = 12;
    while i + 8 <= bytes.len() {
        let id = &bytes[i..i + 4];
        let len = u32::from_le_bytes(bytes[i + 4..i + 8].try_into().unwrap()) as usize;
        let body = &bytes[i + 8..(i + 8 + len).min(bytes.len())];
        if id == b"fmt " && body.len() >= 16 {
            channels = u16::from_le_bytes([body[2], body[3]]);
            rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
            bits = u16::from_le_bytes([body[14], body[15]]);
        } else if id == b"data" {
            if bits != 16 {
                bail!("only 16-bit WAV files");
            }
            let ch = channels.max(1) as usize;
            let mono: Vec<f32> = body
                .chunks_exact(2 * ch)
                .map(|f| {
                    f.chunks_exact(2).map(|s| i16::from_le_bytes([s[0], s[1]]) as f32 / 32768.0).sum::<f32>()
                        / ch as f32
                })
                .collect();
            return Ok(resample(&mono, rate, RATE));
        }
        i += 8 + len + (len & 1);
    }
    bail!("the WAV file has no sound data")
}

pub fn resample(x: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || x.is_empty() {
        return x.to_vec();
    }
    let n = (x.len() as u64 * to as u64 / from as u64) as usize;
    (0..n)
        .map(|i| {
            let p = i as f64 * from as f64 / to as f64;
            let j = p as usize;
            let f = (p - j as f64) as f32;
            let a = x[j.min(x.len() - 1)];
            let b = x[(j + 1).min(x.len() - 1)];
            a + (b - a) * f
        })
        .collect()
}

/// If `text` starts with the wake words, what came after them (maybe empty).
pub fn after_wake(text: &str) -> Option<String> {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)^\W*(?:(?:hey|hi|hello|ok|okay|oye|oi|suno|ae|aye)\W+)?(?:sea|see|c|si)\W*(?:dive|drive|dives)\b\W*",
        )
        .unwrap()
    });
    RE.find(text).map(|m| text[m.end()..].trim().trim_end_matches(['.', '!']).trim().to_string())
}

/// Spoken words that stop the running task.
pub fn is_stop(text: &str) -> bool {
    let t = text.to_lowercase();
    let t = t.trim().trim_matches(|c: char| !c.is_alphanumeric());
    matches!(
        t,
        "stop" | "stop it" | "cancel" | "ruk" | "ruk jao" | "ruko" | "bas" | "bas karo" | "band karo" | "stop seadive"
    ) || after_wake(text).is_some_and(|r| matches!(r.to_lowercase().as_str(), "stop" | "ruk jao" | "bas"))
}

/// "yes" / "haan" or "no" / "nahi" in a short spoken answer. Anything longer or
/// unclear is not an answer, so talk in the room does not approve anything.
pub fn yes_or_no(text: &str) -> Option<bool> {
    let t: String = text.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    let words: Vec<&str> = t.split_whitespace().collect();
    // Its own "say yes or no" coming back through the microphone is no answer either.
    if words.is_empty() || words.len() > 5 || t.contains("yes or no") {
        return None;
    }
    const NO: &[&str] = &[
        "no", "nope", "nah", "nahi", "nahin", "nai", "mat", "cancel", "stop", "dont", "don", "never", "ruko", "نہیں",
        "لا",
    ];
    const YES: &[&str] = &[
        "yes", "yeah", "yep", "sure", "okay", "ok", "haan", "han", "ha", "ji", "jee", "allow", "confirm", "ہاں", "جی",
        "نعم",
    ];
    if words.iter().any(|w| NO.contains(w)) {
        return Some(false);
    }
    words.iter().any(|w| YES.contains(w)).then_some(true)
}

/// Digits from a spoken PIN or code: "five one, 0 0" and "5 100" become 5100.
pub fn spoken_digits(text: &str) -> Option<String> {
    let mut out = String::new();
    for w in text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
        if w.chars().all(|c| c.is_ascii_digit()) {
            out.push_str(w);
            continue;
        }
        out.push(match w {
            "zero" | "oh" | "o" | "sifar" => '0',
            "one" | "ek" | "aik" => '1',
            "two" | "to" | "too" | "do" => '2',
            "three" | "teen" => '3',
            "four" | "for" | "char" | "chaar" => '4',
            "five" | "paanch" | "panch" => '5',
            "six" | "che" | "chay" => '6',
            "seven" | "saat" => '7',
            "eight" | "aath" => '8',
            "nine" | "nau" => '9',
            _ => return None,
        });
    }
    (3..=12).contains(&out.len()).then_some(out)
}

/// A question SeaDive is waiting on, asked out loud.
struct Asked {
    id: String,
    kind: &'static str,
    text: String,
    tries: u32,
    /// When it was asked.
    at: Instant,
}

/// Turns what was heard into the answer to `q`, or says what is missing.
fn spoken_answer(q: &Asked, heard: &str) -> Result<crate::prompt::Answer, &'static str> {
    use crate::prompt::Answer;
    match q.kind {
        "confirm" | "confirm_here" => yes_or_no(heard).map(Answer::Confirm).ok_or("Say yes or no."),
        "text" => Ok(Answer::Text(Some(heard.trim().to_string()))),
        _ => {
            let l = q.text.to_lowercase();
            if yes_or_no(heard) == Some(false) {
                Ok(Answer::Secret(None))
            } else if l.contains("passphrase") {
                Ok(Answer::Secret(Some(heard.trim().to_string())))
            } else if ["pin", "code", "otp"].iter().any(|w| l.contains(w)) {
                spoken_digits(heard).map(|d| Answer::Secret(Some(d))).ok_or("Say only the digits, one by one.")
            } else {
                Err("I cannot take a password by voice. Type it in the SeaDive app, or say cancel.")
            }
        }
    }
}

/// Opens the default microphone and sends 16 kHz mono samples.
fn microphone(tx: std_mpsc::Sender<Vec<f32>>) -> Result<cpal::Stream> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let host = cpal::default_host();
    let dev = host.default_input_device().ok_or_else(|| anyhow!("no microphone found"))?;
    let cfg = dev.default_input_config().context("microphone settings")?;
    let (ch, rate) = (cfg.channels() as usize, cfg.sample_rate().0);
    let err = |e| tracing::warn!("microphone: {e}");
    let mono = move |data: Vec<f32>| -> Vec<f32> {
        let m: Vec<f32> = data.chunks(ch.max(1)).map(|f| f.iter().sum::<f32>() / f.len() as f32).collect();
        resample(&m, rate, RATE)
    };
    let stream = match cfg.sample_format() {
        cpal::SampleFormat::F32 => {
            let tx = tx.clone();
            dev.build_input_stream(&cfg.into(), move |d: &[f32], _| drop(tx.send(mono(d.to_vec()))), err, None)?
        }
        cpal::SampleFormat::I16 => {
            let tx = tx.clone();
            dev.build_input_stream(
                &cfg.into(),
                move |d: &[i16], _| drop(tx.send(mono(d.iter().map(|s| *s as f32 / 32768.0).collect()))),
                err,
                None,
            )?
        }
        cpal::SampleFormat::U16 => {
            let tx = tx.clone();
            dev.build_input_stream(
                &cfg.into(),
                move |d: &[u16], _| drop(tx.send(mono(d.iter().map(|s| (*s as f32 - 32768.0) / 32768.0).collect()))),
                err,
                None,
            )?
        }
        f => bail!("unsupported microphone format {f:?}"),
    };
    stream.play()?;
    Ok(stream)
}

/// Hears one sentence and gives it as text. `level` gets the loudness, 0 to 1, for the picture.
pub async fn once(cfg: &crate::config::Config, level: impl Fn(f32) + Send + 'static) -> Result<String> {
    let stt = crate::voice::stt_spec(cfg)
        .ok_or_else(|| anyhow!("I cannot hear yet. Open the app, press ✨ and add a free Gemini or Groq key."))?;
    let (done, heard) = tokio::sync::oneshot::channel::<Result<Vec<f32>>>();
    // The sound stream has to stay on the thread that opened it.
    std::thread::spawn(move || {
        let listen = || -> Result<Vec<f32>> {
            let (tx, rx) = std_mpsc::channel::<Vec<f32>>();
            let _mic = microphone(tx)?;
            let (mut vad, t, mut talks) = (Vad::default(), Instant::now(), false);
            loop {
                let c =
                    rx.recv_timeout(Duration::from_secs(3)).map_err(|_| anyhow!("the microphone gives no sound"))?;
                level((c.iter().map(|s| s * s).sum::<f32>() / c.len().max(1) as f32).sqrt().mul_add(9.0, 0.0).min(1.0));
                for e in vad.push(&c) {
                    match e {
                        VadEvent::Started => talks = true,
                        VadEvent::Utterance(u) => return Ok(u),
                    }
                }
                if !talks && t.elapsed() > Duration::from_secs(8) || done.is_closed() {
                    return Ok(vec![]);
                }
            }
        };
        let r = listen();
        let _ = done.send(r);
    });
    let sound = heard.await.map_err(|_| anyhow!("the microphone stopped"))??;
    if sound.is_empty() {
        return Ok(String::new());
    }
    let path = std::env::temp_dir().join(format!("seadive-heard-{}.wav", uuid::Uuid::new_v4().simple()));
    std::fs::write(&path, wav(&sound))?;
    let r = crate::voice::transcribe(&stt, &path, None).await;
    let _ = std::fs::remove_file(&path);
    r
}

/// Listens until stopped. With `file`, listens to that WAV instead of the
/// microphone (for testing), then waits for the tasks it started.
pub async fn run(engine: Arc<Engine>, file: Option<std::path::PathBuf>, on_text: impl Fn(&str)) -> Result<()> {
    let cfg = engine.cfg();
    let stt = cfg.stt.clone().ok_or_else(|| {
        anyhow!("set stt first, e.g. stt = \"whispercpp@http://127.0.0.1:8080\" or \"compat:Systran/faster-whisper-small@http://127.0.0.1:8000/v1\"")
    })?;
    let (tx, rx) = std_mpsc::channel::<Vec<f32>>();
    let _mic = match &file {
        Some(p) => {
            let samples = read_wav(&std::fs::read(p).with_context(|| format!("reading {}", p.display()))?)?;
            std::thread::spawn(move || {
                for c in samples.chunks(1600) {
                    if tx.send(c.to_vec()).is_err() {
                        return;
                    }
                    // At the speed it was spoken, so questions fall between the sentences.
                    std::thread::sleep(Duration::from_millis(100));
                }
                // A second of quiet ends the last sentence.
                let _ = tx.send(vec![0.0; RATE as usize]);
            });
            None
        }
        None => Some(microphone(tx)?),
    };
    let (atx, mut arx) = tokio::sync::mpsc::unbounded_channel::<(Instant, Vec<f32>)>();
    let speaker_probe = engine.clone();
    std::thread::spawn(move || {
        let mut vad = Vad::default();
        let mut started = Instant::now();
        while let Ok(chunk) = rx.recv() {
            vad.boost = if speaker_probe.speaker.is_speaking() { 4.0 } else { 1.0 };
            for ev in vad.push(&chunk) {
                match ev {
                    // You talk over SeaDive: it stops talking.
                    VadEvent::Started => {
                        started = Instant::now();
                        speaker_probe.speaker.stop();
                    }
                    VadEvent::Utterance(u) => {
                        if atx.send((started, u)).is_err() {
                            return;
                        }
                    }
                }
            }
        }
    });
    let mut armed: Option<Instant> = None;
    // This listener can answer questions, so nothing waits for a hand on the mouse.
    engine.prompts.ui_connected();
    let mut events = engine.prompts.events.subscribe();
    let mut asked: Option<Asked> = None;
    loop {
        let (spoken_at, utt) = tokio::select! {
            biased;
            ev = events.recv() => {
                match ev {
                    Ok(UiEvent::Prompt { id, kind, text }) if !id.is_empty() => {
                        let line = match kind {
                            "confirm" | "confirm_here" => format!("Are you sure? {text}. Say yes or no."),
                            "text" => text.clone(),
                            _ => format!("I need {text}."),
                        };
                        asked = Some(Asked { id, kind, text, tries: 0, at: Instant::now() });
                        on_text(&format!("(asking) {line}"));
                        let _ = engine.speaker.say(&line).await;
                    }
                    Ok(UiEvent::PromptClosed { id }) if asked.as_ref().is_some_and(|q| q.id == id) => asked = None,
                    _ => {}
                }
                continue;
            }
            u = arx.recv() => match u {
                Some(u) => u,
                None => break,
            },
        };
        let path = std::env::temp_dir().join(format!("seadive-heard-{}.wav", uuid::Uuid::new_v4().simple()));
        std::fs::write(&path, wav(&utt))?;
        let text = crate::voice::transcribe(&stt, &path, None).await;
        let _ = std::fs::remove_file(&path);
        let text = match text {
            Ok(t) if !t.trim().is_empty() => t,
            Ok(_) => continue,
            Err(e) => {
                tracing::warn!("speech to text: {e}");
                continue;
            }
        };
        // Only words spoken after the question answer it: a "yes" said to someone
        // else a moment earlier must not confirm anything.
        if let Some(q) = asked.as_mut().filter(|q| spoken_at >= q.at) {
            // Secrets are not printed.
            on_text(if q.kind == "secret" { "(an answer to a secret question)" } else { &text });
            if is_stop(&text) && q.kind != "confirm" {
                engine.guard.request_stop();
            }
            match spoken_answer(q, &text) {
                Ok(a) => {
                    engine.prompts.answer(&q.id, a);
                    asked = None;
                }
                Err(help) => {
                    q.tries += 1;
                    if q.tries <= 3 {
                        let _ = engine.speaker.say(help).await;
                    }
                }
            }
            continue;
        }
        on_text(&text);
        let running = engine.busy();
        if running && is_stop(&text) {
            engine.guard.request_stop();
            engine.speaker.stop();
            continue;
        }
        let task = match (after_wake(&text), armed) {
            (Some(rest), _) if rest.len() > 2 => Some(rest),
            (Some(_), _) => {
                armed = Some(Instant::now());
                let _ = engine.speaker.say("Yes?").await;
                None
            }
            (None, Some(t)) if t.elapsed() < Duration::from_secs(8) => Some(text.trim().to_string()),
            _ => None,
        };
        let Some(task) = task else { continue };
        armed = None;
        // "… in the background": it gets its own hidden browser and starts at once.
        let (task, alongside) = crate::agent::wants_alongside(&task);
        if running && !alongside {
            let _ = engine.speaker.say("Okay, I will do that next.").await;
        }
        let cfg = engine.cfg();
        let planners = crate::provider::chain(&cfg, None)?;
        let decider = cfg
            .decider
            .as_deref()
            .and_then(|d| crate::provider::Provider::parse(d, 30).ok())
            .map(|provider| crate::decider::Decider { provider });
        engine.audit.record("voice", serde_json::json!({"task": task}));
        crate::mcp::spawn_task(
            engine.clone(),
            planners,
            decider,
            task,
            crate::agent::RunOpts { speak: true, max_steps: None, alongside, ..Default::default() },
        );
    }
    engine.prompts.ui_disconnected();
    // With a file: wait for what it started.
    while engine.busy() {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    Ok(())
}

/// Listens for "Hey SeaDive" for as long as the setting is on.
pub async fn while_wanted(engine: Arc<Engine>) {
    loop {
        if engine.cfg().wake_word {
            // It hears with the same service as the microphone button.
            if engine.cfg().stt.is_none() {
                if let Some(s) = crate::voice::stt_spec(&engine.cfg()) {
                    engine.update_cfg(|c| c.stt = Some(s));
                }
            }
            let off = async {
                while engine.cfg().wake_word {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            };
            tokio::select! {
                r = run(engine.clone(), None, |_| {}) => if let Err(e) = r {
                    tracing::warn!("hey SeaDive: {e:#}");
                    tokio::time::sleep(Duration::from_secs(20)).await;
                },
                _ = off => {}
            }
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wake_words() {
        assert_eq!(after_wake("Hey SeaDive, open my email."), Some("open my email".into()));
        assert_eq!(after_wake("sea dive"), Some("".into()));
        assert_eq!(after_wake("OK, see dive, chrome kholo"), Some("chrome kholo".into()));
        assert_eq!(after_wake("Oye SeaDrive neeche scroll karo"), Some("neeche scroll karo".into()));
        assert_eq!(after_wake("I went to the sea to dive"), None);
        assert!(is_stop("Stop!"));
        assert!(is_stop("ruk jao"));
        assert!(is_stop("Hey SeaDive, stop"));
        assert!(!is_stop("stop the music in spotify after this song"));
    }

    #[test]
    fn spoken_answers() {
        use crate::prompt::Answer;
        let q = |kind, text: &str| Asked { id: "1".into(), kind, text: text.into(), tries: 0, at: Instant::now() };
        assert_eq!(yes_or_no("Haan, ji."), Some(true));
        assert_eq!(yes_or_no("No, don't"), Some(false));
        assert_eq!(yes_or_no("yes no wait"), Some(false), "a no always wins");
        assert_eq!(yes_or_no("Say yes or no."), None, "SeaDive hearing itself");
        assert_eq!(yes_or_no("yes I told her we would be there on Sunday"), None, "talk in the room is no answer");
        assert_eq!(spoken_digits("five one zero zero").as_deref(), Some("5100"));
        assert_eq!(spoken_digits("48 29 13.").as_deref(), Some("482913"));
        assert_eq!(spoken_digits("my code is"), None);
        assert!(
            matches!(spoken_answer(&q("secret", "one-time code for github"), "4 8 2 9 1 3"), Ok(Answer::Secret(Some(d))) if d == "482913")
        );
        assert!(spoken_answer(&q("secret", "github password for github.com"), "hunter two").is_err());
        assert!(matches!(
            spoken_answer(&q("secret", "SeaDive vault passphrase"), "Blue river"),
            Ok(Answer::Secret(Some(_)))
        ));
        assert!(
            matches!(spoken_answer(&q("text", "Which folder?"), "Downloads"), Ok(Answer::Text(Some(t))) if t == "Downloads")
        );
    }

    #[test]
    fn voice_detector_cuts_sentences() {
        let mut v = Vad::default();
        let quiet = vec![0.001f32; RATE as usize];
        let tone: Vec<f32> = (0..RATE as usize).map(|i| (i as f32 * 0.05).sin() * 0.3).collect();
        let mut utts = 0;
        let mut started = 0;
        for chunk in [&quiet, &tone, &quiet, &tone, &quiet] {
            for e in v.push(chunk) {
                match e {
                    VadEvent::Started => started += 1,
                    VadEvent::Utterance(u) => {
                        utts += 1;
                        assert!(u.len() > RATE as usize * 9 / 10, "kept the whole sentence: {}", u.len());
                    }
                }
            }
        }
        assert_eq!((started, utts), (2, 2));
        // A click is not a sentence.
        let mut v = Vad::default();
        let mut click = quiet.clone();
        click[8000..8100].iter_mut().for_each(|s| *s = 0.5);
        assert!(v.push(&click).iter().all(|e| !matches!(e, VadEvent::Utterance(_))));
    }

    #[test]
    fn wav_round_trip_and_resampling() {
        let s: Vec<f32> = (0..1600).map(|i| (i as f32 * 0.1).sin() * 0.5).collect();
        let back = read_wav(&wav(&s)).unwrap();
        assert_eq!(back.len(), s.len());
        assert!((back[100] - s[100]).abs() < 0.001);
        assert_eq!(resample(&vec![0.0; 48_000], 48_000, 16_000).len(), 16_000);
    }
}
