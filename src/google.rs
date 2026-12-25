//! Gmail, Calendar and Drive over Google's own API: exact and quick, with no
//! clicking through pages. You sign in on Google's page in your browser; the
//! password never passes through SeaDive. It can read mail and files, write
//! drafts and add events. It has no command to send mail and none to delete.
//!
//! Google wants every program to have its own "client ID". A free one is made
//! once in the Google Cloud console (docs/google.md) and pasted in the app.

use std::path::PathBuf;
use std::sync::{LazyLock, RwLock};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const SCOPES: &str = "https://www.googleapis.com/auth/gmail.readonly https://www.googleapis.com/auth/gmail.compose https://www.googleapis.com/auth/calendar.events https://www.googleapis.com/auth/drive.readonly";

#[derive(Default, Clone, Serialize, Deserialize)]
struct Saved {
    id: String,
    secret: String,
    refresh: String,
    account: String,
    #[serde(skip)]
    access: String,
    #[serde(skip)]
    until: u64,
}

static NOW: LazyLock<RwLock<Saved>> = LazyLock::new(|| RwLock::new(read().unwrap_or_default()));
/// What went wrong with the last sign-in, for the app.
static TROUBLE: RwLock<String> = RwLock::new(String::new());

fn path() -> PathBuf {
    crate::config::Config::data_dir().join("google.dat")
}

fn read() -> Result<Saved> {
    Ok(serde_json::from_slice(&crate::vault::unprotect(&std::fs::read(path())?)?)?)
}

/// Encrypted for your Windows account, readable only by you elsewhere.
fn write(s: &Saved) -> Result<()> {
    crate::keys::write_private(&path(), &crate::vault::protect(&serde_json::to_vec(s)?)?)
}

/// Google's addresses; tests put their own server here.
fn at(real: &str, path: &str) -> String {
    let test = std::env::var("SEADIVE_GOOGLE").ok().filter(|v| cfg!(debug_assertions) && !v.is_empty());
    format!("{}{path}", test.as_deref().unwrap_or(real))
}

fn http() -> reqwest::Client {
    reqwest::Client::builder().timeout(Duration::from_secs(40)).build().unwrap_or_default()
}

pub fn connected() -> bool {
    !NOW.read().unwrap().refresh.is_empty()
}

pub fn state() -> Value {
    let s = NOW.read().unwrap();
    json!({"client": !s.id.is_empty(), "connected": !s.refresh.is_empty(), "account": s.account, "trouble": *TROUBLE.read().unwrap()})
}

pub fn set_client(id: &str, secret: &str) -> Result<()> {
    let (id, secret) = (id.trim(), secret.trim());
    let odd = |s: &str| s.len() > 300 || s.chars().any(|c| !c.is_ascii_graphic());
    if !id.ends_with(".apps.googleusercontent.com") || odd(id) {
        bail!("the client ID ends with .apps.googleusercontent.com; copy it from the Google Cloud console");
    }
    if odd(secret) {
        bail!("that does not look like a client secret: copy only the secret itself");
    }
    let s = Saved { id: id.into(), secret: secret.into(), ..Default::default() };
    write(&s)?;
    *NOW.write().unwrap() = s;
    Ok(())
}

/// Takes back the permission at Google and forgets the account. The client ID stays.
pub async fn forget() -> Result<()> {
    let old = NOW.read().unwrap().clone();
    let s = Saved { id: old.id, secret: old.secret, ..Default::default() };
    write(&s)?;
    *NOW.write().unwrap() = s;
    if !old.refresh.is_empty() {
        let url = at("https://oauth2.googleapis.com", "/revoke");
        let r = http().post(url).form(&[("token", &old.refresh)]).send().await;
        r.context("signed out here; Google could not be told, remove SeaDive at myaccount.google.com/connections")?;
    }
    Ok(())
}

fn random() -> Result<String> {
    let mut b = [0u8; 32];
    getrandom::getrandom(&mut b).map_err(|e| anyhow!("no random numbers: {e}"))?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b))
}

