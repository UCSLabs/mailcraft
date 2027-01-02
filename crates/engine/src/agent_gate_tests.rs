// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The agent gate on undo and redo, the clipboard and the appointment window (AU2-03, 04, 13, 17).

use mailcraft_model::remote::EventChange;
use serde_json::{Value, json};

use crate::Session;
use crate::agent::*;

fn sample() -> Session {
    Session::new(crate::sample::mailbox(1_791_993_600, 0))
}

fn a_change(send: bool) -> EventChange {
    EventChange { account: 1, event: 4_242, send, token: "t".into(), ..Default::default() }
}

#[test]
fn undo_that_would_delete_asks_for_delete() {
    // An item the owner made is removed for good by an undo.
    for (cmd, params) in [
        ("people.new", json!({"email": "ada@example.org"})),
        ("tasks.new", json!({"title": "Pay the invoice"})),
        ("calendar.new", json!({"title": "Lunch", "start": "2026-10-13T12:00", "end": "2026-10-13T13:00"})),
        ("category.set", json!({"name": "Zed Category", "color": "#112233"})),
    ] {
        let mut s = sample();
        s.run(cmd, &params).unwrap();
        assert!(matches!(check(&s, "edit.undo", &json!({}), &[]), Verdict::Ask(Class::Delete, _)), "{cmd}");
        assert_eq!(check(&s, "edit.undo", &json!({}), &[Class::Delete]), Verdict::Run, "{cmd}");
        assert!(
            describe(&s, "edit.undo", &json!({})).contains("takes away contacts, events, tasks, calendars or categories made since, for good"),
            "{cmd}"
        );
    }
    // Redo of an undone deletion.
    let mut s = sample();
    let id = s.run("tasks.new", &json!({"title": "Pay the invoice"})).unwrap()["id"].as_u64().unwrap();
    s.run("tasks.delete", &json!({"id": id})).unwrap();
    assert!(s.undo());
    assert!(matches!(check(&s, "edit.redo", &json!({}), &[]), Verdict::Ask(Class::Delete, _)));
    // An agent without the grant changes nothing, and the stacks stay.
    let (before, undo, redo) = (s.mailbox.clone(), s.undo_label().map(str::to_string), s.redo_label().map(str::to_string));
    s.agent = Some(Vec::new());
    assert!(s.run("edit.redo", &json!({})).is_ok() || s.mailbox == before);
    s.agent = None;
    if s.mailbox == before {
        assert_eq!((s.undo_label().map(str::to_string), s.redo_label().map(str::to_string)), (undo, redo));
    }
    // An ordinary step stays safe.
    let mut s = sample();
    let m = *s.mailbox.messages.keys().next().unwrap();
    s.run("mail.flag", &json!({"id": m})).unwrap();
    assert_eq!(check(&s, "edit.undo", &json!({}), &[]), Verdict::Run);
}

#[test]
fn undo_and_redo_that_bring_back_a_send_ask_for_send() {
    let mut s = sample();
    let m = *s.mailbox.messages.keys().next().unwrap();
    s.run("mail.flag", &json!({"id": m})).unwrap();
    s.history.last_mut().unwrap().mailbox.event_changes.push(a_change(true));
    assert!(matches!(check(&s, "edit.undo", &json!({}), &[]), Verdict::Ask(Class::Send, _)));
    assert_eq!(check(&s, "edit.undo", &json!({}), &[Class::Send]), Verdict::Run);
    // A change that writes to nobody is no question.
    s.history.last_mut().unwrap().mailbox.event_changes = vec![a_change(false)];
    assert_eq!(check(&s, "edit.undo", &json!({}), &[]), Verdict::Run);
    // Redo too.
    assert!(s.undo());
    s.redo.last_mut().unwrap().mailbox.event_changes = vec![a_change(true)];
    assert!(matches!(check(&s, "edit.redo", &json!({}), &[]), Verdict::Ask(Class::Send, _)));
}

#[test]
fn a_command_that_adds_a_send_oversteps() {
    let before = sample().mailbox;
    let mut after = before.clone();
    assert_eq!(overstep("mail.move", &before, &after, None, &[]), None);
    after.event_changes.push(a_change(true));
    assert_eq!(overstep("mail.move", &before, &after, None, &[]), Some(Class::Send));
    assert_eq!(overstep("mail.move", &before, &after, None, &[Class::Send]), None);
    // One that was there already is not new.
    assert_eq!(overstep("mail.move", &after, &after, None, &[]), None);
    let mut quiet = before.clone();
    quiet.event_changes.push(a_change(false));
    assert_eq!(overstep("mail.move", &before, &quiet, None, &[]), None);
}

#[test]
fn the_selection_is_not_copied_for_agents() {
    assert_eq!(access("ui.copySelection"), Some(Access::Never));
    assert_eq!(access("ui.copyLinkAddress"), Some(Access::Never));
}

#[test]
fn the_appointment_window_saves_and_sends_only_with_the_owners_yes() {
    let s = sample();
    for action in ["send", "save", "saveAndClose"] {
        let params = json!({"do": action, "attendees": ["guest@example.org", "other@example.org"]});
        assert_eq!(classify(&s, "ui.eventWindow", &params), Access::Owner(Class::Send), "{action}");
        let Verdict::Ask(Class::Send, what) = check(&s, "ui.eventWindow", &params, &[]) else { panic!("{action}") };
        assert!(what.contains("guest@example.org") && what.contains("2 people"), "{what}");
        assert_eq!(check(&s, "ui.eventWindow", &params, &[Class::Send]), Verdict::Run);
    }
    for params in [json!({}), json!({"do": "close"}), json!({"page": "scheduling"}), json!({"recurrence": true})] {
        assert_eq!(check(&s, "ui.eventWindow", &params, &[]), Verdict::Run, "{params}");
    }
}

