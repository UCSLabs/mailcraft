// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Whether a screen is being shared, for streamer mode (`mailcraft_ui_egui::streamer`): a
//! compositor that shares a screen through PipeWire gives the stream a node: of the class
//! `Stream/Output/Video` (GNOME, KDE), or `Video/Source` named `xdpw-stream-…` or
//! `xdph-streaming-…` (the wlroots and Hyprland portals; a camera is a `Video/Source` too, named
//! otherwise). The nodes are listed with `pw-cli`, on a thread of its own, twice a second while
//! streamer mode is on; nothing is sent anywhere. PipeWire doesn't say which monitor a stream
//! shows, so the owner names it in Options.

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::time::{Duration, Instant};

pub const NONE: u8 = 0;
pub const CASTING: u8 = 1;
/// `pw-cli` couldn't be run or answered with an error: counted as sharing, so that MailCraft
/// hides rather than shows.
const UNKNOWN: u8 = 2;

static STATE: AtomicU8 = AtomicU8::new(UNKNOWN);
/// When `pw-cli` last answered, in ms since [`SINCE`].
static ANSWERED: AtomicU64 = AtomicU64::new(0);
static SINCE: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
static STARTED: std::sync::Once = std::sync::Once::new();
/// When [`casting`] was last asked, in ms since [`SINCE`]: the watch runs `pw-cli` only while it is.
static ASKED: AtomicU64 = AtomicU64::new(0);
/// `pw-cli` has answered once ([`works`]), so streamer mode can tell a shared screen.
static WORKS: AtomicBool = AtomicBool::new(false);
static PROBED: std::sync::Once = std::sync::Once::new();
/// How long "no screen is shared" holds: a `pw-cli` that hangs as sharing starts never says
/// otherwise, so an answer older than this hides as an unknown one does. (It answers twice a second.)
pub const FRESH_MS: u64 = 2000;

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
    let now = now_ms();
    ASKED.store(now, Ordering::Relaxed);
    let age = now.saturating_sub(ANSWERED.load(Ordering::Relaxed));
    if !shows_mail(STATE.load(Ordering::Relaxed), age) {
        return true;
    }
    // A frame when the answer goes stale, in case no fresh one comes to ask for it.
    ctx.request_repaint_after(Duration::from_millis(FRESH_MS - age + 1));
    false
}

/// Whether `pw-cli` has answered once, so that streamer mode can be offered: where it can't run
/// (not installed, no PipeWire) the option would only ever hide. Asks it once, on a thread.
pub fn works() -> bool {
    PROBED.call_once(|| {
        let spawned = std::thread::Builder::new().name("screen cast probe".into()).spawn(|| {
            if list_nodes().is_ok_and(|out| out.status.success()) {
                WORKS.store(true, Ordering::Relaxed);
            }
        });
        if let Err(e) = spawned {
            log::warn!("couldn't ask pw-cli whether it runs: {e}");
        }
    });
    WORKS.load(Ordering::Relaxed)
}

fn list_nodes() -> std::io::Result<std::process::Output> {
    std::process::Command::new("pw-cli").args(["ls", "Node"]).stdin(std::process::Stdio::null()).output()
}

fn watch(ctx: &egui::Context) {
    let mut warned = false;
    loop {
        // Streamer mode went Off (nobody asked for a second): no pw-cli until it is on again.
        if now_ms().saturating_sub(ASKED.load(Ordering::Relaxed)) > 1000 {
            std::thread::sleep(Duration::from_millis(500));
            continue;
        }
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
        ANSWERED.store(now_ms(), Ordering::Relaxed);
        if STATE.swap(now, Ordering::Relaxed) != now {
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
