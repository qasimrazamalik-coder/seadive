//! Scheduled tasks: "every morning at 9, check my email and summarise it".
//! They run inside `seadive daemon`, `seadive serve` and `seadive ui`, one at a
//! time, and the daemon can start with your computer.
//!
//! When to run, in plain words:
//!   `every 30m`  `every 2h`  `daily 09:00`  `09:00`  `weekdays 08:30`
//!   `weekends 10:00`  `mon,wed,fri 18:00`  `once 2026-12-21 10:00`

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Weekday};
use serde::{Deserialize, Serialize};

use crate::engine::Engine;

#[derive(Debug, Clone, PartialEq)]
pub enum When {
    Every(Duration),
    At {
        time: NaiveTime,
        days: Vec<Weekday>,
    },
    Once(NaiveDateTime),
    /// A new file in a folder.
    File {
        dir: PathBuf,
        pattern: String,
    },
    /// A new email that fits a Gmail search.
    Email {
        query: String,
    },
}

fn weekday(s: &str) -> Option<Weekday> {
    let d: String = s.to_lowercase().chars().take(3).collect();
    Some(match d.as_str() {
        "mon" => Weekday::Mon,
        "tue" => Weekday::Tue,
        "wed" => Weekday::Wed,
        "thu" => Weekday::Thu,
        "fri" => Weekday::Fri,
        "sat" => Weekday::Sat,
        "sun" => Weekday::Sun,
        _ => return None,
    })
}

fn time_of(s: &str) -> Result<NaiveTime> {
    let t = s.trim().to_lowercase();
    let (t, pm) = match (t.strip_suffix("pm"), t.strip_suffix("am")) {
        (Some(x), _) => (x.trim().to_string(), Some(true)),
        (_, Some(x)) => (x.trim().to_string(), Some(false)),
        _ => (t, None),
    };
    let (h, m) = t.split_once(':').map(|(h, m)| (h.to_string(), m.to_string())).unwrap_or((t.clone(), "0".into()));
    let mut h: u32 = h.parse().map_err(|_| anyhow!("{s:?} is not a time like 09:00"))?;
    let m: u32 = m.parse().map_err(|_| anyhow!("{s:?} is not a time like 09:00"))?;
    match pm {
        Some(true) if h < 12 => h += 12,
        Some(false) if h == 12 => h = 0,
        _ => {}
    }
    NaiveTime::from_hms_opt(h, m, 0).ok_or_else(|| anyhow!("{s:?} is not a time of day"))
}

impl std::str::FromStr for When {
    type Err = anyhow::Error;
    fn from_str(spec: &str) -> Result<When> {
        if let Some(w) = crate::triggers::parse(spec)? {
            return Ok(w);
        }
        let s = spec.trim().to_lowercase();
        let words: Vec<&str> = s.split_whitespace().collect();
        if let Some(rest) = s.strip_prefix("every ").or_else(|| s.strip_prefix("har ")) {
            let r = rest.trim();
            let num: String = r.chars().take_while(|c| c.is_ascii_digit()).collect();
            let unit = r[num.len()..].trim();
            if !num.is_empty() {
                let n: u64 = num.parse()?;
                let secs = match unit {
                    "m" | "min" | "mins" | "minute" | "minutes" => n * 60,
                    "h" | "hr" | "hrs" | "hour" | "hours" | "ghanta" | "ghante" => n * 3600,
                    "d" | "day" | "days" | "din" => n * 86400,
                    _ => bail!("use minutes, hours or days: every 30m, every 2h"),
                };
                if secs < 60 {
                    bail!("the shortest interval is one minute");
                }
                return Ok(When::Every(Duration::from_secs(secs)));
            }
            if let Some(t) = r.strip_prefix("day ").or_else(|| r.strip_prefix("morning ")) {
                return Ok(When::At { time: time_of(t)?, days: vec![] });
            }
            if r == "hour" {
                return Ok(When::Every(Duration::from_secs(3600)));
            }
        }
        if let Some(rest) = s.strip_prefix("once ") {
            let dt = NaiveDateTime::parse_from_str(rest.trim(), "%Y-%m-%d %H:%M")
                .context("write once like: once 2026-12-21 10:00")?;
            return Ok(When::Once(dt));
        }
        if let Ok(dt) = NaiveDateTime::parse_from_str(&s, "%Y-%m-%d %H:%M") {
            return Ok(When::Once(dt));
        }
        match words.as_slice() {
            [t] => Ok(When::At { time: time_of(t)?, days: vec![] }),
            ["daily" | "everyday" | "roz", t] => Ok(When::At { time: time_of(t)?, days: vec![] }),
            ["weekdays", t] => Ok(When::At {
                time: time_of(t)?,
                days: vec![Weekday::Mon, Weekday::Tue, Weekday::Wed, Weekday::Thu, Weekday::Fri],
            }),
            ["weekends", t] => Ok(When::At { time: time_of(t)?, days: vec![Weekday::Sat, Weekday::Sun] }),
            [days, t] => {
                let days: Vec<Weekday> =
                    days.split(',').map(|d| weekday(d.trim()).ok_or_else(|| anyhow!("{d:?} is not a day"))).collect::<Result<_>>()?;
                Ok(When::At { time: time_of(t)?, days })
            }
            _ => bail!(
                "could not read {spec:?}. Examples: every 30m, daily 09:00, weekdays 08:30, mon,fri 18:00, once 2026-12-21 10:00, file ~/Downloads *.pdf, email from:someone@example.com"
            ),
        }
    }
}

