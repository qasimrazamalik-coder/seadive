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
            json!({"time": t["time"].as_str().unwrap_or("").get(11..16), "task": t["task"], "state": t["state"],
                   "result": crate::tools::clip(t["summary"].as_str().unwrap_or(""), 240), "steps": t["steps"], "ms": t["ms"]})
        })
        .collect();
    let done = tasks.iter().filter(|t| t["state"] == "done").count();
    let failed = tasks.iter().filter(|t| matches!(t["state"].as_str(), Some("failed" | "outofsteps"))).count();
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
           "refused": refused.count(), "text": text, "speed": speed(&cfg.log_dir(), 300)})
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

/// Today's report at the hour you chose, in the app and on the phone.
pub async fn at_its_hour(engine: &std::sync::Arc<crate::engine::Engine>) {
    static LAST: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
    let cfg = engine.cfg();
    let Some(at) = cfg.report_at.clone() else { return };
    let now = chrono::Local::now();
    let today = now.format("%Y-%m-%d").to_string();
    // Within the hour after it, so a computer that was asleep still gets it but not at midnight.
    let Ok(t) = chrono::NaiveTime::parse_from_str(at.trim(), "%H:%M") else { return };
    let late = now.time().signed_duration_since(t).num_minutes();
    let mark = Config::data_dir().join("last-report");
    if !(0..60).contains(&late)
        || *LAST.lock().unwrap() == today
        || std::fs::read_to_string(&mark).is_ok_and(|d| d == today)
    {
        return;
    }
    *LAST.lock().unwrap() = today.clone();
    let _ = std::fs::write(&mark, &today);
    let r = day(&cfg, &today);
    let text = r["text"].as_str().unwrap_or("").to_string();
    engine.prompts.emit(crate::prompt::UiEvent::Report { text: text.clone() });
    if let Some(to) = &cfg.phone_alerts {
        if let Err(e) = crate::notify::report(to, &text).await {
            tracing::warn!("phone alert: {e:#}");
        }
    }
}
