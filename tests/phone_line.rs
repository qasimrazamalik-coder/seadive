//! The computer's side of the phone line against the real Java side of the app.

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};

use seadive::command::Btn;
use seadive::desk::Desktop;

const CODE: &str = "ABCD-EFGH-JKLM-2345";

#[test]
fn the_line_to_the_phone() {
    let out = std::env::temp_dir().join(format!("seadive-phone-{}", std::process::id()));
    std::env::set_var("SEADIVE_HOME", out.join("home"));
    let root = env!("CARGO_MANIFEST_DIR");
    let ok = Command::new("javac")
        .args(["-nowarn", "-d"])
        .arg(&out)
        .arg(format!("{root}/android/src/dev/seadive/helper/Line.java"))
        .arg(format!("{root}/tests/phone/Pretend.java"))
        .stderr(Stdio::null())
        .status();
    if !ok.is_ok_and(|s| s.success()) {
        eprintln!("skipped: no Java here");
        return;
    }
    let mut java = Command::new("java")
        .arg("-cp")
        .arg(&out)
        .args(["Pretend", CODE])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(java.stdout.take().unwrap()).lines().map_while(Result::ok);
    let port = lines.find_map(|l| l.strip_prefix("port ").map(String::from)).unwrap();
    let at = format!("127.0.0.1:{port}");
    // A wrong code, noise and a repeated recording all get silence.
    let err = format!("{:#}", seadive::phone::pair(&at, "ABCD-EFGH-JKLM-2346").unwrap_err());
    assert!(err.contains("check that the code"), "{err}");
    assert!(seadive::phone::pair(&at, "123").is_err() && seadive::phone::saved().is_none());
    let mut s = std::net::TcpStream::connect(&at).unwrap();
    s.write_all(&[0, 0, 0, 20]).unwrap();
    s.write_all(&[7; 20]).unwrap();
    let mut all = Vec::new();
    s.read_to_end(&mut all).unwrap();
    assert_eq!(all.len(), 16, "only its greeting");

    assert_eq!(seadive::phone::pair(&at, "abcd efgh jklm 2345").unwrap(), "Pretend 1");
    let raw = std::fs::read(out.join("home/phone.dat")).unwrap();
    assert!(!cfg!(windows) || !String::from_utf8_lossy(&raw).contains("JKLM"));
    let mut p = seadive::phone::Phone::new().unwrap();
    assert_eq!(p.capture().unwrap().img.dimensions(), (400, 800));
    let e = p.elements(50).unwrap();
    assert_eq!((e[0].name.as_str(), e[0].center()), ("Send", (140, 220)));
    p.move_to(140, 220).unwrap();
    p.click(Btn::Left, 1).unwrap();
    p.type_text("سلام \"dost\"\nline two").unwrap();
    p.chord(&["ctrl".into(), "v".into()]).unwrap();
    p.scroll(0, 2).unwrap();
    assert!(format!("{:#}", p.open("nothing here").unwrap_err()).contains("no app called"));
    p.open("youtube").unwrap();
    assert!(seadive::phone::news().unwrap()[0].contains("481516"));
    java.kill().unwrap();
    let _ = java.wait();
    assert!(p.capture().is_err());
    let got: Vec<String> = lines.collect();
    let got = got.join("\n");
    for w in [
        "\"x\":140",
        "سلام \\\"dost\\\"\\nline two",
        "\"paste\"",
        "\"y2\":20",
        "com.google.android.youtube",
        "connected true",
    ] {
        assert!(got.contains(w), "{w}\n{got}");
    }
    let _ = std::fs::remove_dir_all(&out);
}
