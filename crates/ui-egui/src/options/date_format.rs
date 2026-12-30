// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The format of one's own dates in the message list (#2868), under Dates in the message list.

use egui::Ui;
use mailcraft_engine::date_format::{DATE_FORMAT_MAX, DateFormat, DateFormatError};
use serde_json::json;

use super::{Row, run};
use crate::MailApp;
use crate::theme::{Tokens, regular};

/// The field. What is typed is taken when the field is left (Enter leaves it too), so that a
/// half-typed format is never the one kept. File going from under the field takes it too
/// ([`MailApp::keep_date_format`]).
pub(super) fn field(app: &mut MailApp, ui: &mut Ui, row: &Row<'_>) {
    let stored = app.session.prefs.list_date_format.clone();
    let mut draft = draft(app);
    let width = ui.available_width().clamp(120.0, 280.0);
    let edit = ui.add(egui::TextEdit::singleline(&mut draft).desired_width(width).char_limit(200));
    edit.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(egui::Role::TextInput, true, row.label);
        info.current_text_value = Some(draft.clone());
        info
    });
    // Escape in a field with something typed brings the kept format back, and File stays open; with
    // nothing typed it closes File, as anywhere.
    let typed = draft != stored;
    ui.memory_mut(|m| {
        let keys = egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, tab: false, escape: typed };
        m.set_focus_lock_filter(edit.id, keys);
    });
    if typed && edit.has_focus() && crate::keys::take_escape_in(ui.ctx(), ui.layer_id(), edit.id) {
        draft.clone_from(&stored);
    }
    if edit.lost_focus() && draft != stored && DateFormat::parse(&draft).is_ok() {
        run(app, "file.options", json!({"listDateFormat": draft}));
    }
    let now = app.session.prefs.list_date_format.clone();
    app.date_format_draft = Some((draft, now));
}

/// What is typed and not yet taken, or the format in use. One typed over a format since changed
/// from elsewhere is let go of.
fn draft(app: &MailApp) -> String {
    let stored = &app.session.prefs.list_date_format;
    app.date_format_draft.as_ref().filter(|(_, over)| over == stored).map_or(stored, |(draft, _)| draft).clone()
}

/// Under the field: how a sample message's date looks, or what is wrong with a format that can't be
/// used (the last one that can stays); and the letters.
pub(super) fn sample(app: &mut MailApp, ui: &mut Ui, t: &Tokens) {
    match DateFormat::parse(&draft(app)) {
        Ok(format) => {
            // A day and a month of one digit and an afternoon, so the letters differ.
            if let Some(sample) = mailcraft_time::Date::new(2026, 9, 5).and_then(|day| mailcraft_time::DateTime::new(day, 15, 7, 0)) {
                let said = format.write(&crate::i18n::dated(), sample);
                ui.add(egui::Label::new(crate::i18n::fmt(tl!("Looks like: {example}"), &[("example", &said)])).wrap());
            }
        }
        Err(e) => {
            let said = match e {
                DateFormatError::Empty => tl!("Type a format.").to_string(),
                DateFormatError::TooLong => {
                    crate::i18n::fmt(tl!("The format is longer than {n} characters."), &[("n", &DATE_FORMAT_MAX.to_string())])
                }
                DateFormatError::Character => tl!("The format can't have control or direction characters.").to_string(),
                DateFormatError::Letters(run) => {
                    crate::i18n::fmt(tl!("“{letters}” isn't one of the letters below. Put other text in quotes."), &[("letters", &run)])
                }
                DateFormatError::Quote => tl!("A quote is opened and not closed.").to_string(),
                DateFormatError::NoDayMonth => tl!("The format needs the day (d) and the month (M).").to_string(),
            };
            let shown = ui.add(egui::Label::new(egui::RichText::new(said).color(t.red)).wrap());
            ui.ctx().accesskit_node_builder(shown.id, |node| node.set_live(egui::accesskit::Live::Polite));
        }
    }
    let letters = tl!(
        "d, dd: day · ddd, dddd: the day's name · M, MM: month · MMM, MMMM: the month's name · yy, yyyy: year · h, hh: hour (1–12) · H, HH: hour (0–23) · mm: minutes · tt: AM or PM"
    );
    ui.add(egui::Label::new(egui::RichText::new(letters).font(regular(11.5)).color(t.text_dim)).wrap());
}
