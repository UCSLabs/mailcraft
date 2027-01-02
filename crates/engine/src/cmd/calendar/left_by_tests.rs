// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What [`left_by`] says a command would leave is what the command leaves (#2233): the question an
//! agent's save of an appointment's window is asked first names it. Tried where the two could go
//! apart: another zone's clock, one of a series on either side of a change of clocks, whole days.

use mailcraft_model::{Event, Id};
use mailcraft_time::{Date, DateTime, Zone};
use serde_json::{Value, json};

use super::left_by;
use crate::{Session, sample};

/// The sample mailbox on Wednesday 2026-10-14, 16:00 UTC, on a computer in the zone `here`.
fn session(here: &str) -> Session {
    let now = DateTime::new(Date::new(2026, 10, 14).unwrap(), 16, 0, 0).unwrap().to_timestamp(0);
    Session::in_zone(sample::mailbox(now, 0), now, Zone::named(here).unwrap())
}

/// Runs `command` with `params`, or neither runs nor says anything of one that is refused. What
/// was said is what is there after; whether it was done.
fn holds(s: &mut Session, command: &str, params: &Value) -> bool {
    let before = s.mailbox.clone();
    let said = left_by(s, command, params);
    assert!(s.mailbox == before, "{command} {params}: only said");
    let Ok(done) = s.run(command, params) else { return false };
    let left = s.mailbox.event(done["id"].as_u64().unwrap()).unwrap();
    let said = said.unwrap_or_else(|e| panic!("{command} {params}: {e}"));
    let named =
        |e: &Event| (e.title.clone(), e.start, e.end, e.all_day, e.recurrence.clone(), e.exceptions.clone(), e.start_repeated, e.end_repeated);
    // (One of a series that a change leaves as it is stays the series' own.)
    if left.recurrence.is_some() && params["scope"] == "occurrence" {
        assert_eq!(done["id"], params["id"]);
        return false;
    }
    assert_eq!(named(&said), named(left), "{command} {params}");
    true
}

fn made(s: &mut Session, more: &Value) -> Id {
    let mut params = json!({"title": "Planning", "start": "2026-10-16T09:00", "end": "2026-10-16T10:00"});
    for (key, value) in more.as_object().unwrap() {
        params[key] = value.clone();
    }
    assert!(holds(s, "calendar.new", &params), "{params}");
    s.mailbox.events.keys().copied().max().unwrap()
}

#[test]
fn what_a_command_would_leave_is_what_it_leaves() {
    let rules = [Value::Null, json!({"freq": "weekly"}), json!({"freq": "daily"}), json!({"freq": "monthly", "nth": 3, "byDay": ["fri"]})];
    let kinds = [json!({}), json!({"startZone": "Europe/Berlin"}), json!({"startZone": "Asia/Tokyo", "endZone": "UTC"}), json!({"allDay": true})];
    let changes = [
        json!({"title": "  Bring\r\nthe keys "}),
        json!({"start": "2026-10-16T14:00", "end": "2026-10-16T15:30"}),
        json!({"start": "2026-10-19T14:00", "end": "2026-10-19T15:30", "startZone": "Europe/Berlin", "endZone": null}),
        json!({"startZone": null, "endZone": null}),
        json!({"startZone": "America/Denver"}),
        json!({"allDay": true}),
        json!({"allDay": false}),
        json!({"recurrence": {"freq": "monthly"}}),
    ];
    let mut done = [0; 2];
    for here in ["UTC", "America/New_York", "Europe/Berlin"] {
        for (kind, rule) in kinds.iter().flat_map(|kind| rules.iter().map(move |rule| (kind, rule))) {
            let mut more = kind.clone();
            if !rule.is_null() {
                more["recurrence"] = rule.clone();
            }
            // All of it, and one on each side of the days the clocks change there and here.
            let days = [None, Some("2026-10-16"), Some("2026-10-30"), Some("2026-11-20")];
            for (day, change) in days.iter().flat_map(|day| changes.iter().map(move |change| (day, change))) {
                let mut s = session(here);
                let mut params = change.clone();
                params["id"] = json!(made(&mut s, &more));
                if let Some(day) = day {
                    params["scope"] = json!("occurrence");
                    params["occurrence"] = json!(day);
                }
                if holds(&mut s, "calendar.edit", &params) {
                    done[usize::from(day.is_some() && !rule.is_null())] += 1;
                }
            }
        }
    }
    assert!(done.iter().all(|n| *n > 200), "or this tries little: {done:?}");
}

/// The day a series ends on, and those it skips, go along when it is moved.
#[test]
fn a_series_that_is_moved_ends_and_skips_days_as_the_command_has_it() {
    let moves = [
        json!({"start": "2026-10-19T14:00", "end": "2026-10-19T15:30"}),
        json!({"start": "2026-10-23T09:00", "end": "2026-10-23T10:00"}),
        json!({"start": "2026-10-15T09:00", "end": "2026-10-15T10:00", "startZone": "Asia/Tokyo"}),
    ];
    for (here, change) in ["UTC", "America/New_York"].iter().flat_map(|here| moves.iter().map(move |change| (here, change))) {
        let mut s = session(here);
        let id = made(&mut s, &json!({"recurrence": {"freq": "weekly", "until": "2026-12-04"}}));
        s.run("calendar.delete", &json!({"id": id, "scope": "occurrence", "occurrence": "2026-11-06"})).unwrap();
        let before = s.mailbox.event(id).unwrap().clone();
        let mut params = change.clone();
        params["id"] = json!(id);
        assert!(holds(&mut s, "calendar.edit", &params), "{here} {change}");
        let after = s.mailbox.event(id).unwrap();
        let ends = |e: &Event| e.recurrence.as_ref().unwrap().until;
        assert!(before.exceptions.len() == 1 && ends(&before).is_some(), "{before:?}");
        assert!(ends(after) != ends(&before) && after.exceptions.len() == 1, "{here} {change}: {after:?}");
    }
}

/// Junk is an error, not a panic, and an event that isn't there is no event.
#[test]
fn what_makes_no_event_is_an_error() {
    let mut s = session("UTC");
    let id = made(&mut s, &json!({"recurrence": {"freq": "weekly"}}));
    for params in [
        json!({"id": 999_999}),
        json!({"id": "x"}),
        json!({"id": id, "start": "soon"}),
        json!({"id": id, "start": "2026-10-16T10:00", "end": "2026-10-16T09:00"}),
        json!({"id": id, "startZone": "Nowhere/Land"}),
        json!({"id": id, "scope": "some"}),
        json!({"id": id, "attendees": "nobody"}),
        json!({"id": id, "recurrence": "often"}),
    ] {
        assert!(left_by(&s, "calendar.edit", &params).is_err(), "{params}");
    }
    assert!(left_by(&s, "calendar.new", &json!({"title": "x", "end": "2020-01-01T00:00"})).is_err());
    // Days at the ends of the calendar.
    for day in ["0001-01-01", "9999-12-31"] {
        let _ = left_by(&s, "calendar.edit", &json!({"id": id, "scope": "occurrence", "occurrence": day, "startZone": "Asia/Tokyo"}));
        let _ = left_by(&s, "calendar.edit", &json!({"id": id, "start": day, "end": day, "allDay": true}));
    }
}
