// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Whether a screen is being shared, for streamer mode (`mailcraft_ui_egui::streamer`): a
//! compositor that shares a screen through PipeWire gives the stream a node: of the class
//! `Stream/Output/Video` (GNOME, KDE), or `Video/Source` named `xdpw-stream-…` or
//! `xdph-streaming-…` (the wlroots and Hyprland portals; a camera is a `Video/Source` too, named
//! otherwise). The nodes are listed with `pw-cli`, on a thread of its own, twice a second while
//! streamer mode is on; nothing is sent anywhere. PipeWire doesn't say which monitor a stream
//! shows, so the owner names it in Options.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

pub const NONE: u8 = 0;
pub const CASTING: u8 = 1;
/// `pw-cli` couldn't be run or answered with an error: counted as sharing, so that MailCraft
/// hides rather than shows.
const UNKNOWN: u8 = 2;

/// The watch's last answer, under one lock: read with its time, and one asked before streamer mode
/// went Off can't land after the Off forgot the last.
pub struct Answer {
    pub state: u8,
    /// When `pw-cli` was asked for it, in ms since [`SINCE`].
    pub at: u64,
    /// How many times streamer mode has gone Off.
    pub offs: u64,
}

impl Answer {
    pub const fn new() -> Answer {
        Answer { state: UNKNOWN, at: 0, offs: 0 }
    }

    /// Streamer mode went Off: the answer is forgotten, and one being asked now will be dropped.
    pub fn forget(&mut self) {
        self.state = UNKNOWN;
        self.offs += 1;
    }

    /// Takes the answer `state` that `pw-cli` was asked for at `at` and gave at `given`, when there
    /// had been `offs` Offs: `None` if there has been one since (it's dropped: a share may have
    /// started after it was asked), else whether to draw at once (a changed answer, or one given
    /// after the last went stale, which hid, however soon after the last it was asked).
    pub fn take(&mut self, offs: u64, state: u8, at: u64, given: u64) -> Option<bool> {
        if self.offs != offs {
            return None;
        }
        let redraw = self.state != state || given.saturating_sub(self.at) > FRESH_MS;
        (self.state, self.at) = (state, at);
        Some(redraw)
    }
}

static ANSWER: Mutex<Answer> = Mutex::new(Answer::new());
static SINCE: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
static STARTED: std::sync::Once = std::sync::Once::new();
/// Streamer mode is on ([`casting`] was asked, [`off`] not since): the watch runs `pw-cli` only
/// while it is, whether or not the window draws frames (a grey one asks for none).
static ON: AtomicBool = AtomicBool::new(false);
/// `pw-cli` has answered once ([`works`]), so streamer mode can tell a shared screen.
static WORKS: AtomicBool = AtomicBool::new(false);
/// A [`works`] probe is under way.
static PROBING: AtomicBool = AtomicBool::new(false);
/// When [`works`] last asked `pw-cli`, in ms since [`SINCE`] plus one (0: never).
static PROBED_AT: AtomicU64 = AtomicU64::new(0);
/// How often [`works`] asks again while `pw-cli` hasn't answered: PipeWire can start after
/// MailCraft at login.
const PROBE_AGAIN_MS: u64 = 5000;
/// How long "no screen is shared" holds, from when `pw-cli` was asked: one that hangs or is slow
/// as sharing starts never says otherwise, so an answer older than this hides as an unknown one
/// does. (It is asked twice a second.)
pub const FRESH_MS: u64 = 2000;

