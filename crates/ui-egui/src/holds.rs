// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What held the window: a line in the log when one thing its own thread did took longer than
//! [`LONG`], for the window neither draws nor answers meanwhile. The line names the kind of thing
//! (a command's id, "drawing", "taking in a synchronisation"), never what it was about: no name,
//! no subject, no word searched for.

use std::time::Duration;

use mailcraft_engine::time::Stopwatch;

use crate::MailApp;

/// Longer than this, one thing held the window.
pub(crate) const LONG: Duration = Duration::from_secs(1);

/// A line is written at most this often; what is left out is counted in the next one.
const EVERY: Duration = Duration::from_secs(10);

/// What a command that isn't one of MailCraft's is called: its text is whoever asked's own.
const UNKNOWN: &str = "an unknown command";

#[derive(Default)]
pub(crate) struct Holds {
    /// What the things run inside the one under way have taken: told of by themselves.
    inside: Duration,
    /// Since the last line was written.
    told: Option<Stopwatch>,
    /// Held since, and not written.
    left_out: u32,
}

impl Holds {
    /// The line for `what`, which took `took` by itself, when one is due.
    pub(crate) fn line(&mut self, what: &str, took: Duration) -> Option<String> {
        if took <= LONG {
            return None;
        }
        if self.told.as_ref().is_some_and(|told| told.so_far() < EVERY) {
            self.left_out = self.left_out.saturating_add(1);
            return None;
        }
        self.told = Some(Stopwatch::start());
        let more = match std::mem::take(&mut self.left_out) {
            0 => String::new(),
            n => format!(" ({n} more since the last such line)"),
        };
        Some(format!("the window stood still for {:.1} s: {what}{more}", took.as_secs_f64()))
    }

    /// As when the last line was written long ago.
    #[cfg(test)]
    pub(crate) fn forget_when(&mut self) {
        self.told = None;
    }

    #[cfg(test)]
    pub(crate) fn inside(&self) -> Duration {
        self.inside
    }
}

impl MailApp {
    /// Do `f` on the window's thread, noting in the log when it held the window. What it does
    /// inside another such thing is told of by itself, and not as the other's time too.
    pub(crate) fn held<R>(&mut self, what: &'static str, f: impl FnOnce(&mut Self) -> R) -> R {
        let clock = Stopwatch::start();
        let outer = std::mem::take(&mut self.holds.inside);
        let out = f(self);
        let took = clock.so_far();
        let own = took.saturating_sub(self.holds.inside);
        self.holds.inside = outer.saturating_add(took);
        if let Some(line) = self.holds.line(what, own) {
            log::warn!("{line}");
        }
        out
    }

    /// What command `id` is called in the log: its id, when it is one of MailCraft's.
    pub(crate) fn command_name(&self, id: &str) -> &'static str {
        let ours = || crate::UI_COMMANDS.iter().find(|c| c.0 == id).map(|c| c.0);
        self.session.registry.get(id).map(|c| c.id).or_else(ours).unwrap_or(UNKNOWN)
    }
}
