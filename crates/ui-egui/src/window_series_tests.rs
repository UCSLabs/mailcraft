// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Windows about one day of a series, and about all of it, beside each other (#3657).

use mailcraft_model::Id;
use mailcraft_time::Date;
use serde_json::{Value, json};

use super::{MAX_WINDOWS, overwrites_unsaved, while_laid_out};
use crate::forms::Scope;
use crate::people_view::testing::{self, Window};

fn run(w: &mut Window, id: &str, params: Value) -> Value {
    w.state_mut().execute(id, params).unwrap()
}

/// A series on every day from Monday 12 October at 16:10.
fn daily(w: &mut Window) -> Id {
    let series = json!({"title": "Daily sync", "start": "2026-10-12T16:10", "end": "2026-10-12T16:30", "recurrence": {"freq": "daily"}});
    run(w, "calendar.new", series)["id"].as_u64().unwrap()
}

fn on(event: Id, day: &str) -> Value {
    json!({"event": event, "scope": "occurrence", "occurrence": day})
}

/// The window that `params` opens or brings forward, and whether it was open already.
fn open(w: &mut Window, params: Value) -> (u64, bool) {
    let opened = run(w, "ui.openWindow", params);
    w.run_steps(3);
    (opened["window"].as_u64().unwrap(), opened["already"] == true)
}

fn scope(w: &mut Window, window: u64) -> Option<Scope> {
    w.state_mut().windows.form_mut(window).and_then(|form| form.event()).and_then(|form| form.scope())
}

#[test]
fn each_day_of_a_series_and_the_series_have_windows_of_their_own() {
    let mut w = testing::window("view.calendar");
    let event = daily(&mut w);
    let one = |day: u8| Some(Scope::One(Date::new(2026, 10, day).unwrap()));
    let (thursday, _) = open(&mut w, on(event, "2026-10-15"));
    let (friday, already) = open(&mut w, on(event, "2026-10-16"));
    assert!(friday != thursday && !already);
    let (series, already) = open(&mut w, json!({"event": event, "scope": "series"}));
    assert!(![thursday, friday].contains(&series) && !already);
    assert_eq!([thursday, friday, series].map(|window| scope(&mut w, window)), [one(15), one(16), Some(Scope::Series)]);
    // Again: the window that is about the same, from the main window and from inside another.
    assert_eq!(open(&mut w, on(event, "2026-10-15")), (thursday, true));
    assert_eq!(open(&mut w, on(event, "2026-10-16")), (friday, true));
    assert_eq!(open(&mut w, json!({"event": event, "scope": "series"})), (series, true));
    for (params, window) in [(on(event, "2026-10-16"), friday), (json!({"event": event, "scope": "series"}), series)] {
        let again = while_laid_out(w.state_mut(), |app| app.execute("ui.openWindow", params).unwrap());
        assert_eq!((again["window"].as_u64(), &again["already"]), (Some(window), &json!(true)));
    }
    // Not said which: any of them will do, as before.
    assert!(open(&mut w, json!({"event": event})).1);
    assert_eq!(w.state().windows.len(), 3);
    // The series goes, and all of its windows with it.
    run(&mut w, "calendar.delete", json!({"id": event, "scope": "series"}));
    w.run_steps(3);
    assert!(w.state().windows.is_empty());
}

/// One that wasn't told which of the series it is about shows the series.
#[test]
fn a_window_that_was_told_nothing_is_the_series_own() {
    let mut w = testing::window("view.calendar");
    let event = daily(&mut w);
    let (untold, _) = open(&mut w, json!({"event": event}));
    assert_eq!(scope(&mut w, untold), None);
    assert_eq!(open(&mut w, json!({"event": event, "scope": "series"})), (untold, true));
    let (friday, already) = open(&mut w, on(event, "2026-10-16"));
    assert!(friday != untold && !already);
    // A day the series isn't on names nothing.
    assert!(open(&mut w, on(event, "2026-10-01")).1);
}

