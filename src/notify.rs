//! Alerts on your phone through ntfy (https://ntfy.sh, or your own server): when
//! a task ends or needs you. With `phone_answers` you can answer from there.
//!
//! The address holds a long random name that works like a password: whoever knows
//! it can read the alerts, and answer when that is on. Passwords and codes are
//! never asked for or sent this way.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Result};
use futures_util::StreamExt;
use serde_json::{json, Value};

use crate::engine::Engine;
use crate::prompt::{Answer, UiEvent};

pub fn new_address() -> String {
    format!("https://ntfy.sh/seadive-{}", uuid::Uuid::new_v4().simple())
}

/// The server and the topic of an address.
fn split(address: &str) -> Option<(&str, &str)> {
    let a = address.trim().trim_end_matches('/');
    // A name alone is a topic on the public server.
    let (server, topic) = a.rsplit_once('/').unwrap_or(("https://ntfy.sh", a));
    let ok = topic.len() >= 12 && topic.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    (server.starts_with("http") && server.contains("://") && server.len() > 9 && ok).then_some((server, topic))
}

pub fn valid(address: &str) -> bool {
    split(address).is_some()
}

fn http() -> reqwest::Client {
    reqwest::Client::builder().connect_timeout(Duration::from_secs(10)).build().unwrap_or_default()
}

async fn send(address: &str, title: &str, text: &str, urgent: bool, actions: Value) -> Result<()> {
    let Some((server, topic)) = split(address) else { bail!("that is not an ntfy address") };
    let mut body = json!({
        "topic": topic,
        "title": title,
        "message": crate::tools::clip(&crate::privacy::redact(text), 1200),
        "priority": if urgent { 4 } else { 3 },
    });
    if actions.is_array() {
        body["actions"] = actions;
    }
    http().post(server).timeout(Duration::from_secs(20)).json(&body).send().await?.error_for_status()?;
    Ok(())
}

pub async fn test(address: &str) -> Result<()> {
    send(
        address,
        "SeaDive",
        "Alerts work. You will hear from me here when a task ends or needs you.",
        false,
        Value::Null,
    )
    .await
}

pub async fn report(address: &str, text: &str) -> Result<()> {
    send(address, "Today with SeaDive", text, false, Value::Null).await
}

/// Watches the tasks and questions and tells the phone.
pub async fn run_forever(engine: Arc<Engine>) {
    let mut events = engine.prompts.events.subscribe();
    tokio::spawn(answers(engine.clone()));
    loop {
        let ev = match events.recv().await {
            Ok(e) => e,
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
            Err(_) => return,
        };
        let cfg = engine.cfg();
        let Some(to) = cfg.phone_alerts.clone() else { continue };
        let r = match ev {
            UiEvent::TaskState { task_id, task, state, result, .. }
                if !matches!(state.as_str(), "running" | "queued") =>
            {
                let rec = engine.task(&task_id);
                // The parts of a split job report through the job itself, a question was sent
                // already, and what you just watched needs no alert.
                let part = rec.as_ref().is_some_and(|r| r.parent.is_some());
                let ms = rec.and_then(|r| Some(r.ended_ms?.saturating_sub(r.started_ms))).unwrap_or(u64::MAX);
                if part || matches!(state.as_str(), "stopped" | "needsinput") || ms < cfg.phone_after_s * 1000 {
                    continue;
                }
                let title = if state == "done" { "Done" } else { "Not finished" };
                let text = format!("{}\n{}", crate::tools::clip(&task, 140), result);
                send(&to, title, &text, state != "done", Value::Null).await
            }
            UiEvent::Prompt { id, kind, text } => {
                let Some((server, topic)) = split(&to) else { continue };
                let press = |label: &str, word: &str| {
                    json!({"action": "http", "label": label, "url": format!("{server}/{topic}-reply"),
                           "method": "POST", "body": format!("{id} {word}"), "clear": true})
                };
                match kind {
                    "confirm" if cfg.phone_answers && !id.is_empty() => {
                        let b = json!([press("Yes, do it", "yes"), press("No", "no")]);
                        send(&to, "Are you sure?", &text, true, b).await
                    }
                    "text" if cfg.phone_answers && !id.is_empty() => {
                        let t = format!("{text}\n\nTo answer, write to the topic {topic}-reply in the ntfy app.");
                        send(&to, "SeaDive asks", &t, true, Value::Null).await
                    }
                    "confirm_here" => {
                        let t = format!("{text}\n\nThis one can only be answered in the SeaDive app.");
                        send(&to, "Are you sure?", &t, true, Value::Null).await
                    }
                    "secret" => {
                        send(&to, "SeaDive needs a password", "Type it in the SeaDive app.", true, Value::Null).await
                    }
                    _ => send(&to, "SeaDive needs you", &text, true, Value::Null).await,
                }
            }
            _ => continue,
        };
        if let Err(e) = r {
            tracing::warn!("phone alert: {e:#}");
        }
    }
}

