// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Letting go of memory while the main window is out of sight ([`window_out_of_sight`]):
//! minimised, wholly covered as the system says, or hidden by the program
//! ([`MailApp::window_hidden`]), never because it only lacks the keyboard. Once it has been out of
//! sight for [`AFTER`] seconds, what is kept only to show things quickly again goes: the bodies
//! laid out, the pictures' textures and bytes, the pictures from the web, senders' pictures, the
//! faces read for messages, the content read from disk, the bodies and attachments brought
//! into messages, from their Undo steps too ([`mailcraft_engine::Session::let_go_of_content`]),
//! except those of messages open in a window of their own or being written, and the in-memory
//! mailbox word index ([`mailcraft_engine::Session::let_go_of_words`]). Everything is read again
//! from disk when it is next shown or searched.
//!
//! Nothing goes while a Send/Receive, a download of messages, a save, an import or a sending is
//! under way: it is tried again a while later. Pictures and faces on their way are not waited
//! for, and what they bring is not kept. While the window is out
//! of sight the toolkit runs its logic and not its frames, so this runs there
//! ([`MailApp::logic`]) and asks for the logic to run again when the time is up. A texture let go
//! of leaves the graphics card at the next frame painted.
//!
//! With the window in sight only the word index goes, once nothing was searched for
//! [`UNSEARCHED`] seconds ([`unsearched`]).
//!
//! `MAILCRAFT_FLUSH_AFTER_SECS` sets another wait, in seconds (for measuring,
//! `docs/control-protocol.md`).

use std::collections::HashSet;

use mailcraft_model::Id;

use crate::MailApp;

/// Seconds the main window is out of sight before memory is let go of.
pub const AFTER: f64 = 180.0;

/// Seconds without a search after which the word index goes, the window in sight.
pub const UNSEARCHED: f64 = 120.0;

/// Messages let go of in one run of the logic: the rest in the next runs.
const SLICE: usize = 256;

/// How long a wait is before trying again while something is at work, in seconds.
const BUSY_AGAIN: f64 = 30.0;

/// Where letting go of memory is.
#[derive(Default)]
pub struct OutOfSight {
    /// When the window was first seen out of sight, in milliseconds ([`crate::now_ms`]: the
    /// toolkit's clock stands still while only the logic runs).
    since: Option<f64>,
    /// The caches were let go of, and the bodies are let go of from the message after this one.
    bodies_from: Option<Id>,
    caches: bool,
    /// All bodies have been let go of and the content cache has been cleared.
    bodies_done: bool,
    /// Everything was let go of since the window went out of sight.
    done: bool,
    /// When a search was last in the box, or something was at work, the window in sight.
    searched: Option<f64>,
    /// [`mailcraft_engine::Session::searches`] at the last look.
    searches: u64,
    /// The search box had the keyboard at the last frame ([`search_box`]).
    in_box: bool,
}

impl OutOfSight {
    /// Whether everything was let go of since the window went out of sight.
    pub fn done(&self) -> bool {
        self.done
    }

    /// When a search was last in the box, as the wait goes from.
    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(crate) fn waits_from(&self) -> Option<f64> {
        self.searched
    }
}

/// The wait: [`AFTER`], or `MAILCRAFT_FLUSH_AFTER_SECS` where that is a number of seconds.
fn after() -> f64 {
    static AFTER_SET: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    *AFTER_SET.get_or_init(|| wait_from(std::env::var("MAILCRAFT_FLUSH_AFTER_SECS").ok().as_deref()))
}

/// The wait `set` asks for: a number of seconds, at most a day; [`AFTER`] otherwise.
pub(crate) fn wait_from(set: Option<&str>) -> f64 {
    set.and_then(|s| s.trim().parse::<f64>().ok()).filter(|s| s.is_finite() && *s >= 0.0).map_or(AFTER, |s| s.min(86_400.0))
}

/// Whether the main window is out of sight: minimised, covered whole as the system says, or
/// hidden by the program (`hidden`). Not when it only lacks the keyboard.
pub fn window_out_of_sight(ctx: &egui::Context, hidden: bool) -> bool {
    hidden || ctx.input(|i| i.raw.viewports.get(&egui::ViewportId::ROOT).is_some_and(|v| v.minimized == Some(true) || v.occluded == Some(true)))
}

/// Whether the main window is in front, with the keyboard, as the toolkit said last. For the logic,
/// which runs without a pass while the window is out of sight: egui's own `focused` is then still
/// the last pass's, so a window minimised while it was in front would seem to be there for good
/// (#3456).
pub fn window_in_front(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.raw.focused)
}

/// What is at work with what would be let go of, if anything: then nothing goes yet.
fn busy(app: &MailApp) -> Option<&'static str> {
    let at_work = [
        (app.job_busy() != mailcraft_engine::sync_driver::Busy::default(), "a job"),
        (app.syncing(), "Send/Receive"),
        (app.fetching.busy(), "a download of messages"),
        (app.save_progress.is_some(), "a save"),
        (app.session.importing(), "an import"),
        (app.send_gate.is_some(), "a sending"),
    ];
    at_work.into_iter().find(|(busy, _)| *busy).map(|(_, what)| what)
}

/// The messages whose content stays in memory: those open in a window of their own, and those
/// the messages being written come from or are kept as.
fn kept(app: &MailApp) -> HashSet<Id> {
    let mut keep: HashSet<Id> = app.windows.messages().into_iter().collect();
    for c in app.session.compose.iter().chain(&app.session.composing) {
        keep.extend(c.source);
        keep.extend(c.draft);
        keep.extend(c.also.iter().copied());
    }
    keep
}

