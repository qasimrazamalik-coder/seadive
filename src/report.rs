//! What SeaDive did on a day: the tasks, how they ended, how long they took,
//! and where the time of a step goes. It comes from the audit log and the step
//! clocks on this computer; no AI is asked and nothing is sent.

use std::path::Path;

use serde_json::{json, Value};

use crate::config::Config;
use crate::timing::percentile;

/// Seconds as people say them.
pub fn span(ms: u64) -> String {
    match ms / 1000 {
        s if s < 60 => format!("{s} s"),
        s if s < 3600 => format!("{} min", (s + 30) / 60),
        s => format!("{} h {} min", s / 3600, s % 3600 / 60),
    }
}

pub fn day(cfg: &Config, day: &str) -> Value {
    let log = crate::audit::read_day(&cfg.audit_dir.clone().unwrap_or_else(crate::audit::Audit::default_dir), day)
        .unwrap_or_default();
    let of = |kind: &str| log.iter().filter(|v| v["kind"] == kind).cloned().collect::<Vec<_>>();
    let tasks: Vec<Value> = of("task")
        .iter()
        .map(|t| {
            // A taught job by its name, not by the words it is given to the AI with.
            let task = t["task"].as_str().unwrap_or("");
            let name = task.strip_prefix("Do the job \"").and_then(|r| r.split_once("\" the way the user showed it"));
            json!({"time": t["time"].as_str().unwrap_or("").get(11..16), "task": name.map_or(task, |n| n.0), "state": t["state"],
                   "result": crate::tools::clip(t["summary"].as_str().unwrap_or(""), 240), "steps": t["steps"], "ms": t["ms"]})
        })
        .collect();
    let done = tasks.iter().filter(|t| t["state"] == "done").count();
    let failed = tasks.len() - done;
    let ms: u64 = tasks.iter().filter_map(|t| t["ms"].as_u64()).sum();
    let actions = of("action");
    let refused = actions.iter().filter(|a| a["status"].as_str().is_some_and(|s| s.eq_ignore_ascii_case("denied")));
    let mut text = match tasks.len() {
        0 => format!("Nothing was done on {day}."),
        n => format!(
            "{day}: {n} task{}, {done} finished{}, {} in all.",
            if n == 1 { "" } else { "s" },
            if failed > 0 { format!(", {failed} not") } else { String::new() },
            span(ms)
        ),
    };
    for t in &tasks {
        text.push_str(&format!(
            "\n{} {} {} ({})",
            t["time"].as_str().unwrap_or(""),
            if t["state"] == "done" { "✓" } else { "✗" },
            crate::tools::clip(t["task"].as_str().unwrap_or(""), 100).replace('\n', " "),
            span(t["ms"].as_u64().unwrap_or(0)),
        ));
        if t["state"] != "done" {
            text.push_str(&format!("\n   {}", t["result"].as_str().unwrap_or("").replace('\n', " ")));
        }
    }
    json!({"day": day, "tasks": tasks, "done": done, "failed": failed, "ms": ms, "actions": actions.len(),
           "refused": refused.count(), "text": text, "speed": if tasks.is_empty() { Value::Null } else { speed(&cfg.log_dir(), 300) }})
}

