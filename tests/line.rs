//! The private line to the browser: nothing else on this computer can use it.

use std::path::PathBuf;
use std::time::Duration;

use seadive::browser::{find_browser, Browser};

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("seadive-line-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn page(d: &std::path::Path) -> String {
    std::fs::create_dir_all(d).unwrap();
    let f = d.join("p.html");
    std::fs::write(&f, "<title>Here</title><button onclick=\"alert('hello');document.title='Pressed'\">Press me</button><a target=_blank href=p.html>Another</a>").unwrap();
    format!("file:///{}", f.display().to_string().replace('\\', "/").trim_start_matches('/'))
}

#[tokio::test]
async fn no_port_is_open_and_the_browser_still_obeys() {
    if find_browser().is_none() {
        eprintln!("skipped: no browser here");
        return;
    }
    let d = dir("private");
    let url = page(&d);
    let mut b = Browser::new(0, true, None, d.join("profile"));
    b.open(&url).await.unwrap();
    let l = seadive::line::open_line(&d.join("profile")).expect("a line");
    eprintln!("private line: {}", l.private);
    assert!(l.private || std::env::var("SEADIVE_MUST_LOCK").is_err(), "it fell back to a port");
    if l.private {
        assert!(!d.join("profile/DevToolsActivePort").exists(), "a port is open");
    }
    let at = b.locate("Press me").await.unwrap();
    b.click(&at).await.unwrap();
    assert!(b.take_dialogs().join(" ").contains("hello"));
    assert!(b.read(1, 500).await.unwrap().contains("Pressed"));
    let at = b.locate("Another").await.unwrap();
    assert!(b.click(&at).await.unwrap().contains("new tab"));
    assert!(b.tabs().await.unwrap().starts_with("2 tab"));
    b.tab("close").await.unwrap();
    assert!(b.tabs().await.unwrap().starts_with("1 tab"));
    assert!(b.screenshot().await.unwrap().len() > 1000);

    // A second task shares it and does not see the first one's tabs; the first to
    // leave does not take it from the other.
    let mut c = Browser::new(0, true, None, d.join("profile"));
    c.open(&url).await.unwrap();
    assert!(c.tabs().await.unwrap().starts_with("1 tab"));
    b.leave().await;
    assert!(c.read(1, 500).await.unwrap().contains("Here"));
    c.leave().await;
    assert!(!l.alive() && seadive::line::open_line(&d.join("profile")).is_none());
    // And it starts again.
    c.open(&url).await.unwrap();
    c.leave().await;
    let _ = std::fs::remove_dir_all(&d);
}

#[tokio::test]
async fn a_profile_another_program_holds_is_left_alone() {
    if find_browser().is_none() || cfg!(windows) {
        return;
    }
    let d = dir("held");
    let url = page(&d);
    std::fs::create_dir_all(d.join("profile")).unwrap();
    // Another open file counts as another holder.
    let f = std::fs::File::create(d.join("profile/seadive.lock")).unwrap();
    #[cfg(unix)]
    unsafe {
        use std::os::fd::AsRawFd;
        assert_eq!(libc::flock(f.as_raw_fd(), libc::LOCK_EX), 0);
    }
    let mut b = Browser::new(0, true, None, d.join("profile"));
    b.open(&url).await.unwrap();
    assert!(b.take_dialogs().join(" ").contains("not signed in"));
    assert!(d.join("profile-2").is_dir());
    b.leave().await;
    drop(f);
    let _ = std::fs::remove_dir_all(&d);
}

#[tokio::test]
async fn the_browser_that_dies_comes_back() {
    if find_browser().is_none() {
        return;
    }
    let d = dir("dies");
    let url = page(&d);
    let mut b = Browser::new(0, true, None, d.join("profile"));
    b.open(&url).await.unwrap();
    seadive::line::open_line(&d.join("profile")).unwrap().close_browser().await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    b.open(&url).await.unwrap();
    assert!(b.read(1, 500).await.unwrap().contains("Here"));
    b.leave().await;
    let _ = std::fs::remove_dir_all(&d);
}