/// Starts a sign-in: gives the page to open, and waits in the background for
/// Google to send the browser back to this computer.
pub async fn connect() -> Result<String> {
    use sha2::Digest;
    let c = NOW.read().unwrap().clone();
    if c.id.is_empty() {
        bail!("paste the client ID first");
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let back = format!("http://127.0.0.1:{}", listener.local_addr()?.port());
    let (state, verifier) = (random()?, random()?);
    let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(verifier.as_bytes()));
    let url = reqwest::Url::parse_with_params(
        &at("https://accounts.google.com", "/o/oauth2/v2/auth"),
        &[
            ("client_id", c.id.as_str()),
            ("redirect_uri", &back),
            ("response_type", "code"),
            ("scope", SCOPES),
            ("access_type", "offline"),
            ("prompt", "consent"),
            ("state", &state),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
        ],
    )?;
    TROUBLE.write().unwrap().clear();
    tokio::spawn(async move {
        let r = tokio::time::timeout(Duration::from_secs(600), wait(listener, &back, &state, &verifier)).await;
        let r = r.unwrap_or_else(|_| Err(anyhow!("nobody signed in within ten minutes")));
        if let Err(e) = r {
            tracing::warn!("Google sign-in: {e:#}");
            *TROUBLE.write().unwrap() = format!("{e:#}");
        }
    });
    Ok(url.into())
}

async fn wait(l: tokio::net::TcpListener, back: &str, state: &str, verifier: &str) -> Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    loop {
        let (mut sock, _) = l.accept().await?;
        let mut buf = vec![0u8; 8192];
        let mut n = 0;
        // Only the first line matters, and it may come in pieces.
        while n < buf.len() && !buf[..n].contains(&b'\n') {
            match tokio::time::timeout(Duration::from_secs(5), sock.read(&mut buf[n..])).await {
                Ok(Ok(k)) if k > 0 => n += k,
                _ => break,
            }
        }
        let line = String::from_utf8_lossy(&buf[..n]).lines().next().unwrap_or("").to_string();
        let target = line.split(' ').nth(1).unwrap_or("/").to_string();
        let q: std::collections::HashMap<String, String> = reqwest::Url::parse(&format!("http://x{target}"))
            .map(|u| u.query_pairs().into_owned().collect())
            .unwrap_or_default();
        // Anything else that knocks (the browser's icon request, another program) is not the answer.
        let ours = q.get("state").is_some_and(|s| s == state);
        let r = match (&ours, q.get("code"), q.get("error")) {
            (true, Some(code), _) => Some(exchange(code, back, verifier).await),
            (true, None, e) => Some(Err(anyhow!("Google said: {}", e.map_or("nothing", |e| e)))),
            _ => None,
        };
        let (status, text) = match &r {
            Some(Ok(())) => ("200 OK", "SeaDive is connected. You can close this page."),
            Some(Err(_)) => ("200 OK", "That did not work. Go back to SeaDive to see why."),
            None => ("404 Not Found", "Nothing here."),
        };
        let body = format!("<!doctype html><meta charset=utf-8><title>SeaDive</title><p style='font:20px sans-serif;margin:3em'>{text}</p>");
        let head = format!("HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n", body.len());
        let _ = sock.write_all((head + &body).as_bytes()).await;
        let _ = sock.shutdown().await;
        if let Some(r) = r {
            return r;
        }
    }
}

async fn token(form: &[(&str, &str)]) -> Result<Value> {
    let r = http().post(at("https://oauth2.googleapis.com", "/token")).form(form).send().await?;
    let ok = r.status().is_success();
    let v: Value = r.json().await.unwrap_or(Value::Null);
    if !ok {
        bail!("{}", v["error_description"].as_str().or(v["error"].as_str()).unwrap_or("Google refused the sign-in"));
    }
    Ok(v)
}

