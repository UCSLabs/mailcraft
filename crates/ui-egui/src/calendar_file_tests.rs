// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Add to Calendar: a calendar file shown before it is added, one appointment and several.

use egui::Key;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mailcraft_engine::Session;
use mailcraft_engine::cmd::base64_encode;
use mailcraft_model::Id;
use serde_json::json;

use crate::dialogs::Dialog;
use crate::{MailApp, Services};

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;

fn window() -> Harness<'static, MailApp> {
    let mailbox = mailcraft_model::Mailbox::with_local_account("Ada", "ada@example.org");
    let mut app = MailApp::new(Session::at(mailbox, NOW, 0), Services::default());
    app.autosave = false;
    let mut h = Harness::builder().with_accessibility_check(false).allow_missing_glyphs().with_size(egui::vec2(1280.0, 900.0)).build_ui_state(
        |ui, app: &mut MailApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        app,
    );
    crate::theme::install_fonts(&h.ctx);
    h.run_steps(3);
    h
}

fn event(uid: &str, title: &str, day: &str, more: &str) -> String {
    format!("BEGIN:VEVENT\r\nUID:{uid}\r\nSUMMARY:{title}\r\nDTSTART:{day}T183000Z\r\nDTEND:{day}T203000Z\r\n{more}END:VEVENT\r\n")
}

fn file(items: &str) -> String {
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{items}END:VCALENDAR\r\n")
}

/// Hands the window a file as the browser does: a name and its bytes.
fn hand(h: &mut Harness<'static, MailApp>, text: &str) {
    h.state_mut().delivered_waiting.push_back(("plans.ics".into(), text.as_bytes().to_vec()));
    h.run_steps(4);
}