fn answer() -> MutexGuard<'static, Answer> {
    ANSWER.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now_ms() -> u64 {
    u64::try_from(SINCE.get_or_init(Instant::now).elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Whether MailCraft may show mail by the watch's answer `state`, given `age_ms` ago.
pub fn shows_mail(state: u8, age_ms: u64) -> bool {
    state == NONE && age_ms <= FRESH_MS
}

/// Whether a screen is being shared (or that can't be told). Starts the watch on the first ask,
/// so a window whose owner never turns streamer mode on runs nothing.
pub fn casting(ctx: &egui::Context) -> bool {
    STARTED.call_once(|| {
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new().name("screen cast".into()).spawn(move || watch(&ctx));
        if let Err(e) = spawned {
            log::warn!("couldn't start watching for a shared screen: {e}");
        }
    });
    ON.store(true, Ordering::Relaxed);
    // The time read under the answer's lock, as `watch` reads it: an answer taken meanwhile knows
    // whether this frame hid.
    let (state, age) = {
        let last = answer();
        (last.state, now_ms().saturating_sub(last.at))
    };
    if !shows_mail(state, age) {
        return true;
    }
    // A frame when the answer goes stale, in case no fresh one comes to ask for it.
    ctx.request_repaint_after(Duration::from_millis(FRESH_MS - age + 1));
    false
}

/// Streamer mode went Off: the watch stops asking `pw-cli`, and its last answer is forgotten, so
/// that turning it on again hides until a new one comes (a share may have started meanwhile).
pub fn off() {
    if ON.swap(false, Ordering::Relaxed) {
        answer().forget();
    }
}

/// Whether `pw-cli` has answered once, so that streamer mode can be offered: where it can't run
/// (not installed, no PipeWire) the option would only ever hide. Asks it on a thread, again every
/// [`PROBE_AGAIN_MS`] until it answers, and asks for a frame when it does.
pub fn works(ctx: &egui::Context) -> bool {
    if WORKS.load(Ordering::Relaxed) {
        return true;
    }
    let now = now_ms();
    let last = PROBED_AT.load(Ordering::Relaxed);
    if (last == 0 || now.saturating_sub(last - 1) >= PROBE_AGAIN_MS) && !PROBING.swap(true, Ordering::Relaxed) {
        PROBED_AT.store(now + 1, Ordering::Relaxed);
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new().name("screen cast probe".into()).spawn(move || {
            if list_nodes().is_ok_and(|out| out.status.success()) {
                WORKS.store(true, Ordering::Relaxed);
                ctx.request_repaint();
            }
            PROBING.store(false, Ordering::Relaxed);
        });
        if let Err(e) = spawned {
            PROBING.store(false, Ordering::Relaxed);
            log::warn!("couldn't ask pw-cli whether it runs: {e}");
        }
    }
    false
}

fn list_nodes() -> std::io::Result<std::process::Output> {
    std::process::Command::new("pw-cli").args(["ls", "Node"]).stdin(std::process::Stdio::null()).output()
}

fn watch(ctx: &egui::Context) {
    let mut warned = false;
    loop {
        // Before `ON`: an Off after this drops the answer (`Answer::take`).
        let offs = answer().offs;
        // Streamer mode is Off: no pw-cli until it is on again.
        if !ON.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(500));
            continue;
        }
        // As old as its question: a slow answer is trusted no longer (`FRESH_MS`).
        let asked = now_ms();
        let listing = list_nodes();
        let now = match listing {
            Ok(out) if out.status.success() => {
                if lists_a_cast(&String::from_utf8_lossy(&out.stdout)) {
                    CASTING
                } else {
                    NONE
                }
            }
            failed => {
                if !std::mem::replace(&mut warned, true) {
                    log::warn!("streamer mode can't tell whether a screen is shared (pw-cli: {:?}), so it hides", failed.map(|o| o.status));
                }
                UNKNOWN
            }
        };
        // Given now, read under the lock (`answer()` comes first), as `casting` reads the time: a
        // frame that hid as the last answer went stale gets one with this answer.
        let Some(redraw) = answer().take(offs, now, asked, now_ms()) else {
            // Turned Off while pw-cli ran: asked again as soon as streamer mode is back on.
            continue;
        };
        if redraw {
            ctx.request_repaint();
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Whether `pw-cli ls Node`'s listing has a screen being shared. Each node starts with a line
/// `id N, type …` and lists its properties after it.
pub fn lists_a_cast(listing: &str) -> bool {
    let mut nodes: Vec<(Option<&str>, Option<&str>)> = Vec::new();
    for line in listing.lines().map(str::trim) {
        if line.starts_with("id ") {
            nodes.push((None, None));
        } else if let Some((key, value)) = line.split_once(" = ") {
            let value = value.trim_matches('"');
            match (key, nodes.last_mut()) {
                ("media.class", Some(node)) => node.0 = Some(value),
                ("node.name", Some(node)) => node.1 = Some(value),
                _ => {}
            }
        }
    }
    nodes.iter().any(|&(class, name)| match class {
        Some("Stream/Output/Video") => true,
        Some("Video/Source") => name.is_some_and(|n| n.starts_with("xdpw-stream-") || n.starts_with("xdph-streaming-")),
        _ => false,
    })
}