async fn exchange(code: &str, back: &str, verifier: &str) -> Result<()> {
    let mut s = NOW.read().unwrap().clone();
    let v = token(&[
        ("client_id", &s.id),
        ("client_secret", &s.secret),
        ("code", code),
        ("code_verifier", verifier),
        ("grant_type", "authorization_code"),
        ("redirect_uri", back),
    ])
    .await?;
    s.refresh = v["refresh_token"].as_str().context("Google gave no lasting permission; try again")?.into();
    s.access = v["access_token"].as_str().unwrap_or("").into();
    s.until = crate::now_ms() + v["expires_in"].as_u64().unwrap_or(0).saturating_sub(60) * 1000;
    *NOW.write().unwrap() = s;
    // Google lets people leave boxes empty on its page.
    let given = v["scope"].as_str().unwrap_or(SCOPES);
    let left: Vec<&str> = [
        ("gmail.readonly", "reading mail"),
        ("gmail.compose", "drafts"),
        ("calendar.events", "the calendar"),
        ("drive.readonly", "Drive"),
    ]
    .iter()
    .filter(|(k, _)| !given.contains(k))
    .map(|x| x.1)
    .collect();
    if !left.is_empty() {
        *TROUBLE.write().unwrap() =
            format!("connected, but without {}: connect again and tick every box to add it", left.join(", "));
    }
    let me = get("https://gmail.googleapis.com", "/gmail/v1/users/me/profile", &[]).await.unwrap_or(Value::Null);
    let mut now = NOW.write().unwrap();
    now.account = me["emailAddress"].as_str().unwrap_or("").into();
    write(&now)
}

async fn access() -> Result<String> {
    let s = NOW.read().unwrap().clone();
    if s.refresh.is_empty() {
        bail!("Google is not connected: open SeaDive, Settings, Google");
    }
    if !s.access.is_empty() && crate::now_ms() < s.until {
        return Ok(s.access);
    }
    let form = [
        ("client_id", s.id.as_str()),
        ("client_secret", &s.secret),
        ("refresh_token", &s.refresh),
        ("grant_type", "refresh_token"),
    ];
    let v = token(&form).await.context("Google wants you to connect again")?;
    let a = v["access_token"].as_str().context("Google gave no access")?.to_string();
    let mut now = NOW.write().unwrap();
    // Somebody may have disconnected in the meantime.
    if now.refresh != s.refresh {
        bail!("Google is not connected any more");
    }
    now.access = a.clone();
    now.until = crate::now_ms() + v["expires_in"].as_u64().unwrap_or(0).saturating_sub(60) * 1000;
    Ok(a)
}

async fn done(r: reqwest::RequestBuilder) -> Result<reqwest::Response> {
    let r = r.bearer_auth(access().await?).send().await.context("reaching Google")?;
    if r.status().is_success() {
        return Ok(r);
    }
    let code = r.status();
    let v: Value = r.json().await.unwrap_or(Value::Null);
    bail!(
        "Google said {code}: {}",
        crate::tools::clip(v["error"]["message"].as_str().unwrap_or("no reason given"), 300)
    )
}

async fn get(real: &str, path: &str, q: &[(&str, &str)]) -> Result<Value> {
    Ok(done(http().get(at(real, path)).query(q)).await?.json().await?)
}

const GMAIL: &str = "https://gmail.googleapis.com";
const CALENDAR: &str = "https://www.googleapis.com";

pub struct Mail {
    pub id: String,
    pub from: String,
    pub subject: String,
    pub date: String,
    pub snippet: String,
}

impl Mail {
    pub fn line(&self) -> String {
        format!("from {} | {} | {}", self.from, self.subject, self.date)
    }
}

/// Ids go into web addresses: only what Google's own ids are made of.
fn id(s: &str) -> Result<&str> {
    let s = s.trim();
    if s.is_empty() || !s.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)) {
        bail!("{s:?} is not an id from the list");
    }
    Ok(s)
}