/// Two windows opened in one frame, from inside others, are not taken for the same one.
#[test]
fn two_days_opened_in_one_frame_both_stay() {
    let mut w = testing::window("view.calendar");
    let event = daily(&mut w);
    let (first, _) = open(&mut w, on(event, "2026-10-15"));
    w.state_mut().execute("ui.openWindow", on(event, "2026-10-16")).unwrap();
    w.state_mut().execute("ui.openWindow", on(event, "2026-10-17")).unwrap();
    w.run_steps(3);
    assert_eq!(w.state().windows.len(), 3);
    assert!(w.state_mut().windows.form_mut(first).is_some());
}

/// Another time that somebody proposed goes into the window of its own day, and an agent's is held
/// back only by what the owner typed there.
#[test]
fn a_time_proposed_for_a_day_leaves_the_other_days_windows_alone() {
    let mut w = testing::window("view.calendar");
    let event = daily(&mut w);
    let (thursday, _) = open(&mut w, on(event, "2026-10-15"));
    testing::text(&mut w, " (moved)");
    assert_eq!(w.state().windows.unsaved(), 1);
    let proposed = |mut params: Value| {
        params["proposed"] = json!({"start": "2026-10-16T17:00", "end": "2026-10-16T17:20"});
        params
    };
    let held = |w: &Window, params: Value| overwrites_unsaved(w.state(), "ui.openWindow", &proposed(params));
    assert!(!held(&w, on(event, "2026-10-16")) && !held(&w, json!({"event": event, "scope": "series"})));
    assert!(held(&w, on(event, "2026-10-15")) && held(&w, json!({"event": event})));
    let (friday, already) = open(&mut w, on(event, "2026-10-16"));
    assert!(!already && !held(&w, on(event, "2026-10-16")) && held(&w, json!({"event": event})));
    // Thursday's keeps what was typed in it.
    assert_eq!(open(&mut w, proposed(on(event, "2026-10-16"))), (friday, true));
    let command = |w: &mut Window, window: u64| w.state_mut().windows.form_mut(window).and_then(|form| form.event()).unwrap().command().1;
    let (of_thursday, of_friday) = (command(&mut w, thursday), command(&mut w, friday));
    assert!(of_thursday.get("title").is_some() && of_thursday.get("start").is_none(), "{of_thursday}");
    assert!(of_friday.get("title").is_none() && of_friday["start"] == "2026-10-12T17:00", "{of_friday}");
}

/// Save with nothing changed leaves the window on its day: what is saved there next is that day's, not
/// the series'.
#[test]
fn a_day_saved_unchanged_is_still_that_day() {
    let mut w = testing::window("view.calendar");
    let event = daily(&mut w);
    let (friday, _) = open(&mut w, on(event, "2026-10-16"));
    let (series, _) = open(&mut w, json!({"event": event, "scope": "series"}));
    let day = Date::new(2026, 10, 16).unwrap();
    for window in [friday, series] {
        run(&mut w, "ui.eventWindow", json!({"window": window, "do": "save"}));
        w.run_steps(4);
    }
    assert_eq!([friday, series].map(|window| scope(&mut w, window)), [Some(Scope::One(day)), Some(Scope::Series)]);
    let mut later = on(event, "2026-10-16");
    later["proposed"] = json!({"start": "2026-10-16T17:00", "end": "2026-10-16T17:20"});
    assert_eq!(open(&mut w, later), (friday, true));
    run(&mut w, "ui.eventWindow", json!({"window": friday, "do": "save"}));
    w.run_steps(4);
    let mailbox = &w.state().session.mailbox;
    let whole = mailbox.event(event).unwrap();
    assert_eq!((whole.start.iso().as_str(), whole.exceptions.as_slice()), ("2026-10-12T16:10:00", [day].as_slice()));
    assert!(mailbox.events.values().any(|e| e.start.iso() == "2026-10-16T17:00:00" && e.recurrence.is_none()));
}

