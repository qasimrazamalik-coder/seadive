//! New versions. SeaDive can look at its own GitHub releases once a day and offer
//! the new one; nothing is installed until you say so. The list of checksums must
//! carry SeaDive's signature for exactly that version, and the download must match
//! the list, before it replaces the program. Somebody who can change the release
//! page still cannot make SeaDive install something else.

use std::path::Path;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde_json::Value;

fn releases() -> String {
    // Only test builds look anywhere else: a setting could point to a false release.
    std::env::var("SEADIVE_RELEASES")
        .ok()
        .filter(|v| cfg!(debug_assertions) && !v.is_empty())
        .unwrap_or_else(|| "https://api.github.com/repos/qasimrazamalik-coder/seadive/releases/latest".into())
}

fn target() -> Result<&'static str> {
    Ok(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", _) => "x86_64-pc-windows-msvc.zip",
        ("macos", "aarch64") => "aarch64-apple-darwin.tar.gz",
        ("macos", _) => "x86_64-apple-darwin.tar.gz",
        ("linux", "x86_64") => "x86_64-unknown-linux-gnu.tar.gz",
        _ => bail!("there is no ready-made program for this system; build it from source"),
    })
}

/// The public half of the key releases are signed with.
fn key() -> String {
    let test = std::env::var("SEADIVE_RELEASE_KEY").ok().filter(|_| cfg!(debug_assertions));
    test.unwrap_or_else(|| include_str!("release.pub").into())
}

/// The version is part of what is signed, or an old release with a known hole
/// could be offered again as a new one.
fn signed(key: &str, version: &str, sums: &str, sig: &[u8]) -> bool {
    use base64::Engine as _;
    let check = || -> Option<bool> {
        let key = base64::engine::general_purpose::STANDARD.decode(key.trim()).ok()?;
        let key = ed25519_dalek::VerifyingKey::from_bytes(key.as_slice().try_into().ok()?).ok()?;
        let sig = ed25519_dalek::Signature::from_slice(sig).ok()?;
        Some(key.verify_strict(format!("SeaDive {version}\n{sums}").as_bytes(), &sig).is_ok())
    };
    check().unwrap_or(false)
}

fn numbers(v: &str) -> Vec<u64> {
    v.trim_start_matches('v').split(['.', '-']).map_while(|p| p.parse().ok()).collect()
}

pub fn newer(a: &str, than: &str) -> bool {
    numbers(a) > numbers(than)
}

fn http() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(concat!("seadive/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .build()?)
}

async fn latest() -> Result<Value> {
    let r = http()?.get(releases()).timeout(Duration::from_secs(20)).send().await?;
    if r.status().as_u16() == 404 {
        bail!("no release has been published yet");
    }
    Ok(r.error_for_status()?.json().await?)
}

/// The newer version, when there is one.
pub async fn check() -> Result<Option<String>> {
    let v = latest().await?;
    let tag = v["tag_name"].as_str().unwrap_or("").trim_start_matches('v').to_string();
    Ok(newer(&tag, env!("CARGO_PKG_VERSION")).then_some(tag))
}

async fn get(url: &str) -> Result<Vec<u8>> {
    if !cfg!(debug_assertions) && !url.starts_with("https://github.com/qasimrazamalik-coder/seadive/releases/") {
        bail!("the download is not on SeaDive's own release page, so it was not installed");
    }
    let r = http()?.get(url).timeout(Duration::from_secs(900)).send().await?.error_for_status()?;
    Ok(r.bytes().await?.to_vec())
}

/// Downloads, checks and puts in place the newest version. Returns its number;
/// it runs from the next start.
pub async fn install(exe: &Path) -> Result<String> {
    use sha2::Digest;
    if DONE.load(SeqCst) {
        bail!("the new version is installed; close SeaDive and start it again");
    }
    let v = latest().await?;
    let tag = v["tag_name"].as_str().unwrap_or("").trim_start_matches('v').to_string();
    if !newer(&tag, env!("CARGO_PKG_VERSION")) {
        bail!("this is already the newest version");
    }
    let want = target()?;
    let assets = v["assets"].as_array().cloned().unwrap_or_default();
    let find = |end: &str| {
        let a = assets.iter().find(|a| a["name"].as_str().is_some_and(|n| n.ends_with(end)))?;
        Some((a["name"].as_str()?.to_string(), a["browser_download_url"].as_str()?.to_string()))
    };
    let (name, url) = find(want).context("the release has no program for this system")?;
    let (_, sums) = find("SHA256SUMS").context("the release has no checksums, so it was not installed")?;
    let sums = String::from_utf8_lossy(&get(&sums).await?).into_owned();
    let (_, sig) = find("SHA256SUMS.sig").context("the release is not signed, so it was not installed")?;
    if !signed(&key(), &tag, &sums, &get(&sig).await?) {
        bail!("the release does not carry SeaDive's signature, so it was not installed");
    }
    let line = sums.lines().find(|l| l.split_whitespace().last().is_some_and(|n| n.trim_start_matches('*') == name));
    let sum = line.and_then(|l| l.split_whitespace().next()).context("the release has no checksum for this file")?;
    let data = get(&url).await?;
    let got: String = sha2::Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
    if !got.eq_ignore_ascii_case(sum) {
        bail!("the download does not match its checksum, so it was not installed");
    }
    let exe = exe.to_path_buf();
    tokio::task::spawn_blocking(move || put_in_place(&data, &name, &exe)).await??;
    DONE.store(!cfg!(debug_assertions), SeqCst);
    Ok(tag)
}

/// Installed already, but this is still the old one running.
static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
use std::sync::atomic::Ordering::SeqCst;

/// The installer uses the same name.
fn old_name(exe: &Path) -> std::path::PathBuf {
    let n = exe.file_name().unwrap_or_default().to_string_lossy();
    exe.with_file_name(format!("{n}.old"))
}

/// Removes the version before this one, which could not go while it ran.
pub fn tidy() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(old_name(&exe));
    }
}

