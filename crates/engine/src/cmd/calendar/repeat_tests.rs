// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A series that came from a calendar document counts its days as RFC 5545 does. What is changed of
//! it here, by a form or a program that knows nothing of that, leaves it on the same days.

use mailcraft_model::Id;
use mailcraft_time::{Date, DateTime, Timestamp, Weekday};
use serde_json::{Value, json};

use crate::Session;

fn d(y: i32, m: u8, day: u8) -> Date {
    Date::new(y, m, day).unwrap()
}

fn session() -> Session {
    let now: Timestamp = DateTime::at_midnight(d(2026, 12, 1)).to_timestamp(0);
    Session::at(crate::sample::mailbox(now, 0), now, 0)
}

/// The series of a document with these lines, in the mailbox.
fn series(s: &mut Session, start: &str, rule: &str) -> Id {
    let text =
        format!("BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:rent@example.org\nSUMMARY:Rent\nDTSTART:{start}\nRRULE:{rule}\nEND:VEVENT\nEND:VCALENDAR\n");
    let mut event = mailcraft_ical::parse(&text, &|_| 0).events.remove(0);
    (event.id, event.calendar) = (900_001, s.mailbox.calendars[0].id);
    s.mailbox.events.insert(event.id, event.into());
    900_001
}

fn days(s: &Session, id: Id) -> Vec<String> {
    let all = s.mailbox.event(id).unwrap().occurrences_in(d(2027, 1, 1), d(2027, 12, 31), &|_| 0);
    all.into_iter().map(|o| o.start.date.iso()).collect()
}

#[test]
fn a_changed_detail_leaves_a_series_on_its_days() {
    let cases: [(&str, &str, Value, &[&str]); 3] = [
        (
            "20270131T090000",
            "FREQ=MONTHLY;COUNT=3",
            json!({"freq": "monthly", "interval": 1, "count": 3}),
            &["2027-01-31", "2027-03-31", "2027-05-31"],
        ),
        (
            "20270105T090000",
            "FREQ=WEEKLY;INTERVAL=2;COUNT=3;BYDAY=TU,SU;WKST=SU",
            json!({"freq": "weekly", "interval": 2, "byDay": ["tue", "sun"], "count": 3}),
            &["2027-01-05", "2027-01-17", "2027-01-19"],
        ),
        (
            "20270105T090000",
            "FREQ=WEEKLY;COUNT=3;BYDAY=MO",
            json!({"freq": "weekly", "interval": 1, "byDay": ["mon"], "count": 3}),
            &["2027-01-05", "2027-01-11", "2027-01-18"],
        ),
    ];
    for (start, rule, as_the_form_says, on) in cases {
        let mut s = session();
        let id = series(&mut s, start, rule);
        assert_eq!(days(&s, id), on, "{rule}");
        s.run("calendar.edit", &json!({"id": id, "title": "Rent, new", "location": "Bank", "recurrence": as_the_form_says})).unwrap();
        assert_eq!(days(&s, id), on, "{rule}: as the form says it");
        // As it is saved with the mailbox, too.
        let saved = serde_json::to_string(s.mailbox.event(id).unwrap()).unwrap();
        let back: mailcraft_model::Event = serde_json::from_str(&saved).unwrap();
        assert_eq!(&back, s.mailbox.event(id).unwrap(), "{saved}");
    }
}

