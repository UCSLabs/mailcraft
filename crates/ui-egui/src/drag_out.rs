// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Messages dragged out of the window: when the pointer leaves it with the button still down, the
//! messages being dragged are written as `.eml` files in a folder of the drag's own, for the
//! program to hand to the system's drag (`apps/mailcraft/src/drag_out.rs`), which puts them
//! wherever they are let go: the desktop, a folder in Explorer, a chat program or a terminal.
//!
//! Explorer copies a file while it is let go, but a chat program or a terminal often reads it only
//! later (when the message is sent, or the path typed in is read): so a drag's files stay a while
//! after the drop ([`KEEP`]), and go with the next drag after that, or when the window closes.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use mailcraft_model::Id;
use serde_json::json;

use crate::MailApp;
use crate::mail_view::MessageDrag;

/// How long a drag's files stay after it: what they were let go on may read them only when the
/// message there is sent. An older drag's folder goes at the next drag out; every one goes when the
/// window closes ([`sweep`]).
const KEEP: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// The number of this run's next drag out, for the name of its folder.
static NEXT: AtomicU64 = AtomicU64::new(0);

/// The most messages one drag out writes: each is written whole before the drag starts.
const MOST: usize = 20;

/// How far past the window's edge the pointer goes before the drag leaves it, in points: a drag to a
/// folder that grazes the edge stays a drag inside the window.
const EXIT_MARGIN: f32 = 24.0;

/// The start of every drag-out folder's name, in the system's temporary folder.
const PREFIX: &str = "mailcraft-drag-";

/// A drag-out folder this old is a leftover of a run that ended without taking it away (a crash):
/// a running copy's files are needed for about [`KEEP`], long before that.
const STALE: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// The folder of this run's drag outs: one for each running copy of the program, so that two never
/// take away each other's files. What a crash left in one (mail) goes with a later sweep once stale.
fn folder() -> PathBuf {
    std::env::temp_dir().join(format!("{PREFIX}{}", std::process::id()))
}

/// Whether `path` is one of this run's drag-out files: let go back over the window, it is gone.
pub fn is_ours(path: &std::path::Path) -> bool {
    path.starts_with(folder())
}

/// Takes away what this run's drag outs left behind, and the drag-out folders of other runs that
/// are stale (never another running copy's).
pub fn sweep() {
    if let Err(e) = remove_folder(&folder()) {
        log::warn!("a drag out's files couldn't be taken away from the temporary folder: {e}");
    }
    sweep_others();
}

/// Takes away the drag-out folders of other runs that are stale (never another running copy's).
fn sweep_others() {
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else { return };
    let ours = folder();
    for entry in entries.flatten() {
        let name = entry.file_name();
        // `mailcraft-drag` alone is the folder of the first builds, which every copy shared.
        if !name.to_string_lossy().starts_with(PREFIX) && name != "mailcraft-drag" {
            continue;
        }
        if entry.path() == ours {
            continue;
        }
        let stale = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > STALE);
        if stale {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// The files of a drag out, in a folder that is the drag's own. It stays after the drop, for what
/// reads its files later ([`KEEP`]); [`Outgoing::remove`] takes it away at once, when the system
/// could not take the drag.
pub struct Outgoing {
    pub folder: PathBuf,
    pub files: Vec<PathBuf>,
}

impl Outgoing {
    /// The folder and what is in it, once the system is done with the files. What can't be taken
    /// away now (a file the system still holds) goes with the sweep when the window closes, else
    /// with one at the next start once stale ([`sweep`]).
    pub fn remove(self) -> std::io::Result<()> {
        remove_folder(&self.folder)
    }
}

/// Takes `folder` away; one that is gone already is no failure.
fn remove_folder(folder: &std::path::Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(folder) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Whether the button is down with the pointer clearly out of the window: [`EXIT_MARGIN`] past its
/// edge. A pointer no longer known to the window is not taken as out (Windows goes on reporting it
/// while the button is down), so a graze never turns a move to a folder into a drag out.
fn pointer_left(ctx: &egui::Context) -> bool {
    let window = ctx.content_rect().expand(EXIT_MARGIN);
    ctx.input(|i| i.pointer.primary_down() && i.pointer.latest_pos().is_some_and(|p| !window.contains(p)))
}

/// Takes away this run's drag-out folders older than [`KEEP`], and the stale ones of other runs: a
/// new drag out starts. One whose age can't be told (the clock was set back) stays until the window
/// closes.
fn forget_old() {
    if let Ok(entries) = std::fs::read_dir(folder()) {
        for entry in entries.flatten() {
            let old = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > KEEP);
            if old {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
    sweep_others();
}

impl MailApp {
    /// The messages being dragged, written as `.eml` files, once the pointer has left the window:
    /// the drag inside the window ends there (a drop on a folder is over). None while the pointer
    /// is inside, when no message is dragged, or when none could be written. A message that could
    /// not be written (more than [`MOST`], or one `file.exportMessage` refuses) is left out, and the
    /// status bar says so. Every message is written from what this computer keeps of it, as
    /// `file.exportMessage` does for one the server holds no bytes of; none waits for its server.
    pub fn take_drag_out(&mut self, ctx: &egui::Context) -> Option<Outgoing> {
        let ids = egui::DragAndDrop::payload::<MessageDrag>(ctx)?.0.clone();
        if !pointer_left(ctx) {
            return None;
        }
        egui::DragAndDrop::clear_payload(ctx);
        forget_old();
        // A folder of this drag's own: the files of earlier drags may still be read where they
        // were let go.
        let folder = folder().join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
        let _ = std::fs::remove_dir_all(&folder);
        let files = self.write_messages(&folder, &ids);
        if files.is_empty() {
            let _ = std::fs::remove_dir_all(&folder);
            return None;
        }
        Some(Outgoing { folder, files })
    }

    /// Messages `ids` as `.eml` files in `folder`, each in a folder of its own.
    fn write_messages(&mut self, folder: &std::path::Path, ids: &[Id]) -> Vec<PathBuf> {
        let mut left_out = false;
        let mut files = Vec::new();
        for (n, id) in ids.iter().enumerate() {
            if n >= MOST {
                left_out = true;
                break;
            }
            let Some(message) = self.session.mailbox.message(*id) else { continue };
            // Written at once from what is kept here, never after the server's copy: a message of an
            // Exchange, Microsoft or JMAP account keeps no bytes it came as, and the drag can't wait.
            let name = mailcraft_engine::cmd::file::eml_name(message);
            // A folder for each, so that two messages with one subject keep both names.
            let dir = folder.join(n.to_string());
            if std::fs::create_dir_all(&dir).is_err() {
                left_out = true;
                continue;
            }
            let path = dir.join(name);
            if self.session.run("file.exportMessage", &json!({"id": id, "path": path.to_string_lossy()})).is_ok() {
                files.push(path);
            } else {
                left_out = true;
            }
        }
        if left_out {
            self.status(tl!("Some messages couldn't be dragged out: any beyond the first 20, and those that couldn't be written."));
        }
        files
    }
}