fn put_in_place(data: &[u8], name: &str, exe: &Path) -> Result<()> {
    let dir = exe.parent().context("where is the program?")?;
    let tmp = dir.join(format!(".seadive-update-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).context("SeaDive may not write in its own folder")?;
    struct Tidy<'a>(&'a Path);
    impl Drop for Tidy<'_> {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.0);
        }
    }
    let _tidy = Tidy(&tmp);
    if name.ends_with(".zip") {
        zip::ZipArchive::new(std::io::Cursor::new(data))?.extract(&tmp)?;
    } else {
        let f = tmp.join("a.tar.gz");
        std::fs::write(&f, data)?;
        let st = std::process::Command::new("tar").arg("-xzf").arg(&f).arg("-C").arg(&tmp).status()?;
        if !st.success() {
            bail!("could not unpack the update");
        }
    }
    let new = tmp.join(if name.ends_with(".zip") { "seadive.exe" } else { "seadive" });
    if !new.is_file() {
        bail!("the update has no program in it");
    }
    // The starter without a black window, for an installation that has none yet.
    let starter = if name.ends_with(".zip") { "seadive-app.exe" } else { "seadive-app" };
    if tmp.join(starter).is_file() && !dir.join(starter).exists() {
        let _ = std::fs::rename(tmp.join(starter), dir.join(starter));
    }
    // A running program can be renamed but not overwritten on Windows.
    let old = old_name(exe);
    let _ = std::fs::remove_file(&old);
    std::fs::rename(exe, &old).context("moving the old version aside")?;
    if let Err(e) = std::fs::rename(&new, exe) {
        let _ = std::fs::rename(&old, exe);
        return Err(e).context("putting the new version in place");
    }
    Ok(())
}

/// Offers a new version in the app, once a day at most.
pub async fn run_forever(engine: std::sync::Arc<crate::engine::Engine>) {
    tidy();
    tokio::time::sleep(Duration::from_secs(20)).await;
    loop {
        if engine.cfg().check_updates {
            match check().await {
                Ok(Some(_)) if DONE.load(SeqCst) => {}
                Ok(Some(version)) => {
                    *engine.new_version.lock().unwrap() = Some(version.clone());
                    engine.prompts.emit(crate::prompt::UiEvent::Update { version });
                }
                Ok(None) => {}
                Err(e) => tracing::debug!("update check: {e}"),
            }
        }
        tokio::time::sleep(Duration::from_secs(24 * 3600)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::newer;

    #[test]
    fn versions_compare_as_numbers() {
        assert!(newer("0.10.0", "0.9.1") && newer("v1.0", "0.99.9") && newer("0.9.1", "0.9.0"));
        assert!(!newer("0.9.0", "0.9.0") && !newer("", "0.9.0") && !newer("nonsense", "0.9.0"));
    }
}