#[test]
fn how_a_series_counts_its_days_can_be_said() {
    let mut s = session();
    let id = series(&mut s, "20270131T090000", "FREQ=MONTHLY;COUNT=3");
    let last_days = ["2027-01-31", "2027-02-28", "2027-03-31"];
    s.run("calendar.edit", &json!({"id": id, "recurrence": {"freq": "monthly", "count": 3, "skipShortMonths": false}})).unwrap();
    assert_eq!(days(&s, id), last_days);
    // A series made here has the last days, unless it is said otherwise.
    let made = |s: &mut Session, rule: Value| {
        s.run("calendar.new", &json!({"title": "Rent", "start": "2027-01-31T09:00", "recurrence": rule})).unwrap()["id"].as_u64().unwrap()
    };
    let id = made(&mut s, json!({"freq": "monthly", "count": 3}));
    assert_eq!(days(&s, id), last_days);
    let id = made(&mut s, json!({"freq": "monthly", "count": 3, "skipShortMonths": true}));
    assert_eq!(days(&s, id), ["2027-01-31", "2027-03-31", "2027-05-31"]);
    // 2027-01-31 is a Sunday: with weeks from Sunday, the Tuesday after it is in its week.
    let weekly = |start: &str| json!({"freq": "weekly", "interval": 2, "byDay": ["sun", "tue"], "count": 3, "weekStart": start});
    let id = made(&mut s, weekly("sun"));
    assert_eq!(days(&s, id), ["2027-01-31", "2027-02-02", "2027-02-14"]);
    let id = made(&mut s, weekly("mon"));
    assert_eq!(days(&s, id), ["2027-01-31", "2027-02-09", "2027-02-14"]);
    let id = made(&mut s, json!({"freq": "weekly", "byDay": ["mon"], "count": 2, "startCounts": true}));
    assert_eq!(days(&s, id), ["2027-01-31", "2027-02-01"]);
    assert!(s.run("calendar.edit", &json!({"id": id, "recurrence": weekly("noday")})).is_err());
}