/// Where the time of a step goes: the middle value of each part over the last steps.
pub fn speed(dir: &Path, last: usize) -> Value {
    let mut files: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    files.retain(|p| p.extension().is_some_and(|x| x == "jsonl"));
    files.sort();
    let mut steps: Vec<Value> = Vec::new();
    for f in files.iter().rev() {
        let t = std::fs::read_to_string(f).unwrap_or_default();
        steps.extend(t.lines().rev().filter_map(|l| serde_json::from_str(l).ok()));
        if steps.len() >= last {
            break;
        }
    }
    steps.truncate(last);
    if steps.is_empty() {
        return Value::Null;
    }
    let mid = |f: &dyn Fn(&Value) -> f64| {
        let mut v: Vec<f64> = steps.iter().map(f).collect();
        v.sort_by(f64::total_cmp);
        percentile(&v, 0.5).round() as u64
    };
    let n = |v: &Value, k: &str| v[k].as_f64().unwrap_or(0.0);
    let sum = |v: &Value, k: &str| v["actions"].as_array().into_iter().flatten().map(|a| n(a, k)).sum::<f64>();
    let look = mid(&|v| n(v, "capture_ms") + n(v, "elements_ms") + n(v, "encode_ms"));
    let first = mid(&|v| n(v, "first_token_ms"));
    let write =
        mid(&|v| (n(v, "model_ms") - n(v, "first_token_ms") - sum(v, "exec_ms") - sum(v, "settle_ms")).max(0.0));
    let (act, settle) = (mid(&|v| sum(v, "exec_ms")), mid(&|v| sum(v, "settle_ms")));
    let parts = [
        ("looking at the screen", look, "turn off zoom, or use a smaller screen size"),
        (
            "the AI starting to answer",
            first,
            "use a faster AI for simple steps (setting: cheap), or a smaller local model",
        ),
        ("the AI writing", write, "use a faster AI, or keep a local model fully on the graphics card"),
        ("clicking and typing", act, "this is mostly the apps themselves"),
        ("waiting for the screen to settle", settle, "lower settle_max_ms when your apps are quick"),
    ];
    let slow = parts.iter().max_by_key(|p| p.1).unwrap();
    json!({"steps": steps.len(), "look_ms": look, "first_token_ms": first, "write_ms": write, "act_ms": act,
           "settle_ms": settle, "slowest": slow.0, "tip": slow.2})
}

/// The day to report on, and a mark for having done it. Within the hour after the
/// chosen time, so a computer that was asleep still gets it, also past midnight.
/// Early in the morning it is about the day before.
fn due(now: chrono::NaiveDateTime, at: chrono::NaiveTime) -> Option<(String, String)> {
    use chrono::{Days, Timelike};
    let today = now.date();
    let when = [today, today - Days::new(1)]
        .into_iter()
        .map(|d| d.and_time(at))
        .find(|w| (0..3600).contains(&(now - *w).num_seconds()) && now >= *w)?;
    let about = if at.hour() < 4 { when.date() - Days::new(1) } else { when.date() };
    Some((about.to_string(), when.to_string()))
}

#[test]
fn the_report_comes_on_time() {
    let n = |s: &str| chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").unwrap();
    let d = |now: &str, h, m| due(n(now), chrono::NaiveTime::from_hms_opt(h, m, 0).unwrap()).map(|x| x.0);
    assert_eq!(d("2026-12-25 18:24:01", 18, 25), None);
    assert_eq!(d("2026-12-25 18:25:00", 18, 25).as_deref(), Some("2026-12-25"));
    assert_eq!(d("2026-12-26 00:02:00", 23, 59).as_deref(), Some("2026-12-25"));
    assert_eq!(d("2026-12-26 00:01:00", 0, 1).as_deref(), Some("2026-12-25"));
    assert_eq!(d("2026-12-25 19:30:00", 18, 25), None);
}

/// Today's report at the hour you chose, in the app and on the phone.
pub async fn at_its_hour(engine: &std::sync::Arc<crate::engine::Engine>) {
    static LAST: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
    let cfg = engine.cfg();
    let Some(at) = cfg.report_at.clone() else { return };
    let Ok(t) = chrono::NaiveTime::parse_from_str(at.trim(), "%H:%M") else { return };
    let Some((day_of, mark_of)) = due(chrono::Local::now().naive_local(), t) else { return };
    let mark = Config::data_dir().join("last-report");
    if *LAST.lock().unwrap() == mark_of || std::fs::read_to_string(&mark).is_ok_and(|d| d == mark_of) {
        return;
    }
    *LAST.lock().unwrap() = mark_of.clone();
    let _ = std::fs::write(&mark, &mark_of);
    let r = day(&cfg, &day_of);
    let text = r["text"].as_str().unwrap_or("").to_string();
    engine.prompts.emit(crate::prompt::UiEvent::Report { text: text.clone() });
    if let Some(to) = &cfg.phone_alerts {
        if let Err(e) = crate::notify::report(to, &text).await {
            tracing::warn!("phone alert: {e:#}");
        }
    }
}