impl When {
    /// Started by something that happens, not by the clock.
    pub fn is_trigger(&self) -> bool {
        matches!(self, When::File { .. } | When::Email { .. })
    }

    /// The first time strictly after `after`.
    pub fn next_after(&self, after: DateTime<Local>) -> Option<DateTime<Local>> {
        match self {
            When::File { .. } | When::Email { .. } => None,
            When::Every(d) => Some(after + chrono::Duration::from_std(*d).ok()?),
            When::Once(dt) => {
                let t = Local.from_local_datetime(dt).earliest()?;
                (t > after).then_some(t)
            }
            When::At { time, days } => {
                let mut day: NaiveDate = after.date_naive();
                for _ in 0..8 {
                    if days.is_empty() || days.contains(&day.weekday()) {
                        if let Some(t) = Local.from_local_datetime(&day.and_time(*time)).earliest() {
                            if t > after {
                                return Some(t);
                            }
                        }
                    }
                    day = day.succ_opt()?;
                }
                None
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Schedule {
    pub id: String,
    pub when: String,
    pub task: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub speak: bool,
    #[serde(default)]
    pub next: Option<String>,
    #[serde(default)]
    pub last_run: Option<String>,
    #[serde(default)]
    pub last_result: Option<String>,
}

fn yes() -> bool {
    true
}

pub fn path() -> PathBuf {
    crate::config::Config::data_dir().join("schedules.json")
}

pub fn load() -> Vec<Schedule> {
    std::fs::read_to_string(path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn save(list: &[Schedule]) -> Result<()> {
    let p = path();
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(list)?)?;
    std::fs::rename(tmp, p)?;
    Ok(())
}

pub fn add(when: &str, task: &str, speak: bool) -> Result<Schedule> {
    let w: When = when.parse()?;
    let next = w.next_after(Local::now());
    if next.is_none() && !w.is_trigger() {
        bail!("that time is already past");
    }
    let s = Schedule {
        id: uuid::Uuid::new_v4().simple().to_string()[..8].to_string(),
        when: when.trim().to_string(),
        task: task.trim().to_string(),
        enabled: true,
        speak,
        next: next.map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, false)),
        last_run: None,
        last_result: None,
    };
    if s.task.is_empty() {
        bail!("the task is empty");
    }
    let mut list = load();
    list.push(s.clone());
    save(&list)?;
    Ok(s)
}

pub fn remove(id: &str) -> Result<bool> {
    let mut list = load();
    let n = list.len();
    list.retain(|s| s.id != id);
    save(&list)?;
    crate::triggers::forget(id);
    Ok(list.len() != n)
}

pub fn set_enabled(id: &str, on: bool) -> Result<bool> {
    let mut list = load();
    let mut found = false;
    for s in list.iter_mut().filter(|s| s.id == id) {
        s.enabled = on;
        if on {
            s.next = s
                .when
                .parse::<When>()
                .ok()
                .and_then(|w| w.next_after(Local::now()))
                .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, false));
        }
        found = true;
    }
    save(&list)?;
    Ok(found)
}

fn due(s: &Schedule, now: DateTime<Local>) -> bool {
    s.enabled && s.next.as_deref().and_then(|n| DateTime::parse_from_rfc3339(n).ok()).is_some_and(|n| n <= now)
}

fn set_result(id: &str, text: &str) -> Result<()> {
    let mut list = load();
    if let Some(x) = list.iter_mut().find(|x| x.id == id) {
        x.last_result = Some(text.chars().take(500).collect());
    }
    save(&list)
}

fn mail_time() -> bool {
    static LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    let mut l = LAST.lock().unwrap();
    let go = l.is_none_or(|t| t.elapsed() > Duration::from_secs(60));
    if go {
        *l = Some(std::time::Instant::now());
    }
    go
}

/// Runs due schedules forever, one task at a time. A schedule missed while the
/// computer was off runs once when SeaDive starts, then keeps its rhythm.
pub async fn run_forever(engine: Arc<Engine>) {
    let jobs = async {
        loop {
            if let Err(e) = tick(&engine).await {
                tracing::warn!("schedules: {e}");
            }
            tokio::time::sleep(Duration::from_secs(10)).await;
        }
    };
    // On its own, so a long job does not make the report late.
    let report = async {
        loop {
            crate::report::at_its_hour(&engine).await;
            tokio::time::sleep(Duration::from_secs(10)).await;
        }
    };
    tokio::join!(jobs, report);
}

pub async fn tick(engine: &Arc<Engine>) -> Result<usize> {
    let now = Local::now();
    let mut list = load();
    // Jobs meant for the phone do not run on the computer instead.
    if engine.busy() || crate::phone::AWAY.load(std::sync::atomic::Ordering::SeqCst) {
        return Ok(0);
    }
    let mut news = None;
    let mut hit = list.iter().find(|s| due(s, now)).map(|s| s.id.clone());
    if hit.is_none() {
        for s in list.iter().filter(|s| s.enabled) {
            let w = match s.when.parse::<When>() {
                Ok(w) => w,
                // The folder was deleted or its drive is not there.
                Err(e) => {
                    let e = format!("not watching: {e}");
                    if s.last_result.as_ref() != Some(&e) {
                        set_result(&s.id, &e)?;
                    }
                    continue;
                }
            };
            // Mail is asked for less often: every look goes over the internet.
            if !w.is_trigger() || matches!(w, When::Email { .. }) && !mail_time() {
                continue;
            }
            match crate::triggers::look(&s.id, &w).await {
                Ok(Some(n)) => {
                    news = Some(n);
                    hit = Some(s.id.clone());
                    break;
                }
                Ok(None) if s.last_result.as_ref().is_some_and(|r| r.starts_with("not watching:")) => {
                    set_result(&s.id, "watching again")?
                }
                Ok(None) => {}
                Err(e) => {
                    let e = format!("not watching: {e:#}");
                    if s.last_result.as_ref() != Some(&e) {
                        tracing::warn!("{}: {e}", s.when);
                        set_result(&s.id, &e)?;
                    }
                }
            }
        }
    }
    let Some(hit) = hit else { return Ok(0) };
    // The list may have changed while the mail was asked for.
    list = load();
    let Some(i) = list.iter().position(|s| s.id == hit && s.enabled) else { return Ok(0) };
    let s = list[i].clone();
    let when: When = s.when.parse()?;
    list[i].last_run = Some(now.to_rfc3339_opts(chrono::SecondsFormat::Secs, false));
    list[i].next = when.next_after(now).map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, false));
    if matches!(when, When::Once(_)) {
        list[i].enabled = false;
    }
    save(&list)?;

    let cfg = engine.cfg();
    let planners = crate::provider::chain(&cfg, None)?;
    let decider = cfg
        .decider
        .as_deref()
        .and_then(|d| crate::provider::Provider::parse(d, 30).ok())
        .map(|provider| crate::decider::Decider { provider });
    engine.audit.record("schedule", serde_json::json!({"id": s.id, "when": s.when, "task": s.task}));
    tracing::info!("scheduled task {}: {}", s.id, s.task);
    let id = crate::mcp::spawn_task(
        engine.clone(),
        planners,
        decider,
        format!("{}{}", s.task, news.as_ref().map_or("", |n| &n.text)),
        crate::agent::RunOpts { speak: s.speak, max_steps: None, alongside: false, ..Default::default() },
    );
    // Wait for it, then keep the result next to the schedule.
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let done = engine
            .tasks
            .lock()
            .unwrap()
            .get(&id)
            .filter(|r| !matches!(r.state.as_str(), "running" | "queued"))
            .map(|r| (r.result.clone(), r.steps > 1 || !r.result.contains("no AI answered")));
        if let Some((result, begun)) = done {
            if let Some(n) = &news {
                crate::triggers::ended(&s.id, n, begun);
            }
            set_result(&s.id, &result)?;
            return Ok(1);
        }
    }
}