fn header(v: &Value, name: &str) -> String {
    let l = v["payload"]["headers"].as_array();
    let h = l.into_iter().flatten().find(|h| h["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(name)));
    h.and_then(|h| h["value"].as_str()).unwrap_or("").to_string()
}

fn mail(v: &Value) -> Mail {
    Mail {
        id: v["id"].as_str().unwrap_or("").into(),
        from: header(v, "From"),
        subject: header(v, "Subject"),
        date: header(v, "Date"),
        snippet: v["snippet"].as_str().unwrap_or("").into(),
    }
}

/// The newest messages in the inbox that fit a Gmail search.
pub async fn newest(query: &str, n: usize) -> Result<Vec<Mail>> {
    let q = if query.contains("in:") { query.to_string() } else { format!("in:inbox {query}") };
    let v =
        get(GMAIL, "/gmail/v1/users/me/messages", &[("q", q.trim()), ("maxResults", &n.min(30).to_string())]).await?;
    let ids = v["messages"].as_array().into_iter().flatten().filter_map(|m| m["id"].as_str().map(String::from));
    let one = |i: String| async move {
        let q = [
            ("format", "metadata"),
            ("metadataHeaders", "From"),
            ("metadataHeaders", "Subject"),
            ("metadataHeaders", "Date"),
        ];
        Ok::<_, anyhow::Error>(mail(&get(GMAIL, &format!("/gmail/v1/users/me/messages/{}", id(&i)?), &q).await?))
    };
    futures_util::future::try_join_all(ids.map(one)).await
}

/// The readable text of a message: plain when there is one, otherwise the page without its tags.
fn body(p: &Value) -> Option<String> {
    let text = |p: &Value| {
        let d = p["body"]["data"].as_str()?;
        let b = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(d.trim_end_matches('=')).ok()?;
        Some(String::from_utf8_lossy(&b).into_owned())
    };
    fn walk<'a>(p: &'a Value, kind: &str, depth: u8) -> Option<&'a Value> {
        if p["mimeType"] == kind && p["body"]["data"].is_string() {
            return Some(p);
        }
        (depth < 12).then(|| p["parts"].as_array()?.iter().find_map(|c| walk(c, kind, depth + 1))).flatten()
    }
    if let Some(t) = walk(p, "text/plain", 0).and_then(text) {
        return Some(t);
    }
    let html = walk(p, "text/html", 0).and_then(text)?;
    static CUT: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?is)<(style|script|head)[^>]*>.*?</(style|script|head)>|<!--.*?-->").unwrap()
    });
    static BREAK: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"(?i)<(br|/p|/div|/tr|/li|/h\d)[^>]*>").unwrap());
    static TAG: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?s)<[^>]*>").unwrap());
    let t = CUT.replace_all(&html, "");
    let t = BREAK.replace_all(&t, "\n");
    let t = TAG.replace_all(&t, " ");
    let t = t.replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"");
    let t = t.replace("&#39;", "'").replace("&amp;", "&");
    let l: Vec<String> = t.lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).collect();
    Some(l.into_iter().filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n"))
}

fn when(s: &str) -> Result<chrono::DateTime<chrono::Local>> {
    use chrono::TimeZone;
    let n = ["%Y-%m-%d %H:%M", "%Y-%m-%dT%H:%M"]
        .iter()
        .find_map(|f| chrono::NaiveDateTime::parse_from_str(s.trim(), f).ok());
    let n = n.with_context(|| format!("write the time like 2026-12-31 15:00, not {s:?}"))?;
    chrono::Local.from_local_datetime(&n).earliest().context("that time does not exist on that day")
}