/// Nobody says which day the weeks of every other week are counted from: those of a new series are the
/// weeks the calendar shows, and those of one that is there stay as they are where its days hang on
/// them (#3659).
#[test]
fn every_other_week_is_counted_in_the_owners_weeks() {
    let mut s = session();
    let make = |s: &mut Session, start: &str, rule: Value| {
        s.run("calendar.new", &json!({"title": "Watering", "start": start, "recurrence": rule})).unwrap()["id"].as_u64().unwrap()
    };
    let edit = |s: &mut Session, id: Id, rule: Value| {
        s.run("calendar.edit", &json!({"id": id, "scope": "series", "recurrence": rule})).unwrap();
    };
    let weeks = |s: &Session, id: Id| s.mailbox.event(id).unwrap().recurrence.as_ref().unwrap().week_start;
    let rule = |interval: u32, days: Value| json!({"freq": "weekly", "interval": interval, "byDay": days, "count": 4});
    let sunday = "2027-01-31T09:00";
    let (together, apart) = (["2027-01-31", "2027-02-02", "2027-02-14", "2027-02-16"], ["2027-01-31", "2027-02-09", "2027-02-14", "2027-02-23"]);
    s.run("file.options", &json!({"weekStart": "sun"})).unwrap();
    let from_sunday = make(&mut s, sunday, rule(2, json!(["sun", "tue"])));
    assert_eq!((days(&s, from_sunday), weeks(&s, from_sunday)), (together.map(String::from).to_vec(), Weekday::Sun));
    // Where the days don't hang on it, nothing is said of it: every week, one day, days on one side.
    for (start, plain) in [
        (sunday, rule(1, json!(["sun", "tue"]))),
        (sunday, rule(2, json!(["sun"]))),
        ("2027-02-01T09:00", rule(2, json!(["mon", "fri"]))),
        (sunday, json!({"freq": "monthly", "count": 4})),
        (sunday, json!({"freq": "daily", "interval": 2, "count": 4})),
    ] {
        let id = make(&mut s, start, plain);
        assert_eq!(weeks(&s, id), Weekday::Mon);
    }
    // It starts on a Sunday that isn't one of its days: the Tuesday two days later is in its week.
    let off = make(&mut s, sunday, rule(2, json!(["tue"])));
    assert_eq!(days(&s, off).first().map(String::as_str), Some("2027-02-02"));

    // The weeks start on Monday now: a new one is counted so, and the one from before stays.
    s.run("file.options", &json!({"weekStart": "mon"})).unwrap();
    let from_monday = make(&mut s, sunday, rule(2, json!(["sun", "tue"])));
    assert_eq!((days(&s, from_monday), weeks(&s, from_monday)), (apart.map(String::from).to_vec(), Weekday::Mon));
    edit(&mut s, from_sunday, rule(2, json!(["sun", "tue"])));
    assert_eq!(days(&s, from_sunday), together);
    s.run("file.options", &json!({"weekStart": "sun"})).unwrap();
    edit(&mut s, from_monday, rule(2, json!(["sun", "tue"])));
    assert_eq!(days(&s, from_monday), apart);
    edit(&mut s, from_monday, rule(2, json!(["sun", "tue", "wed"])));
    assert_eq!((days(&s, from_monday)[1].as_str(), weeks(&s, from_monday)), ("2027-02-09", Weekday::Mon));
    // One that was on every week, or by the month, says nothing about the weeks of every other one.
    for before in [rule(1, json!(["sun", "tue"])), json!({"freq": "monthly", "count": 4})] {
        let id = make(&mut s, sunday, before);
        edit(&mut s, id, rule(2, json!(["sun", "tue"])));
        assert_eq!(days(&s, id), together);
    }
    // What a server's rule says of the weeks where nothing hangs on it stays as well: it is the same
    // rule, and nothing is to be sent of it.
    let id = make(&mut s, sunday, rule(1, json!(["sun", "tue"])));
    s.mailbox.events.get_mut(&id).map(std::sync::Arc::make_mut).unwrap().recurrence.as_mut().unwrap().week_start = Weekday::Sat;
    let before = s.mailbox.event(id).unwrap().recurrence.clone();
    edit(&mut s, id, rule(1, json!(["sun", "tue"])));
    assert_eq!(s.mailbox.event(id).unwrap().recurrence, before);
    // The start of a series by another zone's clock is its day there: 23:00 on Sunday in Chicago is
    // Monday here.
    let abroad = json!({"title": "Call", "start": "2027-01-31T23:00", "startZone": "America/Chicago", "recurrence": rule(2, json!(["sun", "tue"]))});
    let id = s.run("calendar.new", &abroad).unwrap()["id"].as_u64().unwrap();
    assert_eq!((days(&s, id), weeks(&s, id)), (["2027-02-01", "2027-02-03", "2027-02-15", "2027-02-17"].map(String::from).to_vec(), Weekday::Sun));
}