/// At each run of the logic: once the main window has been out of sight for [`after`] seconds,
/// let go of what is kept only to show things quickly again, a slice at a time. Coming back into
/// sight starts the wait again.
pub fn tick(app: &mut MailApp, ctx: &egui::Context) {
    if !window_out_of_sight(ctx, app.window_hidden) {
        // Back in sight, a search left in the box is worked out from the index again; without one
        // the index stays away until something is searched for.
        if app.out_of_sight.since.is_some() && !app.session.view.search.trim().is_empty() {
            app.session.wake_words();
        }
        let OutOfSight { searched, searches, in_box, .. } = std::mem::take(&mut app.out_of_sight);
        app.out_of_sight = OutOfSight { searched, searches, in_box, ..OutOfSight::default() };
        unsearched(app, ctx, crate::now_ms());
        return;
    }
    let now = crate::now_ms();
    tick_at(app, ctx, now, after());
}

/// Once a frame with the search box shown: when it is given the keyboard, the word index left on disk
/// is read back, so that it is there once something was typed.
pub(crate) fn search_box(app: &mut MailApp, focused: bool) {
    if focused && !app.out_of_sight.in_box {
        app.session.wake_words();
        app.out_of_sight.searched = None;
    }
    app.out_of_sight.in_box = focused;
}

/// The window in sight, at the time `now`: the word index goes once nothing was searched for
/// [`UNSEARCHED`] seconds, and the next search brings it back (#3547). A search left in the box
/// keeps it.
pub(crate) fn unsearched(app: &mut MailApp, ctx: &egui::Context, now: f64) {
    // (An agent's searches count too: the index would be read back for each of them.)
    let searches = app.session.searches();
    if !app.session.view.search.trim().is_empty() || searches != app.out_of_sight.searches {
        (app.out_of_sight.searched, app.out_of_sight.searches) = (Some(now), searches);
        if !app.session.view.search.trim().is_empty() {
            return;
        }
    }
    if app.session.word_index() == mailcraft_engine::WordIndex::Off {
        // (Back in memory, it stays its time from then.)
        app.out_of_sight.searched = None;
        return;
    }
    let since = *app.out_of_sight.searched.get_or_insert(now);
    let left = UNSEARCHED - (now - since) / 1000.0;
    if left > 0.0 {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(left.min(UNSEARCHED) + 0.5));
    } else if !app.session.words_come_back() {
        // (One that is only in memory stays: it would be built again from every message. Asked here
        // alone, since it opens the mailbox file, which may be a network away.)
        app.out_of_sight.searched = Some(now);
        // (A file that couldn't be looked at for a moment is asked about again, with nothing else to do.)
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(UNSEARCHED));
    } else if busy(app).is_some() || !app.session.let_go_of_words() {
        // (Mail that is coming is read into it as it comes.)
        app.out_of_sight.searched = Some(now);
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(UNSEARCHED));
    }
}

/// [`tick`] at the time `now` (in milliseconds) with a wait of `wait` seconds, the window out of
/// sight.
pub(crate) fn tick_at(app: &mut MailApp, ctx: &egui::Context, now: f64, wait: f64) {
    if app.out_of_sight.done {
        // What came back since is let go of again: an account removed has its words taken off
        // the disk now, not once the window is back (#3547 review).
        if app.session.word_index() == mailcraft_engine::WordIndex::Off && app.session.let_go_of_words() {
            return;
        }
        app.out_of_sight.done = false;
    }
    let since = *app.out_of_sight.since.get_or_insert(now);
    let left = wait - (now - since) / 1000.0;
    if left > 0.0 {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(left.min(86_400.0) + 0.5));
        return;
    }
    if let Some(what) = busy(app) {
        log::debug!("the window is out of sight; waiting for {what} before letting go of memory");
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(BUSY_AGAIN));
        return;
    }
    if !app.out_of_sight.caches {
        let_go_of_caches(app, ctx);
        app.out_of_sight.caches = true;
    }
    if !app.out_of_sight.bodies_done {
        let keep = kept(app);
        match app.session.let_go_of_content(app.out_of_sight.bodies_from, &keep, SLICE) {
            Some(at) => {
                app.out_of_sight.bodies_from = Some(at);
                ctx.request_repaint();
                return;
            }
            None => {
                app.out_of_sight.bodies_done = true;
                #[cfg(not(target_arch = "wasm32"))]
                mailcraft_engine::store::clear_cache();
            }
        }
    }
    if !app.session.let_go_of_words() {
        log::debug!("the window is out of sight; waiting for the word index before letting go of it");
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(BUSY_AGAIN));
        return;
    }
    // Clear the content cache again after word-index maintenance finishes: updating a changed
    // message inside `let_go_of_words` fetches its body back through `store::fetch`.
    #[cfg(not(target_arch = "wasm32"))]
    mailcraft_engine::store::clear_cache();
    app.out_of_sight.done = true;
    log::info!("the window is out of sight: what was kept to show things again quickly was let go of");
}

/// Let go of the caches kept to show things again quickly.
fn let_go_of_caches(app: &mut MailApp, ctx: &egui::Context) {
    crate::reading::let_go(app, ctx);
    app.sender_images.let_go_of_pictures();
    app.contact_pictures.let_go_of_pictures();
}