/// Runs one of the commands the AI may use. `what` is the part after the name of the service.
pub async fn run(what: &str, a: &[String]) -> Result<String> {
    let arg = |i: usize| a.get(i).map(|s| s.as_str()).unwrap_or("");
    match what {
        "gmail_search" => {
            let l = newest(arg(0), arg(1).parse().unwrap_or(10)).await?;
            if l.is_empty() {
                return Ok("no email fits that".into());
            }
            Ok(l.iter().map(|m| format!("[{}] {}\n    {}", m.id, m.line(), m.snippet)).collect::<Vec<_>>().join("\n"))
        }
        "gmail_read" => {
            let v = get(GMAIL, &format!("/gmail/v1/users/me/messages/{}", id(arg(0))?), &[("format", "full")]).await?;
            let m = mail(&v);
            let text = body(&v["payload"]).unwrap_or(m.snippet.clone());
            Ok(format!("{}\nto {}\n\n{}", m.line(), header(&v, "To"), crate::tools::clip(&text, 9000)))
        }
        "gmail_draft" => {
            let line = |s: &str| s.replace(['\r', '\n'], " ");
            let b64 = base64::engine::general_purpose::STANDARD;
            // Names and subjects outside plain English go encoded, as mail wants it.
            let subject: Vec<String> = line(arg(1))
                .chars()
                .collect::<Vec<_>>()
                .chunks(12)
                .map(|c| format!("=?UTF-8?B?{}?=", b64.encode(c.iter().collect::<String>())))
                .collect();
            let text: Vec<u8> = b64.encode(arg(2)).into_bytes();
            let text: Vec<&str> = text.chunks(76).map(|c| std::str::from_utf8(c).unwrap_or("")).collect();
            let raw = format!(
                "To: {}\r\nSubject: {}\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=UTF-8\r\nContent-Transfer-Encoding: base64\r\n\r\n{}",
                line(arg(0)),
                subject.join("\r\n "),
                text.join("\r\n")
            );
            let raw = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw);
            let url = at(GMAIL, "/gmail/v1/users/me/drafts");
            done(http().post(url).json(&json!({"message": {"raw": raw}}))).await?;
            Ok(format!("the draft to {} is in Gmail under Drafts; it was not sent", arg(0)))
        }
        "calendar_list" => {
            let days = arg(0).parse::<i64>().unwrap_or(7).clamp(1, 60);
            let now = chrono::Local::now();
            let (from, to) = (now.to_rfc3339(), (now + chrono::Duration::days(days)).to_rfc3339());
            let q = [
                ("timeMin", from.as_str()),
                ("timeMax", &to),
                ("singleEvents", "true"),
                ("orderBy", "startTime"),
                ("maxResults", "50"),
            ];
            let v = get(CALENDAR, "/calendar/v3/calendars/primary/events", &q).await?;
            let l = v["items"].as_array().cloned().unwrap_or_default();
            if l.is_empty() {
                return Ok(format!("nothing in the calendar for the next {days} days"));
            }
            let t = |e: &Value, k: &str| {
                e[k]["dateTime"]
                    .as_str()
                    .or(e[k]["date"].as_str())
                    .unwrap_or("")
                    .get(..16)
                    .map_or_else(|| e[k]["date"].as_str().unwrap_or("").to_string(), |s| s.replace('T', " "))
            };
            let one = |e: &Value| {
                let place = e["location"].as_str().map(|p| format!(" at {p}")).unwrap_or_default();
                format!(
                    "{} to {}: {}{place}",
                    t(e, "start"),
                    t(e, "end"),
                    e["summary"].as_str().unwrap_or("(no title)")
                )
            };
            Ok(l.iter().map(one).collect::<Vec<_>>().join("\n"))
        }
        "calendar_add" => {
            let from = when(arg(1))?;
            let to = from + chrono::Duration::minutes(arg(2).parse::<i64>().unwrap_or(60).clamp(5, 7 * 24 * 60));
            let e = json!({"summary": arg(0), "start": {"dateTime": from.to_rfc3339()}, "end": {"dateTime": to.to_rfc3339()}});
            done(http().post(at(CALENDAR, "/calendar/v3/calendars/primary/events")).json(&e)).await?;
            Ok(format!("added \"{}\" on {}", arg(0), from.format("%Y-%m-%d %H:%M")))
        }
        "drive_search" => {
            let w = arg(0).replace('\\', "\\\\").replace('\'', "\\'");
            let q = format!("trashed = false and (name contains '{w}' or fullText contains '{w}')");
            let q = [("q", q.as_str()), ("pageSize", "20"), ("fields", "files(id,name,mimeType,modifiedTime)")];
            let v = get(CALENDAR, "/drive/v3/files", &q).await?;
            let l = v["files"].as_array().cloned().unwrap_or_default();
            if l.is_empty() {
                return Ok("no file in Drive fits that".into());
            }
            let g = |f: &Value, k: &str| f[k].as_str().unwrap_or("").to_string();
            let one = |f: &Value| {
                let kind = g(f, "mimeType").replace("application/vnd.google-apps.", "google ");
                format!(
                    "[{}] {} ({kind}, changed {})",
                    g(f, "id"),
                    g(f, "name"),
                    g(f, "modifiedTime").get(..10).unwrap_or("")
                )
            };
            Ok(l.iter().map(one).collect::<Vec<_>>().join("\n"))
        }
        "drive_read" => {
            let i = id(arg(0))?;
            let f = get(CALENDAR, &format!("/drive/v3/files/{i}"), &[("fields", "name,mimeType,size")]).await?;
            let kind = f["mimeType"].as_str().unwrap_or("");
            let as_text = match kind {
                "application/vnd.google-apps.document" | "application/vnd.google-apps.presentation" => {
                    Some("text/plain")
                }
                "application/vnd.google-apps.spreadsheet" => Some("text/csv"),
                _ => None,
            };
            let r = match as_text {
                Some(t) => http().get(at(CALENDAR, &format!("/drive/v3/files/{i}/export"))).query(&[("mimeType", t)]),
                None if kind.starts_with("text/") || kind.contains("json") || kind.contains("xml") => {
                    if f["size"].as_str().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0) > 5_000_000 {
                        bail!("that file is too big to read here");
                    }
                    http().get(at(CALENDAR, &format!("/drive/v3/files/{i}"))).query(&[("alt", "media")])
                }
                None => bail!(
                    "{} is a {kind} file; open it with browser_open \"https://drive.google.com/file/d/{i}/view\"",
                    f["name"].as_str().unwrap_or("it")
                ),
            };
            let t = done(r).await?.text().await?;
            Ok(format!("{}\n\n{}", f["name"].as_str().unwrap_or(""), crate::tools::clip(&t, 9000)))
        }
        _ => bail!("there is no command {what}"),
    }
}

