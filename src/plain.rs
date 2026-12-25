//! What a step does, in words anybody understands: "Opening Chrome" and not
//! `open "chrome"`. For the floating bar, the app and the videos.

use serde::Serialize;

use crate::command::{Btn, Cmd, Target};

/// A small picture and a few words, in English and Urdu.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct Plain {
    pub icon: &'static str,
    pub en: String,
    pub ur: String,
}

fn p(icon: &'static str, en: impl Into<String>, ur: impl Into<String>) -> Plain {
    Plain { icon, en: en.into(), ur: ur.into() }
}

/// Short and on one line, with the ends that say nothing cut off.
fn short(s: &str) -> String {
    let one = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut t: String = one.chars().take(38).collect();
    if one.chars().count() > 38 {
        t = t.trim_end().to_string() + "…";
    }
    t
}

fn site(url: &str) -> String {
    let u = url.split("://").last().unwrap_or(url).trim_start_matches("www.");
    short(u.split(['/', '?', '#']).next().unwrap_or(u))
}

fn file(path: &str) -> String {
    short(path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(path))
}

/// A step with the controls of the screen, and the field that is being typed into.
pub fn words(c: &Cmd, elements: &[crate::desk::Element], field: Option<&str>) -> Plain {
    let field = field.filter(|_| matches!(c, Cmd::Type { .. }));
    step(c, name_of(c, elements).or(field))
}

/// `name` is what the control under the click, or the field, is called, when it is known.
pub fn step(c: &Cmd, name: Option<&str>) -> Plain {
    let named = |l: &Option<String>| {
        l.as_deref().filter(|s| !s.trim().is_empty()).or(name.filter(|s| !s.trim().is_empty())).map(short)
    };
    // What goes into a password field is never shown.
    let field = match c {
        Cmd::Type { .. } => name,
        Cmd::BrowserType { target, .. } => Some(target.as_str()),
        _ => None,
    };
    if field.is_some_and(crate::safety::is_secret_field) {
        return p("lock", "Writing something hidden", "چھپی ہوئی چیز لکھ رہا ہوں");
    }
    match c {
        Cmd::Click { button: Btn::Right, label, .. } => match named(label) {
            Some(n) => p("menu", format!("Opening the menu of {n}"), format!("{n} کا مینو کھول رہا ہوں")),
            None => p("menu", "Opening a menu", "مینو کھول رہا ہوں"),
        },
        Cmd::Click { label, .. } => match named(label) {
            Some(n) => p("tap", format!("Pressing {n}"), format!("{n} دبا رہا ہوں")),
            None => p("tap", "Clicking", "کلک کر رہا ہوں"),
        },
        Cmd::Move { .. } => p("point", "Pointing", "نشاندہی کر رہا ہوں"),
        Cmd::Drag { .. } => p("drag", "Dragging", "کھینچ رہا ہوں"),
        Cmd::Type { text, .. } => {
            p("type", format!("Writing “{}”", short(text)), format!("“{}” لکھ رہا ہوں", short(text)))
        }
        Cmd::Press { chord } => p("key", format!("Pressing {}", short(chord)), format!("{} دبا رہا ہوں", short(chord))),
        Cmd::Scroll { .. } | Cmd::BrowserScroll { .. } => p("scroll", "Scrolling", "صفحہ سرکا رہا ہوں"),
        Cmd::Open { target } if target.contains("://") => {
            p("web", format!("Opening {}", site(target)), format!("{} کھول رہا ہوں", site(target)))
        }
        Cmd::Open { target } => p("app", format!("Opening {}", file(target)), format!("{} کھول رہا ہوں", file(target))),
        Cmd::Wait { .. } => p("wait", "Waiting a moment", "ذرا انتظار"),
        Cmd::Say { .. } | Cmd::Answer { .. } => p("say", "Telling you", "آپ کو بتا رہا ہوں"),
        Cmd::Done { .. } => p("done", "Finished", "مکمل"),
        Cmd::Ask { .. } => p("ask", "Asking you", "آپ سے پوچھ رہا ہوں"),
        Cmd::TypeSecret { label, .. } => p(
            "lock",
            format!("Filling in {} (hidden)", short(label)),
            format!("{} بھر رہا ہوں (چھپا ہوا)", short(label)),
        ),
        Cmd::TypeOtp { .. } => p("lock", "Filling in the code", "کوڈ بھر رہا ہوں"),
        Cmd::NewPassword { .. } => p("lock", "Making a strong password", "مضبوط پاس ورڈ بنا رہا ہوں"),
        Cmd::SaveTotp { .. } => p("lock", "Saving the authenticator key", "تصدیقی کنجی محفوظ کر رہا ہوں"),
        Cmd::ReadText { .. } => p("read", "Reading the screen", "اسکرین پڑھ رہا ہوں"),
        Cmd::ClipboardGet => p("copy", "Looking at what was copied", "کاپی کی ہوئی چیز دیکھ رہا ہوں"),
        Cmd::ClipboardSet { .. } => p("copy", "Copying", "کاپی کر رہا ہوں"),
        Cmd::Shell { .. } => p("run", "Running a command", "کمانڈ چلا رہا ہوں"),
        Cmd::WriteFile { path, .. } => {
            p("file", format!("Writing the file {}", file(path)), format!("فائل {} لکھ رہا ہوں", file(path)))
        }
        Cmd::ReadFile { path } => p("file", format!("Reading {}", file(path)), format!("{} پڑھ رہا ہوں", file(path))),
        Cmd::ListDir { path } => {
            p("folder", format!("Looking in {}", file(path)), format!("{} میں دیکھ رہا ہوں", file(path)))
        }
        Cmd::MakeDir { path } => {
            p("folder", format!("Making the folder {}", file(path)), format!("فولڈر {} بنا رہا ہوں", file(path)))
        }
        Cmd::Delete { path } => {
            p("bin", format!("Moving {} to the bin", file(path)), format!("{} کوڑے دان میں ڈال رہا ہوں", file(path)))
        }
        Cmd::MoveFile { from, .. } => {
            p("file", format!("Moving {}", file(from)), format!("{} منتقل کر رہا ہوں", file(from)))
        }
        Cmd::BrowserOpen { url } => p("web", format!("Opening {}", site(url)), format!("{} کھول رہا ہوں", site(url))),
        Cmd::BrowserRead { .. } => p("read", "Reading the page", "صفحہ پڑھ رہا ہوں"),
        Cmd::BrowserFind { text } => {
            p("find", format!("Looking for “{}”", short(text)), format!("“{}” ڈھونڈ رہا ہوں", short(text)))
        }
        Cmd::BrowserClick { target } if !target.starts_with(['#', '.', '[', 'e']) || target.contains(' ') => {
            p("tap", format!("Pressing {}", short(target)), format!("{} دبا رہا ہوں", short(target)))
        }
        Cmd::BrowserClick { .. } => p("tap", "Pressing a button on the page", "صفحے پر بٹن دبا رہا ہوں"),
        Cmd::BrowserType { text, .. } => {
            p("type", format!("Writing “{}”", short(text)), format!("“{}” لکھ رہا ہوں", short(text)))
        }
        Cmd::BrowserBack => p("back", "Going back", "واپس جا رہا ہوں"),
        Cmd::BrowserSelect { option, .. } => {
            p("tap", format!("Choosing {}", short(option)), format!("{} چن رہا ہوں", short(option)))
        }
        Cmd::BrowserUpload { path, .. } => {
            p("up", format!("Adding the file {}", file(path)), format!("فائل {} لگا رہا ہوں", file(path)))
        }
        Cmd::Windows => p("app", "Looking at the open windows", "کھلی ونڈوز دیکھ رہا ہوں"),
        Cmd::Window { action, title } => {
            use crate::command::WinAction::*;
            let t = short(title);
            match action {
                Focus => p("app", format!("Going to {t}"), format!("{t} پر جا رہا ہوں")),
                Maximize => p("app", format!("Making {t} bigger"), format!("{t} بڑا کر رہا ہوں")),
                Minimize => p("app", format!("Putting {t} away"), format!("{t} ہٹا رہا ہوں")),
                Restore => p("app", format!("Bringing back {t}"), format!("{t} واپس لا رہا ہوں")),
                Close => p("app", format!("Closing {t}"), format!("{t} بند کر رہا ہوں")),
            }
        }
        _ => p("dot", "Working", "کام جاری ہے"),
    }
}