/// Which question a message answers, and how. A plain message answers the open
/// question only when there is exactly one and it asks for words.
fn read_answer(msg: &str, open: &[(String, &'static str)]) -> Option<(String, Answer)> {
    let msg = msg.trim();
    let (first, rest) = msg.split_once(' ').unwrap_or((msg, ""));
    if let Some((id, kind)) = open.iter().find(|(id, _)| id == first) {
        return match (*kind, rest.trim()) {
            ("confirm", "yes") => Some((id.clone(), Answer::Confirm(true))),
            ("confirm", "no") => Some((id.clone(), Answer::Confirm(false))),
            ("text", t) if !t.is_empty() => Some((id.clone(), Answer::Text(Some(t.into())))),
            _ => None,
        };
    }
    match open {
        [(id, "text")] if !msg.is_empty() => Some((id.clone(), Answer::Text(Some(msg.into())))),
        _ => None,
    }
}

/// Listens for answers while that is switched on. It counts as someone who can
/// answer, so questions wait for the phone instead of a window nobody sees.
async fn answers(engine: Arc<Engine>) {
    loop {
        let cfg = engine.cfg();
        let on = cfg.phone_alerts.clone().filter(|a| cfg.phone_answers && valid(a));
        let Some(address) = on else {
            tokio::time::sleep(Duration::from_secs(3)).await;
            continue;
        };
        let (server, topic) = split(&address).unwrap();
        let url = format!("{server}/{topic}-reply/json");
        if let Ok(r) = http().get(&url).send().await.and_then(|r| r.error_for_status()) {
            engine.prompts.phone_listens(true);
            let mut body = r.bytes_stream();
            let mut buf = Vec::new();
            loop {
                let c = engine.cfg();
                if !c.phone_answers || c.phone_alerts.as_deref() != Some(address.as_str()) {
                    break;
                }
                // The server sends a sign of life every 45 seconds.
                match tokio::time::timeout(Duration::from_secs(5), body.next()).await {
                    Err(_) => continue,
                    Ok(Some(Ok(b))) => buf.extend_from_slice(&b),
                    Ok(_) => break,
                }
                while let Some(i) = buf.iter().position(|b| *b == b'\n') {
                    let line: Vec<u8> = buf.drain(..=i).collect();
                    let Ok(v) = serde_json::from_slice::<Value>(&line) else { continue };
                    if v["event"] != "message" {
                        continue;
                    }
                    let said = v["message"].as_str().unwrap_or("");
                    if let Some((id, a)) = read_answer(said, &engine.prompts.open_questions()) {
                        engine.audit.record("phone", json!({"answered": id}));
                        engine.prompts.answer(&id, a);
                    }
                }
                if buf.len() > 1 << 20 {
                    break;
                }
            }
            engine.prompts.phone_listens(false);
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert!(valid(&new_address()));
        assert_ne!(new_address(), new_address());
        assert_eq!(split("seadive-0123456789"), Some(("https://ntfy.sh", "seadive-0123456789")));
        for bad in ["", "ntfy.sh/x", "https://ntfy.sh/short", "https://ntfy.sh/", "https://ntfy.sh/has space here ok"] {
            assert!(!valid(bad), "{bad}");
        }
    }

    #[test]
    fn answers_reach_only_their_question() {
        let q = |k| vec![("abc123".to_string(), k)];
        assert!(matches!(read_answer("abc123 yes", &q("confirm")), Some((_, Answer::Confirm(true)))));
        assert!(matches!(read_answer("abc123 no", &q("confirm")), Some((_, Answer::Confirm(false)))));
        // A stray "yes" approves nothing, and passwords never come this way.
        assert!(read_answer("yes", &q("confirm")).is_none());
        assert!(read_answer("zzz yes", &q("confirm")).is_none());
        assert!(read_answer("abc123 yes", &q("confirm_here")).is_none(), "payments and wipes only at the computer");
        assert!(read_answer("abc123 hunter2", &q("secret")).is_none());
        assert!(read_answer("hunter2", &q("secret")).is_none());
        assert!(
            matches!(read_answer("blue whales", &q("text")), Some((_, Answer::Text(Some(t)))) if t == "blue whales")
        );
    }
}
