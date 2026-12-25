//! The person always wins: Escape twice within a second stops everything, and
//! moving the mouse or typing while the agent acts pauses it. A polling thread
//! reads the real input state and ignores events the agent sent itself.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::desk::InjectState;
use crate::now_ms;

/// Our own input counts as ours for this long after we send it.
const INJECT_GRACE_MS: u64 = 250;
/// Pointer drift smaller than this is not a takeover.
const DEADBAND_PX: i32 = 14;

#[derive(Default)]
pub struct Guard {
    stop: AtomicBool,
    takeover: AtomicBool,
    /// Set while a task runs; the guard only watches for takeover then.
    active: AtomicBool,
    /// Set while a confirmation dialog is open: the person needs the mouse.
    suspended: AtomicU32,
    /// Counts stops, so tasks still waiting in the queue know they were stopped too.
    pub stops: AtomicU64,
    pub available: AtomicBool,
    /// When the person last moved the mouse or pressed a key (not counting our input).
    pub last_user_ms: AtomicU64,
    /// Set for a task that runs next to the one on your screen. Its own stop ends
    /// only it; a stop of the parent ends it too. Your mouse does not pause it.
    parent: Option<Arc<Guard>>,
    parent_stops: AtomicU64,
}

tokio::task_local! {
    /// The guard of the task that is running, so an open question closes when only that task is stopped.
    pub static CURRENT: Arc<Guard>;
}

pub enum Interrupt {
    Stop,
    Takeover,
}

impl Guard {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn child(parent: Arc<Self>) -> Arc<Self> {
        let n = AtomicU64::new(parent.stops.load(Ordering::SeqCst));
        Arc::new(Self { parent: Some(parent), parent_stops: n, ..Self::default() })
    }

    /// Ends the running task and leaves the others alone.
    pub fn halt(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    pub fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
            || self
                .parent
                .as_ref()
                .is_some_and(|p| p.stops.load(Ordering::SeqCst) != self.parent_stops.load(Ordering::SeqCst))
    }

    /// Starts the polling thread. Without a display it stays unavailable and
    /// stopping works only through `stop` commands, the API or Ctrl+C.
    pub fn watch(self: &Arc<Self>, inject: Arc<InjectState>) {
        let g = self.clone();
        let _ = std::thread::Builder::new().name("seadive-guard".into()).spawn(move || g.run(inject));
    }

    fn run(&self, inject: Arc<InjectState>) {
        use device_query::{DeviceQuery, DeviceState, Keycode};
        #[cfg(target_os = "linux")]
        if crate::desk::native::wayland::is_session() {
            tracing::warn!("Wayland hides the keyboard from programs, so Esc twice cannot stop a task; bind a key to `seadive stop`");
            return;
        }
        let Some(state) = DeviceState::checked_new() else {
            tracing::warn!("input guard unavailable: no input device access");
            return;
        };
        self.available.store(true, Ordering::SeqCst);
        let mut prev_keys: Vec<Keycode> = Vec::new();
        let mut last_esc: u64 = 0;
        let mut last_pos = crate::desk::pixels(state.get_mouse().coords);
        loop {
            // Quick while a task moves the mouse; otherwise only double Escape has to be noticed.
            let quick = self.active.load(Ordering::SeqCst) || self.suspended.load(Ordering::SeqCst) > 0;
            std::thread::sleep(Duration::from_millis(if quick { 12 } else { 30 }));
            let keys = state.get_keys();
            let mouse = state.get_mouse();
            let at = crate::desk::pixels(mouse.coords);
            let now = now_ms();
            let ours = now.saturating_sub(inject.last_inject_ms.load(Ordering::SeqCst)) < INJECT_GRACE_MS;
            let newly: Vec<&Keycode> = keys.iter().filter(|k| !prev_keys.contains(k)).collect();
            if !ours && (!newly.is_empty() || at != last_pos) {
                self.last_user_ms.store(now, Ordering::SeqCst);
            }
            if !ours && self.suspended.load(Ordering::SeqCst) == 0 {
                for k in &newly {
                    if **k == Keycode::Escape {
                        if now.saturating_sub(last_esc) < 1000 {
                            self.request_stop();
                            tracing::warn!("double Escape: stopping");
                            last_esc = 0;
                        } else {
                            last_esc = now;
                        }
                    } else if self.active.load(Ordering::SeqCst) {
                        self.takeover.store(true, Ordering::SeqCst);
                    }
                }
                if self.active.load(Ordering::SeqCst) && at != last_pos {
                    let ex = inject.expect_x.load(Ordering::SeqCst);
                    let ey = inject.expect_y.load(Ordering::SeqCst);
                    let (x, y) = at;
                    if (x - ex).abs() > DEADBAND_PX || (y - ey).abs() > DEADBAND_PX {
                        self.takeover.store(true, Ordering::SeqCst);
                    }
                }
                if self.active.load(Ordering::SeqCst) && mouse.button_pressed.iter().skip(1).any(|b| *b) {
                    self.takeover.store(true, Ordering::SeqCst);
                }
            }
            if ours || self.suspended.load(Ordering::SeqCst) > 0 {
                // Our own moves, or the person answering a dialog, set the new rest point.
                inject.expect_x.store(at.0, Ordering::SeqCst);
                inject.expect_y.store(at.1, Ordering::SeqCst);
            }
            last_pos = at;
            prev_keys = keys;
        }
    }