/// The name of the control a click goes to.
pub fn name_of<'a>(c: &Cmd, elements: &'a [crate::desk::Element]) -> Option<&'a str> {
    let Cmd::Click { target: Target::Element { id }, .. } = c else { return None };
    elements.iter().find(|e| e.id == *id).map(|e| e.name.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_in_plain_words() {
        let say = |l: &str| step(&crate::command::parse_line(l).unwrap().unwrap(), Some("Search")).en;
        assert_eq!(say("click #1"), "Pressing Search");
        assert_eq!(say("open \"https://www.github.com/x/y\""), "Opening github.com");
        assert_eq!(say("browser_open https://daraz.pk/a?b"), "Opening daraz.pk");
        assert_eq!(say("write_file \"C:/a/notes.txt\" \"x\""), "Writing the file notes.txt");
        assert!(say("type \"a very long text that goes on and on and on and on for ever\"").ends_with("…”"));
        // Nothing secret and no shell command is shown.
        assert!(!say("run \"echo hunter2\"").contains("hunter2"));
    }

    #[test]
    fn passwords_are_not_shown() {
        let t = Cmd::Type { text: "hunter2".into(), enter: false };
        assert!(!words(&t, &[], Some("Password")).en.contains("hunter2"));
        assert!(words(&t, &[], Some("Search")).en.contains("hunter2"));
        let t = Cmd::BrowserType { target: "Your PIN".into(), text: "1234".into(), enter: false };
        assert!(!words(&t, &[], None).en.contains("1234"));
    }
}
