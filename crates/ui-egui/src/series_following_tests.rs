// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A series asked about from one of its days offers "This and Following" as well as one day and
//! the whole of it, from its second day on: deleted, it ends the day before; opened that way, what
//! its form saves begins a new series on that day. The mailbox is the window's own, with no server.

use mailcraft_engine::Session;
use mailcraft_model::Id;
use mailcraft_time::Date;
use serde_json::{Value, json};

use crate::dialogs::{Dialog, Question};
use crate::{MailApp, Services};

fn day(iso: &str) -> Date {
    Date::parse_iso(iso).unwrap()
}

/// A window with a weekly series of eight Mondays from 2 November 2026.
fn window() -> (MailApp, Id) {
    let mut app = MailApp::new(Session::empty(), Services::default());
    app.autosave = false;
    let v = json!({"title": "Lauftreff", "start": "2026-11-02T09:00", "end": "2026-11-02T10:00", "recurrence": {"freq": "weekly", "count": 8}});
    let id = app.execute("calendar.new", v).unwrap()["id"].as_u64().unwrap();
    (app, id)
}

/// The buttons of the question being asked.
fn buttons(app: &MailApp) -> Vec<String> {
    match &app.dialog {
        Some(Dialog::Confirm { ask, .. }) => std::iter::once(ask.action.clone()).chain(ask.more.iter().map(|(label, _)| label.clone())).collect(),
        _ => Vec::new(),
    }
}

fn answer(app: &mut MailApp, label: &str) {
    let Some(Dialog::Confirm { command, params, ask }) = app.dialog.take() else { panic!("no question is being asked") };
    let Question { action, with, more, .. } = *ask;
    let with = if action == label { with } else { more.into_iter().find(|(other, _)| other == label).map(|(_, with)| with).unwrap() };
    let params = crate::dialogs::answered(&params, &with, None);
    crate::dialogs::go_ahead(app, &command, params);
}

fn titled(app: &MailApp, title: &str) -> Vec<mailcraft_model::Event> {
    let mut events: Vec<_> = app.session.mailbox.events.values().filter(|e| e.title == title).map(|e| e.as_ref().clone()).collect();
    events.sort_by_key(|e| (e.start, e.id));
    events
}

#[test]
fn deleted_from_a_day_on_the_series_ends_the_day_before() {
    let (mut app, id) = window();
    // On its first day, the choice is one day or all of it.
    app.execute("calendar.select", json!({"id": id, "day": "2026-11-02"})).unwrap();
    let _ = app.run("calendar.delete", json!({}));
    assert_eq!(buttons(&app), ["Just This One", "The Entire Series"]);
    app.dialog = None;
    app.execute("calendar.select", json!({"id": id, "day": "2026-11-16"})).unwrap();
    let _ = app.run("calendar.delete", json!({}));
    assert_eq!(buttons(&app), ["Just This One", "The Entire Series", "This and Following"]);
    answer(&mut app, "This and Following");
    let left = titled(&app, "Lauftreff");
    assert_eq!(left.len(), 1);
    let (e, r) = (&left[0], left[0].recurrence.clone().unwrap());
    assert_eq!(r.dates(e.start.date, e.start.date, day("2027-12-31"), &e.exceptions), [day("2026-11-02"), day("2026-11-09")]);
}

#[test]
fn opened_from_a_day_on_its_form_saves_a_new_series_from_that_day() {
    let (mut app, id) = window();
    app.execute("calendar.select", json!({"id": id, "day": "2026-11-23"})).unwrap();
    assert_eq!(app.run("calendar.edit", json!({})).unwrap()["pending"], "editEvent");
    assert!(buttons(&app).contains(&"This and Following".to_string()));
    answer(&mut app, "This and Following");
    assert_eq!(app.session.driver.calendar.opened, Some((id, Some(day("2026-11-23")))));
    app.dialog = None;
    // What the form saves (the series' own day, as a form tells the commands) goes from that day on.
    let fields = json!({"id": id, "title": "Lauftreff (neu)", "start": "2026-11-02T18:00", "end": "2026-11-02T19:00"});
    let saved: Value = app.run("calendar.edit", fields).unwrap();
    assert_eq!(saved["from"], "2026-11-23", "{saved}");
    let (old, new) = (titled(&app, "Lauftreff"), titled(&app, "Lauftreff (neu)"));
    assert_eq!((old.len(), new.len()), (1, 1));
    assert_eq!(old[0].recurrence.as_ref().and_then(|r| r.until), Some(day("2026-11-22")));
    assert_eq!((new[0].start.date, new[0].start.hour), (day("2026-11-23"), 18));
    assert_eq!(new[0].recurrence.as_ref().and_then(|r| r.count), Some(5));
    assert!(app.session.driver.calendar.opened.is_none() && !app.session.driver.calendar.opened_following);
}
