// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The files of the message being written that are more than its account's mail server takes, as
//! that server said ([`mailcraft_engine::cmd::send_limit`]): a box in the warning colour and a
//! mark round a file that is too large by itself, and round all of them while they are too large
//! together. It is a warning alone: Send is as it ever was. Nothing shows while no limit is known.

use std::hash::{Hash, Hasher};

use egui::{Pos2, Rect, Response, Sense, Stroke, Ui, pos2, vec2};
use mailcraft_engine::cmd::send_limit::{FileSizes, Over, OverLimit, over_limit};

use crate::theme::Tokens;
use crate::{MailApp, icons};

/// The warning mark's side, and the width of the line round what is too large.
pub(super) const MARK: f32 = 14.0;
const LINE: f32 = 1.5;

/// What was worked out of a message being written, and what it was worked out from.
#[derive(Default)]
pub(crate) struct Kept {
    of: u64,
    over: OverLimit,
    sizes: FileSizes,
}

/// What of the message being written is too large now. Worked out again when the message, its
/// account or what a server said has changed, not at every frame.
pub(super) fn now(app: &mut MailApp) -> OverLimit {
    let Some(c) = app.session.compose.as_ref() else { return OverLimit::default() };
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (app.session.rev(), c.account, &c.from, c.format, c.body.text()).hash(&mut hasher);
    (&c.to, &c.cc, &c.bcc, &c.reply_to, &c.subject, c.sign, c.encrypt).hash(&mut hasher);
    (c.importance, c.read_receipt, &c.in_reply_to, &c.references).hash(&mut hasher);
    c.quote.as_ref().map(|q| (q.text.len(), q.html.len(), q.pictures.len(), q.forward)).hash(&mut hasher);
    if let Some(s) = &c.signature {
        (s.layout, &s.html, s.as_text, s.pictures.len(), s.parts.len()).hash(&mut hasher);
    }
    for a in &c.attachments {
        (std::sync::Arc::as_ptr(&a.data) as usize, a.size(), &a.name, &a.mime).hash(&mut hasher);
    }
    // (A picture in the text can change under it: a GIF that has come down takes its still's place.)
    for p in &c.pictures {
        (std::sync::Arc::as_ptr(&p.data) as usize, p.data.len(), &p.mime, p.id).hash(&mut hasher);
    }
    let of = hasher.finish();
    let id = c.id;
    if let Some(kept) = app.over_limits.get(&id).filter(|kept| kept.of == of) {
        return kept.over.clone();
    }
    let mut sizes = app.over_limits.remove(&id).map(|kept| kept.sizes).unwrap_or_default();
    let over = over_limit(&app.session, c, &mut sizes);
    let session = &app.session;
    app.over_limits.retain(|id, _| session.composing_by_id(*id).is_some());
    app.over_limits.insert(id, Kept { of, over: over.clone(), sizes });
    over
}

/// The fact, short: `Too large for this account: 62.0 MB when sent, limit 50.0 MB`; without "when
/// sent" where the limit is on the files as they are.
pub(super) fn said(over: Over) -> String {
    let (size, limit) = mailcraft_model::size_labels_apart(crate::i18n::current(), over.size, over.limit);
    let fact = if over.raw {
        tl!("Too large for this account: {size}, limit {limit}")
    } else {
        tl!("Too large for this account: {size} when sent, limit {limit}")
    };
    crate::i18n::fmt(fact, &[("size", &size), ("limit", &limit)])
}

/// The warning mark, centred at `at`.
pub(super) fn mark(ui: &Ui, t: &Tokens, at: Pos2) {
    icons::paint(ui.painter(), Rect::from_center_size(at, vec2(MARK, MARK)), "warning", t.orange, t.orange);
}

/// The line round what is too large.
pub(super) fn line(t: &Tokens) -> Stroke {
    Stroke::new(LINE, t.orange)
}

/// All the files, laid out by `files` (which answers where each is): in a box of their own with a
/// mark before them while they are too large together (item kind `draftAttachmentsTooLarge`).
pub(super) fn boxed(app: &mut MailApp, ui: &mut Ui, t: &Tokens, together: Option<Over>, files: impl FnOnce(&mut MailApp, &mut Ui) -> Vec<Rect>) {
    let Some(over) = together else {
        files(app, ui);
        return;
    };
    let fact = said(over);
    let shown = egui::Frame::NONE.stroke(line(t)).corner_radius(7.0).inner_margin(6.0).show(ui, |ui| {
        ui.horizontal_top(|ui| {
            let (r, resp) = ui.allocate_exact_size(vec2(MARK + 6.0, 26.0), Sense::hover());
            mark(ui, t, pos2(r.min.x + MARK / 2.0 + 1.0, r.center().y));
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, &fact));
            ui.vertical(|ui| files(app, ui)).inner
        })
        .inner
    });
    app.hit.add("draftAttachmentsTooLarge", 0, shown.response.rect);
    // Anywhere in the box but on a file, which says its own.
    let on_a_file = |resp: &Response| resp.hover_pos().is_some_and(|at| shown.inner.iter().any(|file| file.contains(at)));
    if !on_a_file(&shown.response) {
        shown.response.on_hover_text(fact);
    }
}
