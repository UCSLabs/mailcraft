// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! #2868: the whole date in the message list leaves the sender's name its room, and its choice in
//! File › Options has a name for a screen reader.

use egui_kittest::kittest::{NodeT, Queryable};
use mailcraft_engine::Session;
use serde_json::json;

use super::*;
use crate::Services;

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;

type Window = egui_kittest::Harness<'static, MailApp>;

fn window(edit: impl FnOnce(&mut MailApp)) -> Window {
    let mut app = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
    app.autosave = false;
    app.session.driver.set_auto_sync(false);
    // A scroll bar with a place of its own: the list's rows are as narrow as they get.
    app.overlay_scroll_bars = false;
    app.execute("file.options", json!({"listDates": "dateTime", "clock": "12"})).unwrap();
    edit(&mut app);
    let mut harness = egui_kittest::Harness::builder()
        .with_accessibility_check(false)
        .allow_missing_glyphs()
        .with_size(vec2(1000.0, 800.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, app: &mut MailApp| {
                let ctx = ui.ctx().clone();
                app.logic(&ctx);
                app.ui(ui);
            },
            app,
        );
    harness.run_steps(4);
    let _ = harness.state_mut().execute("ui.dismissReminder", json!({"all": true}));
    harness.run_steps(3);
    harness
}

/// How wide the sender's name and the time are in each drawn row.
fn widths(harness: &mut Window) -> Vec<(Id, f32, f32)> {
    let rows = harness.state_mut().session.rows();
    let hit = &harness.state().hit;
    rows.iter().filter_map(|row| Some((row.id, hit.rect("messageSender", row.id)?.width(), hit.rect("messageTime", row.id)?.width()))).collect()
}

#[test]
fn a_narrow_single_line_keeps_the_sender_and_shortens_the_date() {
    let _language = crate::i18n::RestoreLanguage::hold();
    crate::i18n::set_current(crate::i18n::Lang::English);
    crate::i18n::set_region(None);
    let mut marked = Vec::new();
    let mut harness = window(|app| {
        app.ui.list_width = 240.0;
        let ids: Vec<Id> = app.session.rows().iter().map(|row| row.id).collect();
        // Every other row with three marks.
        for id in ids.into_iter().step_by(2) {
            let m = app.session.mailbox.message_mut(id).unwrap();
            m.from.name = "Bartholomew Featherstonehaugh".into();
            (m.importance, m.answered) = (Importance::High, true);
            m.attachments.push(mailcraft_model::Attachment::new("a.pdf", "application/pdf", vec![1]));
            marked.push(id);
        }
        app.execute("view.oneLine", json!({"value": true})).unwrap();
    });
    let narrow = widths(&mut harness);
    let crowded: Vec<_> = narrow.iter().filter(|(id, ..)| marked.contains(id)).collect();
    assert!(crowded.len() > 2, "{narrow:?}");
    // The name has its least room, or what Automatic leaves it where the marks take more.
    harness.state_mut().execute("file.options", json!({"listDates": "auto"})).unwrap();
    harness.run_steps(3);
    let automatic = widths(&mut harness);
    harness.state_mut().execute("file.options", json!({"listDates": "dateTime"})).unwrap();
    for (id, sender, _) in &crowded {
        let (_, usual, _) = automatic.iter().find(|(other, ..)| other == id).unwrap();
        assert!(*sender > 0.0 && *sender >= usual.min(ONE_LINE_SENDER_MIN - 12.0), "row {id}: {sender}, with Automatic {usual}");
    }

    // With room for both, the same rows say the whole date.
    harness.state_mut().ui.list_width = 500.0;
    harness.run_steps(3);
    let wide = widths(&mut harness);
    for (id, _, short) in crowded {
        let (_, sender, whole) = wide.iter().find(|(other, ..)| other == id).unwrap();
        assert!(*whole > short + 20.0 && *sender >= ONE_LINE_SENDER_MIN - 12.0, "row {id}: {short} narrow, {whole} wide");
    }
}

#[test]
fn the_choice_of_dates_has_a_name_for_a_screen_reader() {
    let _language = crate::i18n::RestoreLanguage::hold();
    crate::i18n::set_current(crate::i18n::Lang::English);
    crate::i18n::set_region(None);
    let mut harness = window(|_| {});
    harness.state_mut().execute("ui.backstage", json!({"value": true, "page": "options"})).unwrap();
    harness.run_steps(3);
    let combos: Vec<_> = harness.root().query_all_by_role(egui::accesskit::Role::ComboBox).collect();
    let said: Vec<_> = combos.iter().map(|c| (c.accesskit_node().label(), c.accesskit_node().value())).collect();
    let whole = "Whole date and time (10/14/2026 4:00 PM)";
    assert!(said.contains(&(Some("Dates in the message list".into()), Some(whole.into()))), "{said:?}");
}
