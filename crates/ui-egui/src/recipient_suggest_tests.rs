// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! #308: a recipient line (a new message's To, Cc and Bcc, a meeting's attendees) asks for the
//! people it offers when what is typed or the mailbox changes, not on every frame it is drawn.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use mailcraft_engine::Session;
use mailcraft_engine::cmd::compose::suggest;
use mailcraft_model::{Contact, Labeled};
use serde_json::{Value, json};

use crate::dialogs::Dialog;
use crate::forms::Form;
use crate::{MailApp, Services};

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;

/// The sample mailbox in the window, after `command`.
fn window(command: &str, params: Value) -> Harness<'static, MailApp> {
    let mut app = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
    app.autosave = false;
    let _ = app.execute("ui.dismissReminder", json!({"all": true}));
    app.execute(command, params).unwrap();
    let mut harness = Harness::builder().with_accessibility_check(false).allow_missing_glyphs().with_size(egui::vec2(1280.0, 800.0)).build_ui_state(
        |ui, app: &mut MailApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        app,
    );
    harness.run_steps(6);
    harness
}

fn typed(h: &mut Harness<'static, MailApp>, text: &str) {
    h.event(egui::Event::Text(text.into()));
    h.run_steps(3);
}

fn press(h: &mut Harness<'static, MailApp>, key: egui::Key) {
    h.key_press(key);
    h.run_steps(4);
}

/// Types "zed", which is nobody, then puts two Zeds among the contacts behind the session's
/// back, and tells it only when `told`; a few frames go by.
fn zeds_come(h: &mut Harness<'static, MailApp>, told: bool) {
    typed(h, "zed");
    let s = &mut h.state_mut().session;
    assert!(suggest(s, "zed", 6).is_empty(), "nobody before");
    for (name, email) in [("Zed One", "zed1@example.org"), ("Zed Two", "zed2@example.org")] {
        s.mailbox.add_contact(Contact { display_name: name.into(), emails: vec![Labeled::new("work", email)], ..Default::default() });
    }
    if told {
        s.mailbox_changed();
    }
    h.run_steps(6);
}

/// A new message's To line asks once for what is typed: the frames after it ask nothing, so a
/// contact the session wasn't told of isn't seen, and Enter takes nobody. Once the mailbox
/// changes, it asks again, and Enter takes the first Zed without another key.
#[test]
fn the_to_line_asks_once_for_what_is_typed() {
    for told in [false, true] {
        let mut h = window("mail.new", json!({}));
        zeds_come(&mut h, told);
        press(&mut h, egui::Key::Enter);
        let to = h.state().session.compose.as_ref().map(|c| c.to.clone());
        assert_eq!(to.as_deref(), Some(if told { "Zed One <zed1@example.org>; " } else { "zed" }), "told: {told}");
    }
}

/// Left (the keyboard taken elsewhere, as by a click) and come back to, the To line offers again
/// what it offered: Enter takes it.
#[test]
fn the_to_line_offers_again_when_it_is_come_back_to() {
    let mut h = window("mail.new", json!({}));
    typed(&mut h, "pri");
    let line = h.ctx.memory(|m| m.focused()).unwrap();
    h.ctx.memory_mut(|m| m.surrender_focus(line));
    h.run_steps(4);
    h.ctx.memory_mut(|m| m.request_focus(line));
    h.run_steps(4);
    press(&mut h, egui::Key::Enter);
    let to = h.state().session.compose.as_ref().map(|c| c.to.clone());
    assert_eq!(to.as_deref(), Some("Priya Nair <priya@lumen.example>; "));
}

/// A meeting's Required line does the same: Tab takes nobody (and "zed", which names two
/// contacts, stays as typed) until the mailbox changes, and then the first Zed.
#[test]
fn an_attendee_line_asks_once_for_what_is_typed() {
    for told in [false, true] {
        let mut h = window("ui.dialog", json!({"name": "meeting"}));
        // From the title to the Required line.
        press(&mut h, egui::Key::Tab);
        zeds_come(&mut h, told);
        press(&mut h, egui::Key::Tab);
        let Some(Dialog::Form(Form::Event(form))) = &h.state().dialog else { panic!("the meeting's form is open") };
        let attendees = form.command().1["attendees"].clone();
        assert_eq!(attendees, json!(if told { "Zed One <zed1@example.org>; " } else { "zed" }), "told: {told}");
    }
}

