// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What a list with no mail in it says of its folder: that it is empty, or that its mail is
//! coming (how far it is, or how much the server says there is), waits its turn, hasn't been
//! downloaded, or that the server wouldn't open it ([`mailcraft_engine::Session::folder_arrival`]).

use egui::{Align2, Rect, Ui, pos2, vec2};
use mailcraft_engine::folder_arrival::FolderArrival;

use crate::MailApp;
use crate::theme::{Tokens, regular};

/// The bar under the words of a folder being received, when it is known how much is to come.
const BAR: egui::Vec2 = vec2(160.0, 4.0);

/// The words of `arrival`, the line of numbers under them, and how full the bar is, if any.
fn words(arrival: FolderArrival) -> (&'static str, Option<String>, Option<f32>) {
    // What the server says the folder has: the one number there is before its mail comes.
    let on_server = |n: u32| (n > 0).then(|| tln!(u64::from(n), "{n} message on the server", "{n} messages on the server"));
    match arrival {
        FolderArrival::Settled => (tl!("Nothing here yet."), None, None),
        FolderArrival::Receiving { done, total, on_server: held } => {
            // (A server that doesn't say how many are to come of the run still said how many it has.)
            let total = if total > 0 { total } else { held };
            if total == 0 {
                return (tl!("Receiving mail…"), None, None);
            }
            let done = done.min(total);
            let line = tln!(u64::from(total), "{done} of {n} message", "{done} of {n} messages");
            let line = crate::i18n::fmt(&line, &[("done", &done.to_string())]);
            (tl!("Receiving mail…"), Some(line), Some(done as f32 / total as f32))
        }
        FolderArrival::Waiting { on_server: held } => (tl!("Waiting for its turn"), on_server(held), None),
        FolderArrival::NotYet { on_server: held } => (tl!("Not downloaded yet"), on_server(held), None),
        FolderArrival::Refused { no_right: true } => (tl!("You don't have permission to read this folder."), None, None),
        FolderArrival::Refused { no_right: false } => (tl!("The server wouldn't open this folder."), None, None),
    }
}

/// Paint it in the empty list `r`.
pub(super) fn paint(app: &mut MailApp, ui: &Ui, r: Rect) {
    let t = Tokens::get(ui.ctx());
    let arrival = app.session.folder_arrival(app.session.view.folder);
    let (text, line, fraction) = words(arrival);
    // (The names of the refusals are the longest: they wrap rather than run out of a narrow list.)
    let galley = ui.painter().layout(text.to_owned(), regular(12.5), t.text_dim, (r.width() - 24.0).max(40.0));
    let at = Align2::CENTER_CENTER.anchor_size(pos2(r.center().x, r.min.y + 60.0), galley.size());
    ui.painter().galley(at.min, galley, t.text_dim);
    let mut y = at.max.y + 6.0;
    if let Some(line) = line {
        let drawn = ui.painter().text(pos2(r.center().x, y), Align2::CENTER_TOP, line, regular(11.5), t.text_dim);
        y = drawn.max.y + 8.0;
    }
    if let Some(fraction) = fraction {
        let width = BAR.x.min(r.width() - 24.0).max(0.0);
        let track = Rect::from_min_size(pos2(r.center().x - width / 2.0, y), vec2(width, BAR.y));
        let radius = BAR.y / 2.0;
        ui.painter().rect_filled(track, radius, t.track);
        if fraction > 0.0 {
            let fill = Rect::from_min_max(track.min, pos2(track.min.x + (width * fraction.clamp(0.0, 1.0)).max(BAR.y.min(width)), track.max.y));
            ui.painter().rect_filled(fill, radius, t.accent);
        }
        app.hit.add("receivingBar", 0, track);
    }
}