/// Makes `seadive daemon` start when you sign in to the computer.
pub fn install_startup(exe: &std::path::Path) -> Result<String> {
    let exe = exe.display().to_string();
    if cfg!(windows) {
        let tr = format!("\"{exe}\" daemon");
        let out = std::process::Command::new("schtasks")
            .args(["/Create", "/TN", "SeaDive", "/TR", &tr, "/SC", "ONLOGON", "/RL", "LIMITED", "/F"])
            .output()
            .context("schtasks")?;
        if !out.status.success() {
            bail!("schtasks: {}", String::from_utf8_lossy(&out.stderr));
        }
        Ok("SeaDive will start when you sign in to Windows (Task Scheduler: SeaDive).".into())
    } else if cfg!(target_os = "macos") {
        let dir = dirs::home_dir().context("no home folder")?.join("Library/LaunchAgents");
        std::fs::create_dir_all(&dir)?;
        let p = dir.join("dev.seadive.daemon.plist");
        let home = std::env::var("SEADIVE_HOME").unwrap_or_default();
        std::fs::write(
            &p,
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>Label</key><string>dev.seadive.daemon</string>
<key>ProgramArguments</key><array><string>{exe}</string><string>daemon</string></array>
<key>EnvironmentVariables</key><dict><key>SEADIVE_HOME</key><string>{home}</string></dict>
<key>RunAtLoad</key><true/><key>KeepAlive</key><true/>
</dict></plist>
"#
            ),
        )?;
        Ok(format!("SeaDive will start when you log in ({}). Run: launchctl load {}", p.display(), p.display()))
    } else {
        let dir = dirs::config_dir().context("no config folder")?.join("autostart");
        std::fs::create_dir_all(&dir)?;
        let p = dir.join("seadive.desktop");
        std::fs::write(&p, format!("[Desktop Entry]\nType=Application\nName=SeaDive\nExec=\"{exe}\" daemon\nX-GNOME-Autostart-enabled=true\n"))?;
        Ok(format!("SeaDive will start when you log in ({}).", p.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> DateTime<Local> {
        Local.from_local_datetime(&NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()).unwrap()
    }

    #[test]
    fn reads_plain_schedules() {
        assert_eq!("every 30m".parse::<When>().unwrap(), When::Every(Duration::from_secs(1800)));
        assert_eq!("every 2 hours".parse::<When>().unwrap(), When::Every(Duration::from_secs(7200)));
        assert!("every 10s".parse::<When>().is_err());
        let w: When = "daily 9:05".parse().unwrap();
        assert_eq!(w, When::At { time: NaiveTime::from_hms_opt(9, 5, 0).unwrap(), days: vec![] });
        assert_eq!(
            "7pm".parse::<When>().unwrap(),
            When::At { time: NaiveTime::from_hms_opt(19, 0, 0).unwrap(), days: vec![] }
        );
        assert!("mon,fri 18:00".parse::<When>().is_ok());
        assert!("blursday 9:00".parse::<When>().is_err());
        assert!("once 2027-01-02 10:00".parse::<When>().is_ok());
    }

    #[test]
    fn finds_the_next_run() {
        // 2026-12-19 is a Saturday.
        let sat = at("2026-12-19 10:00");
        let daily: When = "daily 09:00".parse().unwrap();
        assert_eq!(daily.next_after(sat), Some(at("2026-12-20 09:00")));
        let wd: When = "weekdays 08:30".parse().unwrap();
        assert_eq!(wd.next_after(sat), Some(at("2026-12-21 08:30")), "skips the weekend");
        let later_today: When = "daily 11:00".parse().unwrap();
        assert_eq!(later_today.next_after(sat), Some(at("2026-12-19 11:00")));
        let every: When = "every 30m".parse().unwrap();
        assert_eq!(every.next_after(sat), Some(at("2026-12-19 10:30")));
        let once: When = "once 2026-12-18 10:00".parse().unwrap();
        assert_eq!(once.next_after(sat), None, "past one-off times never run");
    }
}
