// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Whether a screen is being shared, for streamer mode (`mailcraft_ui_egui::streamer`): a
//! compositor that shares a screen through PipeWire (GNOME, KDE, wlroots' portal) gives the
//! stream a node of the class `Stream/Output/Video`. The nodes are listed with `pw-cli`, on a
//! thread of its own, twice a second; nothing is sent anywhere. PipeWire doesn't say which
//! monitor a stream shows, so the owner names it in Options.

use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

const NONE: u8 = 0;
const CASTING: u8 = 1;
/// `pw-cli` couldn't be run or answered with an error: counted as sharing, so that MailCraft
/// hides rather than shows.
const UNKNOWN: u8 = 2;

static STATE: AtomicU8 = AtomicU8::new(UNKNOWN);
static STARTED: std::sync::Once = std::sync::Once::new();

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
    STATE.load(Ordering::Relaxed) != NONE
}

fn watch(ctx: &egui::Context) {
    let mut warned = false;
    loop {
        let listing = std::process::Command::new("pw-cli").args(["ls", "Node"]).stdin(std::process::Stdio::null()).output();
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
        if STATE.swap(now, Ordering::Relaxed) != now {
            ctx.request_repaint();
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Whether `pw-cli ls Node`'s listing has a screen being shared.
pub fn lists_a_cast(listing: &str) -> bool {
    listing.lines().any(|line| line.trim() == "media.class = \"Stream/Output/Video\"")
}
