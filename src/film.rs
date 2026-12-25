//! The last jobs as little films: what SeaDive saw at each step and what it did
//! there. They stay in memory and are gone when SeaDive closes, unless you save one.

use std::collections::VecDeque;
use std::sync::Mutex;

use serde::Serialize;

use crate::plain::Plain;

/// How many jobs are kept, and how many pictures of each.
const FILMS: usize = 3;
const FRAMES: usize = 40;

#[derive(Serialize)]
pub struct Did {
    #[serde(flatten)]
    pub plain: Plain,
    /// Where on the picture, as shares of its size.
    pub at: Option<(f32, f32)>,
    pub ok: bool,
}

struct Frame {
    jpeg: Vec<u8>,
    did: Vec<Did>,
}

struct Film {
    id: String,
    task: String,
    frames: Vec<Frame>,
}

static ALL: Mutex<VecDeque<Film>> = Mutex::new(VecDeque::new());

fn with<T>(id: &str, f: impl FnOnce(&mut Film) -> T) -> Option<T> {
    ALL.lock().unwrap().iter_mut().find(|x| x.id == id).map(f)
}

pub fn start(id: &str, task: &str) {
    let mut a = ALL.lock().unwrap();
    a.push_back(Film { id: id.into(), task: task.into(), frames: vec![] });
    while a.len() > FILMS {
        a.pop_front();
    }
}

pub fn look(id: &str, jpeg: &[u8]) {
    with(id, |f| {
        // A step in which nothing was done needs no picture of its own.
        if f.frames.last().is_some_and(|l| l.did.is_empty()) {
            f.frames.pop();
        }
        if f.frames.len() < FRAMES {
            f.frames.push(Frame { jpeg: jpeg.into(), did: vec![] });
        }
    });
}

pub fn did(id: &str, plain: Plain, at: Option<(f32, f32)>, ok: bool) {
    with(id, |f| {
        if let Some(l) = f.frames.last_mut().filter(|l| l.did.len() < 12) {
            l.did.push(Did { plain, at, ok });
        }
    });
}

/// How many pictures there are of a job.
pub fn len(id: &str) -> usize {
    with(id, |f| f.frames.len()).unwrap_or(0)
}

/// The film without its pictures.
pub fn index(id: &str) -> Option<serde_json::Value> {
    with(id, |f| {
        let l: Vec<_> = f.frames.iter().map(|x| serde_json::json!({"did": x.did})).collect();
        serde_json::json!({"task": f.task, "frames": l})
    })
}

pub fn picture(id: &str, n: usize) -> Option<Vec<u8>> {
    with(id, |f| f.frames.get(n).map(|x| x.jpeg.clone())).flatten()
}

#[test]
fn only_the_last_ones_are_kept() {
    for i in 0..5 {
        start(&format!("film{i}"), "x");
    }
    assert_eq!((len("film1"), index("film1").is_none()), (0, true));
    look("film4", &[1]);
    look("film4", &[2]);
    did("film4", Plain::default(), Some((0.5, 0.5)), true);
    look("film4", &[3]);
    assert_eq!((len("film4"), picture("film4", 0), picture("film4", 9)), (2, Some(vec![2]), None));
}