    pub fn begin_task(&self) {
        self.stop.store(false, Ordering::SeqCst);
        self.takeover.store(false, Ordering::SeqCst);
        self.active.store(true, Ordering::SeqCst);
        if let Some(p) = &self.parent {
            self.parent_stops.store(p.stops.load(Ordering::SeqCst), Ordering::SeqCst);
        }
    }

    pub fn end_task(&self) {
        self.active.store(false, Ordering::SeqCst);
    }

    pub fn request_stop(&self) {
        self.stops.fetch_add(1, Ordering::SeqCst);
        self.stop.store(true, Ordering::SeqCst);
    }

    /// `seadive stop` writes this file; every running SeaDive watches it, so one
    /// command (or a key bound to it) stops tasks in any of them.
    pub fn watch_file(self: &Arc<Self>, path: std::path::PathBuf) {
        let g = Arc::downgrade(self);
        let stamp = move || std::fs::read_to_string(&path).unwrap_or_default();
        let mut seen = stamp();
        let _ = std::thread::Builder::new().name("seadive-stop".into()).spawn(move || loop {
            std::thread::sleep(Duration::from_millis(150));
            let Some(g) = g.upgrade() else { return };
            let now = stamp();
            if !now.is_empty() && now != seen {
                g.request_stop();
                seen = now;
            }
        });
    }

    pub fn stop_file() -> std::path::PathBuf {
        crate::config::Config::data_dir().join("stop")
    }

    /// Tells every running SeaDive on this computer to stop.
    pub fn stop_all() -> std::io::Result<()> {
        let f = Self::stop_file();
        if let Some(d) = f.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = f.with_extension("new");
        std::fs::write(&tmp, format!("{}-{}", now_ms(), std::process::id()))?;
        std::fs::rename(tmp, f)
    }

    /// Checked before every action.
    pub fn check(&self) -> Option<Interrupt> {
        if self.is_stopped() {
            Some(Interrupt::Stop)
        } else if self.takeover.load(Ordering::SeqCst) {
            Some(Interrupt::Takeover)
        } else {
            None
        }
    }

    /// Milliseconds since the person last used the mouse or keyboard.
    pub fn user_idle_ms(&self) -> u64 {
        crate::now_ms().saturating_sub(self.last_user_ms.load(Ordering::SeqCst))
    }

    pub fn clear_takeover(&self) {
        self.takeover.store(false, Ordering::SeqCst);
    }

    /// Pauses takeover detection while the person answers a dialog.
    pub fn suspend(self: &Arc<Self>) -> SuspendGuard {
        self.suspended.fetch_add(1, Ordering::SeqCst);
        let parent = self.parent.as_ref().map(|p| Box::new(p.suspend()));
        SuspendGuard(self.clone(), parent)
    }
}

pub struct SuspendGuard(Arc<Guard>, #[allow(dead_code)] Option<Box<SuspendGuard>>);

impl Drop for SuspendGuard {
    fn drop(&mut self) {
        // Give the pointer a moment to come to rest before watching again.
        std::thread::sleep(Duration::from_millis(60));
        self.0.takeover.store(false, Ordering::SeqCst);
        self.0.suspended.fetch_sub(1, Ordering::SeqCst);
    }
}