fn says(h: &Harness<'static, MailApp>, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

fn shows(h: &Harness<'static, MailApp>) -> bool {
    matches!(h.state().dialog, Some(Dialog::CalendarFile(_)))
}

fn chosen(h: &Harness<'static, MailApp>) -> Option<Id> {
    match &h.state().dialog {
        Some(Dialog::CalendarFile(file)) => file.chosen(),
        _ => None,
    }
}

fn events(h: &Harness<'static, MailApp>) -> usize {
    h.state().session.mailbox.events.len()
}

const KETTLE: &str = "LOCATION:1 High Street\\, Exampleton\r\nURL:https://www.kettle.example/b/1\r\nDESCRIPTION:Table for two\r\n";

#[test]
fn one_appointment_shows_when_where_and_what_is_on_and_add_adds_it() {
    let mut h = window();
    let choir = json!({"title": "Choir", "start": "2026-10-15T18:00", "end": "2026-10-15T19:00"});
    h.state_mut().run("calendar.new", choir).unwrap();
    let before = events(&h);
    hand(&mut h, &file(&event("k", "Dinner at The Copper Kettle", "20261015", KETTLE)));
    assert!(shows(&h));
    for text in [
        "Add to Calendar",
        "Dinner at The Copper Kettle",
        "Tomorrow, ",
        "2 hours",
        "At the same time as Choir",
        "1 High Street, Exampleton",
        "Table for two",
    ] {
        assert!(says(&h, text), "{text}");
    }
    assert!(says(&h, "www.kettle.example/b/1"));
    // What there is nothing to say of has no row.
    assert!(!says(&h, "Cancelled") && !says(&h, "Already in"));
    assert_eq!(events(&h), before, "nothing is added before the owner says so");
    h.get_by_label("Add").click();
    h.run_steps(3);
    assert!(!shows(&h));
    assert_eq!(events(&h), before + 1);

    // Once more: it is there, and there is nothing to add.
    hand(&mut h, &file(&event("k", "Dinner at The Copper Kettle", "20261015", KETTLE)));
    assert!(says(&h, "Already in ") && h.query_by_label("Add").is_none() && !says(&h, "At the same time"));
    h.get_all_by_label("Close").last().unwrap().click();
    h.run_steps(3);
    assert!(!shows(&h) && events(&h) == before + 1);
}

#[test]
fn the_keyboard_adds_and_cancels() {
    let mut h = window();
    let text = file(&event("k", "Quiz", "20261015", ""));
    hand(&mut h, &text);
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(!shows(&h) && events(&h) == 0);
    hand(&mut h, &text);
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert!(!shows(&h) && events(&h) == 0);
    hand(&mut h, &text);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(!shows(&h) && events(&h) == 1);
}

#[test]
fn the_calendar_chosen_is_the_one_it_goes_into() {
    let mut h = window();
    let club = h.state_mut().run("calendar.addCalendar", json!({"name": "Club"})).unwrap()["id"].as_u64().unwrap();
    hand(&mut h, &file(&event("k", "Quiz", "20261015", "")));
    let first = chosen(&h).unwrap();
    assert!(first != club && matches!(&h.state().dialog, Some(Dialog::CalendarFile(f)) if f.offered() == [first, club]));
    h.get_by_role(egui::accesskit::Role::ComboBox).click();
    h.run_steps(3);
    h.get_all_by_label("Club").last().unwrap().click();
    h.run_steps(3);
    assert_eq!(chosen(&h), Some(club));
    h.get_by_label("Add").click();
    h.run_steps(3);
    assert!(h.state().session.mailbox.events.values().any(|e| e.title == "Quiz" && e.calendar == club));
}

#[test]
fn several_are_listed_and_the_button_counts_what_is_new() {
    let mut h = window();
    let days: Vec<String> = (15..29).map(|d| event(&format!("e{d}"), &format!("Lesson {d}"), &format!("202610{d}"), "")).collect();
    let first = file(&days[0]);
    h.state_mut().run("file.import", json!({"name": "a.ics", "data": base64_encode(first.as_bytes())})).unwrap();
    let todo = "BEGIN:VTODO\r\nUID:t\r\nSUMMARY:Pay the fee\r\nDUE;VALUE=DATE:20261101\r\nEND:VTODO\r\n";
    hand(&mut h, &file(&format!("{}{todo}", days.concat())));
    assert!(says(&h, "14 appointments, 1 task") && says(&h, "Already there") && says(&h, "Lesson 17") && !says(&h, "Lesson 18"));
    h.get_by_label("Show all 15").click();
    // (The dialog grows about its middle: its buttons are still a moment later.)
    h.run_steps(8);
    assert!(says(&h, "Lesson 18") && h.query_by_label("Show all 15").is_none());
    h.get_by_label("Add 14").click();
    h.run_steps(3);
    assert!(!shows(&h));
    assert_eq!((events(&h), h.state().session.mailbox.tasks.len()), (14, 1));
}

#[test]
fn a_file_with_only_a_task_has_no_calendar_to_choose() {
    let mut h = window();
    hand(&mut h, &file("BEGIN:VTODO\r\nUID:t\r\nSUMMARY:Pay the fee\r\nDUE;VALUE=DATE:20261015\r\nEND:VTODO\r\n"));
    assert!(says(&h, "Add to Tasks") && says(&h, "Due Tomorrow") && h.query_by_role(egui::accesskit::Role::ComboBox).is_none());
    h.get_by_label("Add").click();
    h.run_steps(3);
    assert_eq!(h.state().session.mailbox.tasks.len(), 1);
}

/// Only what a link in a message could be is shown as one.
#[test]
fn only_a_web_address_is_a_link() {
    for bad in ["javascript:alert(1)", "file:///C:/secret.txt", "https://a.example\\@b.example/"] {
        let mut h = window();
        hand(&mut h, &file(&event("k", "Quiz", "20261015", &format!("URL:{bad}\r\n"))));
        assert!(shows(&h) && h.query_all_by_role(egui::accesskit::Role::Link).next().is_none(), "{bad}");
    }
}

#[test]
fn long_notes_show_their_first_lines_until_more() {
    let mut h = window();
    let notes = format!("DESCRIPTION:{} The very end\r\n", "Some words here. ".repeat(30));
    hand(&mut h, &file(&event("k", "Quiz", "20261015", &notes)));
    assert!(!says(&h, "The very end"));
    // (The ribbon may have a More of its own.)
    h.get_all_by_label("More").last().unwrap().click();
    h.run_steps(3);
    assert!(says(&h, "The very end") && shows(&h));
}

/// Nothing to show: it says so, and the next file is asked about.
#[test]
fn a_file_that_holds_nothing_says_so_and_the_next_one_is_shown() {
    let mut h = window();
    h.state_mut().delivered_waiting.push_back(("empty.ics".into(), b"BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n".to_vec()));
    hand(&mut h, &file(&event("k", "Quiz", "20261015", "")));
    assert!(shows(&h) && says(&h, "Quiz"));
    let said = h.state().status_msg.clone().map(|(said, _)| said).unwrap_or_default();
    assert!(said.contains("empty.ics has no events or tasks"), "{said}");
}

/// Past what is listed, how many more there are, by the language's own rules for a number.
#[test]
fn what_is_past_the_list_is_counted_in_the_owners_language() {
    let _restore = crate::i18n::RestoreLanguage::hold();
    let mut h = window();
    let many = |n: usize| (0..n).map(|n| event(&format!("u{n}"), &format!("Lesson {n}"), "20261015", "")).collect::<String>();
    for (events, english, finnish) in [(2_001, "and 1 more", "ja 1 muu"), (2_003, "and 3 more", "ja 3 muuta")] {
        h.state_mut().ui.language = "en".into();
        h.state_mut().dialog = None;
        hand(&mut h, &file(&many(events)));
        h.get_by_label(&format!("Show all {events}")).click();
        h.run_steps(8);
        assert!(h.query_by_label(english).is_some(), "{english}");
        h.state_mut().ui.language = "fi".into();
        h.run_steps(3);
        assert!(h.query_by_label(finnish).is_some(), "{finnish}");
    }
}