/// Shift+Tab, with the list showing, goes back from the line as it does without the list: it
/// takes nobody, in a new message's To line and in a meeting's Required line alike.
#[test]
fn shift_tab_takes_nobody() {
    let back = |h: &mut Harness<'static, MailApp>| {
        let line = h.ctx.memory(|m| m.focused());
        h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Tab);
        h.run_steps(4);
        assert!(line.is_some() && h.ctx.memory(|m| m.focused()) != line, "the keyboard left the line");
    };
    let mut h = window("mail.new", json!({}));
    zeds_come(&mut h, true);
    back(&mut h);
    assert_eq!(h.state().session.compose.as_ref().map(|c| c.to.as_str()), Some("zed"));

    let mut h = window("ui.dialog", json!({"name": "meeting"}));
    press(&mut h, egui::Key::Tab);
    zeds_come(&mut h, true);
    back(&mut h);
    let Some(Dialog::Form(Form::Event(form))) = &h.state().dialog else { panic!("the meeting's form is open") };
    assert_eq!(form.command().1["attendees"], json!("zed"));
}

/// #2352: a row whose address is far longer than the list is wide stays one line high, with the
/// name whole: the address is cut, the name is not squeezed into a column of letters.
#[test]
fn a_long_address_keeps_its_row_one_line_high() {
    use mailcraft_engine::cmd::compose::Suggestion;
    let long = format!("{}@clients.example", "98de5480".repeat(8));
    let row_height = |email: &str, name: &str, external: bool| {
        let who = Suggestion { name: name.into(), email: email.into(), contact: false, external };
        let mut height = 0.0;
        let mut h = Harness::builder().with_size(egui::vec2(320.0, 200.0)).build_ui(|ui| {
            let content = crate::compose::suggestion_row(ui.ctx(), "x".into(), who.clone()).content;
            height = ui.add(egui::Button::selectable(false, content).min_size(egui::vec2(ui.available_width(), 0.0))).rect.height();
        });
        h.run();
        // The mark is there whole (#3182), inside the row, or not at all.
        let marks: Vec<egui::Rect> = h.query_all_by_label("Outside the organisation").map(|n| n.rect()).collect();
        assert_eq!(marks.len(), usize::from(external));
        assert!(marks.iter().all(|r| r.width() > 30.0 && r.right() <= 320.0), "{marks:?}");
        drop(h);
        height
    };
    let short = row_height("a@b.example", "Vasile Vasile", false);
    assert!(short > 0.0);
    for external in [false, true] {
        assert!((row_height(&long, "Vasile Vasile", external) - short).abs() < 0.5, "long address with a name");
        assert!((row_height(&long, "", external) - short).abs() < 0.5, "long address alone");
        assert!((row_height(&long, &"Vasile ".repeat(20), external) - short).abs() < 0.5, "long name and address");
    }
}

/// #3182: only people outside the organisation are marked, on a message's line and a meeting's;
/// the mark is named by its tip, and a click on it takes the person.
#[test]
fn people_outside_the_organisation_are_marked() {
    for (command, params) in [("mail.new", json!({})), ("ui.dialog", json!({"name": "meeting"}))] {
        let mut h = window(command, params);
        if command == "ui.dialog" {
            press(&mut h, egui::Key::Tab);
        }
        let inside = h.state().session.mailbox.accounts[0].email.rsplit_once('@').map(|(_, d)| format!("zed1@{d}")).unwrap();
        for (name, email) in [("Zed One", inside.as_str()), ("Zed Two", "zed2@elsewhere.example")] {
            let contact = Contact { display_name: name.into(), emails: vec![Labeled::new("work", email)], ..Default::default() };
            h.state_mut().session.mailbox.add_contact(contact);
        }
        h.state_mut().session.mailbox_changed();
        typed(&mut h, "zed");
        assert_eq!(h.query_all_by_label("Outside the organisation").count(), 1, "{command}");
        let mark = h.get_by_label("Outside the organisation").rect();
        h.hover_at(mark.center());
        h.run_steps(60);
        assert_eq!(h.query_all_by_label("Outside the organisation").count(), 2, "{command}: the mark and its tip");
        for pressed in [true, false] {
            let (pos, button, modifiers) = (mark.center(), egui::PointerButton::Primary, egui::Modifiers::NONE);
            h.event(egui::Event::PointerButton { pos, button, pressed, modifiers });
            h.run_steps(2);
        }
        let taken = match &h.state().dialog {
            Some(Dialog::Form(Form::Event(form))) => form.command().1["attendees"].as_str().unwrap_or_default().to_string(),
            _ => h.state().session.compose.as_ref().map(|c| c.to.clone()).unwrap_or_default(),
        };
        assert_eq!(taken, "Zed Two <zed2@elsewhere.example>; ", "{command}");
    }
}

/// #454: a suggestion under the To line names the person as names are shown: one line, without
/// what shows nothing.
#[test]
fn a_suggestion_names_the_person_as_names_are_shown() {
    let mut h = window("mail.new", json!({}));
    let s = &mut h.state_mut().session;
    s.mailbox.add_contact(Contact {
        display_name: "Zed\u{200b}\nOne".into(),
        emails: vec![Labeled::new("work", "zed1@example.org")],
        ..Default::default()
    });
    s.mailbox_changed();
    h.run_steps(2);
    typed(&mut h, "zed");
    h.run_steps(4);
    assert!(h.query_by_label_contains("Zed One").is_some());
}
