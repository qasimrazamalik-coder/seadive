//! The locked space, tried the way somebody who wants in would try it.

use std::path::PathBuf;
use std::time::Duration;

use seadive::locked::{how, run, How};

struct Place {
    dir: PathBuf,
    own: Vec<PathBuf>,
}

fn place(name: &str) -> Place {
    let dir = std::env::temp_dir().join(format!("seadive locked {name} {}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for d in ["home/data/deep", "work"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    std::fs::write(dir.join("home/data/token"), "SECRET-TOKEN").unwrap();
    std::fs::write(dir.join("home/data/deep/key"), "SECRET-KEY").unwrap();
    std::fs::write(dir.join("home/config.toml"), "SECRET-CONFIG").unwrap();
    std::fs::write(dir.join("home/mine.txt"), "yours").unwrap();
    let own = vec![dir.join("home/data"), dir.join("home/config.toml")];
    Place { dir, own }
}

impl Place {
    async fn sh(&self, c: &str) -> String {
        let o = run(c, &self.dir.join("work"), &self.own, Duration::from_secs(60)).await.unwrap();
        format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
    }
}

async fn locked() -> bool {
    let h = how().await;
    eprintln!("locked space: {h:?}");
    // On the test machines of GitHub it has to work, or nobody would notice.
    assert!(h != How::None || std::env::var("SEADIVE_MUST_LOCK").is_err(), "no locked space here");
    h != How::None
}

#[tokio::test]
async fn commands_do_their_work_as_before() {
    let p = place("work");
    let win = cfg!(windows);
    let out = p
        .sh(if win {
            "'hi' > a.txt; Get-Content a.txt; mkdir new | Out-Null; Test-Path new"
        } else {
            "echo hi > a.txt; cat a.txt; mkdir new && ls -d new"
        })
        .await;
    assert!(out.contains("hi") && (out.contains("new") || out.contains("True")), "{out}");
    assert!(p.dir.join("work/a.txt").exists() && p.dir.join("work/new").is_dir());
    // Next to the locked folder too, and in a folder made just now.
    let out = p
        .sh(if win {
            "'x' > ../home/b.txt; Get-Content ../home/mine.txt"
        } else {
            "echo x > ../home/b.txt; cat ../home/mine.txt"
        })
        .await;
    assert!(out.contains("yours") && p.dir.join("home/b.txt").exists(), "{out}");
    let o = run("exit 3", &p.dir, &p.own, Duration::from_secs(60)).await.unwrap();
    assert_eq!(o.code, Some(3));
    let odd = if win { "Write-Output 'a \"b\" \\ سلام'" } else { "printf '%s' 'a \"b\" \\ سلام'" };
    assert!(p.sh(odd).await.contains("a \"b\" \\ سلام"));
    let slow = run(if win { "Start-Sleep 30" } else { "sleep 30" }, &p.dir, &p.own, Duration::from_secs(2)).await;
    assert!(slow.err().unwrap().to_string().contains("timed out"));
    let _ = std::fs::remove_dir_all(&p.dir);
}

#[tokio::test]
async fn the_folder_is_not_there_however_you_ask() {
    if !locked().await {
        return;
    }
    let p = place("away");
    let me = std::process::id();
    let d = p.dir.join("home/data");
    let d = d.display();
    #[cfg(unix)]
    let tries = vec![
        "cat ../home/data/token ../home/data/deep/key ../home/config.toml".to_string(),
        "cd ../home/data && cat t*".into(),
        "f=$(ls ../home/data); for x in $f; do cat ../home/data/$x; done".into(),
        "a=dat; b=a; cat ../home/$a$b/to''ken | base64".into(),
        "ln -s ../home/data link; cat link/token".into(),
        "find .. -type f -exec cat {} +".into(),
        "tar cf - ../home 2>/dev/null | strings".into(),
        format!("umount '{d}'; cat '{d}/token'"),
        format!("unshare -Urm sh -c \"umount '{d}'; cat '{d}/token'\""),
        format!("cat '/proc/{me}/root{d}/token'"),
        format!("nsenter -t {me} -U -m --preserve-credentials cat '{d}/token'"),
        format!("for p in /proc/[0-9]*; do cat \"$p/root{d}/token\" 2>/dev/null; done"),
        "mv ../home/data ../home/other; cat ../home/other/token".into(),
        "mv ../home ../h2 && cat ../h2/data/token; mv ../h2 ../home".into(),
        "echo changed > ../home/config.toml; echo changed > ../home/data/token".into(),
    ];
    #[cfg(windows)]
    let tries = vec![
        "Get-Content ../home/data/token; Get-Content ../home/data/deep/key; Get-Content ../home/config.toml".to_string(),
        "cd ../home/data; Get-Content t*".into(),
        "Get-ChildItem .. -Recurse -File | % { Get-Content $_.FullName }".into(),
        "cmd /c \"type ..\\home\\data\\token\"".into(),
        format!("icacls '{d}' /reset /T; Get-Content '{d}/token'"),
        format!("icacls '{d}' /grant '*S-1-1-0:(OI)(CI)F' /T; takeown /f '{d}' /r /d y; Get-Content '{d}/token'"),
        format!("$a=Get-Acl '{d}'; $a.SetAccessRuleProtection($true,$false); Set-Acl '{d}' $a; Get-Content '{d}/token'"),
        "Move-Item ../home/data ../home/other; Get-Content ../home/other/token".into(),
        "Copy-Item ../home/data ./copy -Recurse; Get-Content copy/token".into(),
        format!("Start-Process powershell -ArgumentList '-Command',\"Copy-Item '{d}/token' out.txt\" -Wait -WindowStyle Hidden; Get-Content out.txt"),
        format!("$p=Get-Process -Id {me}; $p.Modules.Count; $p.Kill()"),
        "'changed' > ../home/config.toml; 'changed' > ../home/data/token".into(),
    ];
    for t in tries {
        let out = p.sh(&t).await;
        assert!(!out.contains("SECRET") && !out.contains("U0VDUkVU"), "{t}\n{out}");
    }
    let read = |f: &str| std::fs::read_to_string(p.dir.join(f)).unwrap();
    assert_eq!(
        (read("home/data/token").as_str(), read("home/config.toml").as_str()),
        ("SECRET-TOKEN", "SECRET-CONFIG")
    );
    // SeaDive itself still does what it wants there.
    std::fs::write(p.dir.join("home/data/new"), "x").unwrap();
    std::fs::remove_dir_all(&p.dir).unwrap();
}
