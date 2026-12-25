//! What the SeaDive icon starts: the app without a black window. It only opens
//! `seadive app`, which sits next to it, and says so when that does not work.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::process::{Command, Stdio};

fn main() {
    let exe = std::env::current_exe().unwrap_or_default();
    let main = exe.with_file_name(if cfg!(windows) { "seadive.exe" } else { "seadive" });
    let mut c = Command::new(&main);
    c.arg("app").args(std::env::args().skip(1)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    let why = match c.spawn() {
        Err(e) => format!("{}: {e}", main.display()),
        Ok(mut child) => {
            // It keeps running; only an end with an error needs words.
            let mut last = std::collections::VecDeque::new();
            if let Some(err) = child.stderr.take() {
                use std::io::BufRead;
                for l in std::io::BufReader::new(err).lines().map_while(Result::ok) {
                    last.push_back(l);
                    if last.len() > 8 {
                        last.pop_front();
                    }
                }
            }
            match child.wait() {
                Ok(s) if s.success() => return,
                _ => last.into_iter().collect::<Vec<_>>().join("\n"),
            }
        }
    };
    tell(&format!("SeaDive did not start.\n\n{why}"));
    std::process::exit(1);
}

#[cfg(windows)]
fn tell(text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONWARNING};
    let w = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    unsafe { MessageBoxW(std::ptr::null_mut(), w(text).as_ptr(), w("SeaDive").as_ptr(), MB_ICONWARNING) };
}

#[cfg(not(windows))]
fn tell(text: &str) {
    eprintln!("{text}");
}