/// The series is moved to begin on another day while the window of one of its days is open: what
/// is saved there is still saved on that day.
#[test]
fn a_day_is_saved_on_its_own_day_after_the_series_was_moved() {
    for (moved_to, typed) in [("2026-10-05", true), ("2026-10-15", true), ("2026-10-16", true), ("2026-10-05", false)] {
        let mut w = testing::window("view.calendar");
        let event = daily(&mut w);
        let (friday, _) = open(&mut w, on(event, "2026-10-16"));
        if typed {
            let proposed = json!({"start": "2026-10-16T17:00", "end": "2026-10-16T17:20"});
            let params = json!({"event": event, "scope": "occurrence", "occurrence": "2026-10-16", "proposed": proposed});
            assert_eq!(open(&mut w, params), (friday, true));
        } else {
            testing::text(&mut w, " (moved)");
        }
        let start = format!("{moved_to}T16:10");
        run(&mut w, "calendar.edit", json!({"id": event, "scope": "series", "start": start, "end": format!("{moved_to}T16:30")}));
        w.run_steps(3);
        assert!(w.state_mut().windows.form_mut(friday).is_some_and(|form| form.dirty()));
        run(&mut w, "ui.eventWindow", json!({"window": friday, "do": "saveAndClose"}));
        w.run_steps(4);
        assert!(w.state().windows.is_empty() && w.state().dialog.is_none());
        let mailbox = &w.state().session.mailbox;
        let one = mailbox.events.values().find(|e| e.title.starts_with("Daily sync") && e.recurrence.is_none()).expect("a day of its own");
        let hour = if typed { "17:00" } else { "16:10" };
        assert_eq!((one.start.iso(), one.duration_minutes()), (format!("2026-10-16T{hour}:00"), 20), "moved to {moved_to}");
        assert_eq!(one.title == "Daily sync", typed, "{}", one.title);
        assert_eq!(mailbox.event(event).unwrap().exceptions, [Date::new(2026, 10, 16).unwrap()]);
    }
}

/// The series is made to happen once while the window of one of its days is open: what is saved there
/// has no day to go to any more, and doesn't change the one that is left.
#[test]
fn a_day_of_what_no_longer_repeats_is_not_saved_on_what_is_left() {
    let mut w = testing::window("view.calendar");
    let event = daily(&mut w);
    let (friday, _) = open(&mut w, on(event, "2026-10-16"));
    testing::text(&mut w, " (moved)");
    run(&mut w, "calendar.edit", json!({"id": event, "scope": "series", "recurrence": null}));
    w.run_steps(3);
    let left = w.state().session.mailbox.event(event).cloned().unwrap();
    let _ = w.state_mut().execute("ui.eventWindow", json!({"window": friday, "do": "saveAndClose"}));
    w.run_steps(4);
    assert_eq!(w.state().session.mailbox.event(event), Some(&left));
    assert_eq!(left.title, "Daily sync");
    // What was typed is still there.
    assert!(w.state_mut().windows.form_mut(friday).is_some_and(|form| form.dirty()));
}

/// With as many windows open as there may be, a reminder opens its day in the main window instead,
/// without a question: that day, not another one whose window is open.
#[test]
fn a_day_opens_in_the_dialog_when_no_window_is_left() {
    let mut w = testing::window("view.calendar");
    let event = daily(&mut w);
    for day in 0..MAX_WINDOWS {
        let day = Date::new(2026, 10, 13).unwrap().add_days(i64::try_from(day).unwrap());
        w.state_mut().execute("ui.openWindow", on(event, &day.iso())).unwrap();
    }
    w.run_steps(2);
    let start = mailcraft_time::parse_iso("2026-10-30T16:10").unwrap().0;
    crate::reminders::open(w.state_mut(), event, start);
    assert_eq!(w.state().windows.len(), MAX_WINDOWS);
    let Some(crate::dialogs::Dialog::Form(form)) = &w.state().dialog else { panic!("no form in the main window") };
    assert_eq!(form.event().and_then(|form| form.scope()), Some(Scope::One(start.date)));
    assert!(!form.dirty());
}