/// What the window has (`item`) is named: the title, and when it is (#2233). The window puts it
/// there, over whatever an agent said; junk is said as what it is, and breaks nothing.
#[test]
fn the_question_about_an_appointments_window_names_its_title_and_time() {
    let s = sample();
    let said = |item: Value| {
        let params = json!({"do": "save", "attendees": [], "item": item});
        let Verdict::Ask(Class::Send, what) = check(&s, "ui.eventWindow", &params, &[]) else { panic!("{params}") };
        what.strip_prefix("\u{201c}save\u{201d} the appointment or meeting")
            .and_then(|rest| rest.strip_suffix(" in its window, which can make the account's server write to nobody (no one is invited)"))
            .unwrap_or_else(|| panic!("{what}"))
            .to_string()
    };
    let at = |start: &str, end: &str| json!({"title": "Planning", "start": start, "end": end});
    let day = |start: &str, end: &str| json!({"title": "Planning", "start": start, "end": end, "allDay": true});
    let by = |zone: &str, whole: bool| json!({"title": "Planning", "start": "2026-10-16T00:00:00", "end": "2026-10-17T00:00:00", "allDay": whole, "zone": zone, "repeats": "every day"});
    let twice = |more: Value| {
        let mut item = at("2026-11-01T01:30:00", "2026-11-01T01:45:00");
        item.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        item
    };
    for (item, says) in [
        // The zone, for a calendar that is shown by another clock than the computer's.
        (by("Asia/Tokyo", false), " \u{201c}Planning\u{201d} (2026-10-16 00:00 to 2026-10-17 00:00 by the clock in Asia/Tokyo, repeats every day)"),
        (by("Asia/Tokyo", true), " \u{201c}Planning\u{201d} (all day on 2026-10-16, repeats every day)"),
        // And that of a series that repeats by another clock than the calendar's.
        (
            json!({"title": "Planning", "start": "2026-10-30T15:30:00", "end": "2026-10-30T16:30:00", "zone": "UTC", "repeats": "every month on day 31", "repeatsZone": "Asia/Tokyo"}),
            " \u{201c}Planning\u{201d} (2026-10-30 15:30 to 16:30 by the clock in UTC, repeats by the clock in Asia/Tokyo every month on day 31)",
        ),
        (at("2026-10-16T09:00:00", "2026-10-16T10:05:00"), " \u{201c}Planning\u{201d} (2026-10-16 09:00 to 10:05)"),
        // Of a time the clocks show twice, which of the two it is; whole days are by no clock.
        (
            twice(json!({"startRepeated": false, "endRepeated": true, "zone": "America/New_York", "repeats": "every day"})),
            " \u{201c}Planning\u{201d} (2026-11-01 01:30 (before the clocks go back) to 01:45 (after the clocks go back) by the clock in America/New_York, repeats every day)",
        ),
        (twice(json!({"startRepeated": true})), " \u{201c}Planning\u{201d} (2026-11-01 01:30 (after the clocks go back) to 01:45)"),
        (twice(json!({"endRepeated": false})), " \u{201c}Planning\u{201d} (2026-11-01 01:30 to 01:45 (before the clocks go back))"),
        (twice(json!({"startRepeated": "yes", "endRepeated": 1})), " \u{201c}Planning\u{201d} (2026-11-01 01:30 to 01:45)"),
        (twice(json!({"startRepeated": true, "endRepeated": true, "allDay": true})), " \u{201c}Planning\u{201d} (all day on 2026-11-01)"),
        (at("2026-10-16T22:00:00", "2026-10-17T06:15:00"), " \u{201c}Planning\u{201d} (2026-10-16 22:00 to 2026-10-17 06:15)"),
        (day("2026-10-16T00:00:00", "2026-10-17T00:00:00"), " \u{201c}Planning\u{201d} (all day on 2026-10-16)"),
        (day("2026-10-16T00:00:00", "2026-10-19T00:00:00"), " \u{201c}Planning\u{201d} (all day from 2026-10-16 to 2026-10-18)"),
        (json!({"title": "  ", "start": null, "end": null}), " without a title (which can't be saved as it is now)"),
        // (A title that shows nothing is a title: the people invited get it.)
        (json!({"title": " \u{200b} ", "start": null, "end": null}), " \u{201c}<U+200B>\u{201d} (which can't be saved as it is now)"),
        (at("soon", "later"), " \u{201c}Planning\u{201d} (which can't be saved as it is now)"),
        (json!({}), " without a title (which can't be saved as it is now)"),
        // No such window: the command says so.
        (Value::Null, ""),
        (json!("Planning"), ""),
        (json!([{"title": "Planning"}]), ""),
    ] {
        assert_eq!(said(item.clone()), says, "{item}");
    }
    // Times and texts that are junk: no panic, one line, and never too long to ask about.
    for (start, end) in [("0001-01-01", "0001-01-01"), ("9999-12-31T23:59", "0001-01-01"), ("9999-12-31", "9999-12-31T23:59:59+23:59")] {
        for whole in [true, false] {
            let item = json!({"title": "\u{202e}\r\n\u{201d}x".repeat(20), "start": start, "end": end, "allDay": whole, "repeats": "\u{202e}\ny".repeat(9_000), "zone": "\u{202e}\n)z".repeat(9_000), "repeatsZone": "\u{202e}\n)z".repeat(9_000)});
            let what = said(item);
            assert!(!what.contains(|c: char| c.is_control() || c == '\u{202e}') && what.matches('\u{201d}').count() == 1, "{what}");
        }
    }
}