/// For the AI, only when Google is connected.
pub const COMMANDS: &str = r#"
GOOGLE (connected; exact and faster than opening the websites)
gmail_search "from:ali is:unread" [N]   newest messages that fit a Gmail search, with their ids
gmail_read "ID"
gmail_draft "to@example.com" "subject" "text"   leaves a draft; there is no command to send, the user sends it
calendar_list [DAYS]      events of the next days
calendar_add "title" "2026-12-31 15:00" [MINUTES]
drive_search "words"      files by name or content, with their ids
drive_read "ID"           text of a document, sheet or text file
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_text_of_a_message() {
        let e = |s: &str| base64::engine::general_purpose::URL_SAFE.encode(s);
        let html = json!({"mimeType": "text/html", "body": {"data": e("<style>x{}</style><p>Salam &amp; hello</p><div>سلام</div>")}});
        assert_eq!(body(&html).unwrap(), "Salam & hello\nسلام");
        let both = json!({"mimeType": "multipart/mixed", "parts": [{"mimeType": "multipart/alternative", "parts": [html, {"mimeType": "text/plain", "body": {"data": e("plain")}}]}]});
        assert_eq!(body(&both).unwrap(), "plain");
    }

    #[test]
    fn only_real_ids_and_times() {
        assert!(id("../me").is_err() && id("a?b").is_err() && id("18f-A_9").is_ok());
        assert!(when("tomorrow").is_err() && when("2026-12-31 15:00").is_ok());
        assert!(set_client("abc", "x").is_err());
    }
}