/// The same for a to-do, whose series goes on when only its end is another.
#[test]
fn a_to_do_every_other_week_is_counted_in_the_owners_weeks() {
    let mut s = session();
    s.run("file.options", &json!({"weekStart": "sun"})).unwrap();
    let rule = |count: u32| json!({"freq": "weekly", "interval": 2, "byDay": ["sun", "tue"], "count": count});
    let made = s.run("tasks.new", &json!({"title": "Water", "due": "2027-01-31", "recurrence": rule(4)})).unwrap();
    let id = made["id"].as_u64().unwrap();
    let next = s.run("tasks.complete", &json!({"id": id})).unwrap()["next"].as_u64().unwrap();
    let repeat = |s: &Session, id: Id| s.mailbox.task(id).unwrap().repeat.clone().unwrap();
    assert_eq!((repeat(&s, next).day, repeat(&s, next).rule.week_start), (d(2027, 2, 2), Weekday::Sun));
    s.run("file.options", &json!({"weekStart": "mon"})).unwrap();
    s.run("tasks.edit", &json!({"id": next, "recurrence": rule(9)})).unwrap();
    let on = repeat(&s, next);
    assert_eq!((on.first, on.day, on.rule.count, on.rule.week_start), (d(2027, 1, 31), d(2027, 2, 2), Some(9), Weekday::Sun));
    // One of them put off to a Sunday: with another end alone, the series goes on from there all the
    // same.
    s.run("file.options", &json!({"weekStart": "sun"})).unwrap();
    let tuesdays = |count: u32| json!({"freq": "weekly", "interval": 2, "byDay": ["tue"], "count": count});
    let made = s.run("tasks.new", &json!({"title": "Compost", "due": "2027-02-02", "recurrence": tuesdays(4)})).unwrap();
    let id = made["id"].as_u64().unwrap();
    s.run("tasks.edit", &json!({"id": id, "due": "2027-02-07"})).unwrap();
    s.run("tasks.edit", &json!({"id": id, "recurrence": tuesdays(9)})).unwrap();
    let on = repeat(&s, id);
    assert_eq!((on.first, on.rule.count, s.mailbox.task(id).unwrap().due), (d(2027, 2, 2), Some(9), Some(d(2027, 2, 7))));
    // One that doesn't name its day, on every week: it goes on too, whatever the owner's weeks are.
    let weekly = |count: u32| json!({"freq": "weekly", "count": count});
    s.run("file.options", &json!({"weekStart": "sun"})).unwrap();
    let id = s.run("tasks.new", &json!({"title": "Bins", "due": "2027-02-02", "recurrence": weekly(4)})).unwrap()["id"].as_u64().unwrap();
    let next = s.run("tasks.complete", &json!({"id": id})).unwrap()["next"].as_u64().unwrap();
    s.run("tasks.edit", &json!({"id": next, "recurrence": {"freq": "weekly", "byDay": ["tue"], "count": 9}})).unwrap();
    let on = repeat(&s, next);
    assert_eq!((on.first, on.day, on.rule.week_start), (d(2027, 2, 2), d(2027, 2, 9), Weekday::Mon));
}

/// A part of a series' days is one until the owner says other days: no server is given it as the
/// series.
#[test]
fn a_series_kept_in_part_stays_so_until_it_is_given_other_days() {
    let mut s = session();
    let id = series(&mut s, "20270101T090000", "FREQ=MONTHLY;BYMONTHDAY=1,15");
    let rule = |s: &Session| s.mailbox.event(id).unwrap().recurrence.clone().unwrap();
    let first = d(2027, 1, 1);
    s.run("calendar.edit", &json!({"id": id, "title": "Rent, new", "recurrence": {"freq": "monthly", "interval": 1}})).unwrap();
    assert!(rule(&s).partly && !rule(&s).as_outlook_counts(first));
    s.run("calendar.edit", &json!({"id": id, "recurrence": {"freq": "monthly", "interval": 2}})).unwrap();
    assert!(!rule(&s).partly && rule(&s).as_outlook_counts(first));
}

/// An opened file says which of its events aren't on all their days, and in which way.
#[test]
fn an_opened_file_says_what_of_it_cannot_be_kept() {
    let mut s = session();
    let event = |title: &str, rule: &str| {
        format!("BEGIN:VEVENT\nUID:{title}@example.org\nSUMMARY:{title}\nDTSTART:20270101T090000\nRRULE:{rule}\nEND:VEVENT\n")
    };
    let events = [
        event("Rent", "FREQ=MONTHLY;BYMONTHDAY=1,15"),
        event("Tax", "FREQ=YEARLY;BYYEARDAY=1,100"),
        event("Club", "FREQ=WEEKLY"),
        event("", "FREQ=HOURLY"),
    ];
    let said = crate::io::import(&mut s, "home.ics", format!("BEGIN:VCALENDAR\n{}END:VCALENDAR\n", events.concat()).as_bytes(), None).unwrap();
    let lines = [
        "Tax, (No title): shown on the first day only. How it repeats can't be kept.",
        "Rent: shown on some of its days only. How it repeats can't be kept.",
    ];
    assert_eq!((said["events"].as_u64(), said["messages"].clone()), (Some(4), json!(lines)));
}
