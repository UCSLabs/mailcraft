// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Working hours of a day's own (#2831): kept, checked, and in effect for that day alone.
use mailcraft_model::FlagDue;
use serde_json::json;

use super::*;

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;

fn session() -> Session {
    Session::at(crate::sample::mailbox(NOW, 0), NOW, 0)
}

fn options(s: &mut Session, v: Value) -> Result<Value, String> {
    s.run("file.options", &v).map_err(|e| e.to_string())
}

#[test]
fn a_day_has_hours_of_its_own_and_the_others_the_usual_ones() {
    let mut s = session();
    options(&mut s, json!({"workHours": {"fri": ["08:30", "13:00"], "Saturday": ["10:00", "12:00"]}})).unwrap();
    let work = work_hours(&s);
    assert_eq!((work.on(Weekday::Thu), work.on(Weekday::Fri)), ((480, 1020), (510, 780)));
    assert_eq!((work.spans(Weekday::Fri), work.spans(Weekday::Sun)), (vec![(510, 780)], vec![]));
    // Saturday is no working day: its hours wait until it is one.
    assert_eq!((work.spans(Weekday::Sat), work.on(Weekday::Sat)), (vec![], (480, 1020)));
    options(&mut s, json!({"workDays": ["fri", "sat"]})).unwrap();
    assert_eq!(work_hours(&s).spans(Weekday::Sat), [(600, 720)]);
    let said = s.run("view.workHours", &json!({})).unwrap();
    assert_eq!((said["start"].clone(), said["hours"][0].clone()), (json!("08:00"), json!({"day": "Fri", "start": "08:30", "end": "13:00"})));
    // The usual hours change for the other days; the usual ones again, said or by null.
    options(&mut s, json!({"workDays": ["thu", "fri"], "workStart": 7, "workHours": {"sat": null}})).unwrap();
    let work = work_hours(&s);
    assert_eq!((work.on(Weekday::Thu), work.on(Weekday::Fri)), ((420, 1020), (510, 780)));
    options(&mut s, json!({"workHours": {"fri": ["07:00", "17:00"]}})).unwrap();
    assert!(s.prefs.day_hours.is_empty());
}

#[test]
fn hours_that_are_none_are_refused_and_change_nothing() {
    let mut s = session();
    options(&mut s, json!({"workHours": {"fri": ["08:30", "13:00"]}})).unwrap();
    let before = s.prefs.clone();
    for odd in [
        json!("fri"),
        json!([]),
        json!({"someday": null}),
        json!({"fri": ["13:00", "08:30"]}),
        json!({"fri": ["08:30", "08:30"]}),
        json!({"fri": ["08:30"]}),
        json!({"fri": [8, 13]}),
        json!({"fri": ["08:00", "12:00", "13:00", "17:00"]}),
        json!({"fri": "08:30"}),
        json!({"fri": ["08:30", "24:01"]}),
        json!({"mon": ["09:00", "10:00"], "fri": ["", ""]}),
    ] {
        assert!(options(&mut s, json!({"workStart": 9, "workHours": odd})).is_err(), "{odd}");
        assert_eq!(s.prefs, before, "{odd}");
    }
}

#[test]
fn they_are_kept_and_settings_from_before_or_by_hand_still_load() {
    let mut s = session();
    assert!(serde_json::to_value(&s.prefs).unwrap().get("dayHours").is_none());
    options(&mut s, json!({"workHours": {"fri": ["08:30", "24:00"]}})).unwrap();
    let saved = serde_json::to_value(&s.prefs).unwrap();
    assert_eq!(saved["dayHours"], json!([{"day": "Fri", "start": 510, "end": 1440}]));
    assert_eq!(serde_json::from_value::<crate::Prefs>(saved).unwrap(), s.prefs);
    s.prefs.day_hours = vec![DayHours { day: Weekday::Mon, start: 900, end: 60 }, DayHours { day: Weekday::Tue, start: 0, end: u16::MAX }];
    let work = work_hours(&s);
    assert_eq!((work.on(Weekday::Mon), work.on(Weekday::Tue)), ((480, 1020), (480, 1020)));
}

#[test]
fn a_new_appointment_starts_when_that_day_does() {
    let mut s = session();
    options(&mut s, json!({"workHours": {"fri": ["09:30", "13:00"]}})).unwrap();
    for (day, start) in [("2026-10-15", "08:00"), ("2026-10-16", "09:30"), ("2026-10-17", "08:00")] {
        s.run("view.goToDate", &json!({"date": day})).unwrap();
        let id = s.run("calendar.new", &json!({"title": day})).unwrap()["id"].as_u64().unwrap();
        assert_eq!(s.mailbox.event(id).unwrap().start.time_short(false), start, "{day}");
    }
}

/// The mailbox's hours are those of its own zone: here they may run past midnight, or be on
/// the day before.
#[test]
fn hours_from_far_away_go_on_after_midnight() {
    let mut s = session();
    let email = s.mailbox.accounts.first().unwrap().email.clone();
    let theirs = |s: &mut Session, offset: i32| {
        let days = vec![Weekday::Mon, Weekday::Fri];
        s.prefs.mailbox_hours = Some(MailboxHours { email: email.clone(), days, start: 480, end: 1020, offset: Some(offset), ..Default::default() });
        (work_hours(s), s.run("view.workHours", &json!({})).unwrap()["hours"][0].clone())
    };
    // Ten hours behind: eight to five there is 18:00 to 3:00 here.
    let (work, said) = theirs(&mut s, -600);
    assert_eq!((work.spans(Weekday::Mon), work.spans(Weekday::Tue)), (vec![(1080, 1440)], vec![(0, 180)]));
    assert_eq!((work.spans(Weekday::Fri), work.spans(Weekday::Sat), work.on(Weekday::Mon)), (vec![(1080, 1440)], vec![(0, 180)], (1080, 1440)));
    assert_eq!((work.days, said), (vec![Weekday::Mon, Weekday::Fri], json!({"day": "Mon", "start": "18:00", "end": "03:00"})));
    // The Work Week has the nights in it that the last days run into.
    s.run("view.workWeek", &json!({})).unwrap();
    let (from, to) = crate::cmd::view::calendar_range(&s);
    assert_eq!((from.iso(), to.iso()), ("2026-10-12".to_string(), "2026-10-17".to_string()));
    // What starts with the working day goes by the hours in effect.
    assert_eq!(day_start(&s, Date::new(2026, 10, 16).unwrap()).time_short(false), "18:00");
    s.prefs.own_work_hours = true;
    assert_eq!(day_start(&s, Date::new(2026, 10, 16).unwrap()).time_short(false), "08:00");
    s.prefs.own_work_hours = false;
    // Ten hours ahead: from 22:00 the evening before to 7:00.
    let (work, _) = theirs(&mut s, 600);
    assert_eq!(work.days, [Weekday::Thu, Weekday::Sun]);
    assert_eq!((work.spans(Weekday::Sun), work.spans(Weekday::Mon)), (vec![(1320, 1440)], vec![(0, 420)]));
    // Friday's work here is the morning's, and what goes by the day goes there.
    let friday = Date::new(2026, 10, 16).unwrap();
    assert_eq!((work.on(Weekday::Fri), work.on(Weekday::Sun)), ((0, 420), (1320, 1440)));
    assert_eq!((day_start(&s, friday).time_short(false), day_end(&s, friday).time_short(false)), ("00:00".into(), "07:00".into()));
}

/// A mailbox's hours are by its own zone's clock as it is on the day meant, not as it is today.
#[test]
fn hours_from_another_zone_follow_its_clock() {
    // Friday 2026-12-18 12:00 UTC: Berlin is an hour ahead, and two in June.
    let now = 1_797_595_200;
    let mut s = Session::at(crate::sample::mailbox(now, 0), now, 0);
    let email = s.mailbox.accounts.first().unwrap().email.clone();
    s.prefs.mailbox_hours =
        Some(MailboxHours { email, days: vec![Weekday::Fri], start: 480, end: 1020, zone: "Europe/Berlin".into(), ..Default::default() });
    let id = s.mailbox.messages.keys().next().copied().unwrap();
    for (day, start, end) in [("2027-01-15", "07:00", "16:00"), ("2027-06-18", "06:00", "15:00")] {
        s.run("view.goToDate", &json!({"date": day})).unwrap();
        let made = s.run("calendar.new", &json!({"title": day})).unwrap()["id"].as_u64().unwrap();
        assert_eq!(s.mailbox.event(made).unwrap().start.time_short(false), start, "{day}");
        s.run("mail.flag", &json!({"ids": [id], "due": day})).unwrap();
        assert_eq!(s.wall_at(s.mailbox.message(id).unwrap().flag_due.unwrap()).time_short(false), end, "{day}");
    }
}

/// Work that starts just before midnight starts then, not at the last half hour.
#[test]
fn a_very_late_start_is_kept() {
    let mut s = session();
    options(&mut s, json!({"workHours": {"fri": ["23:45", "24:00"]}})).unwrap();
    assert_eq!(day_start(&s, Date::new(2026, 10, 16).unwrap()).iso(), "2026-10-16T23:45:00");
    s.run("view.goToDate", &json!({"date": "2026-10-16"})).unwrap();
    let id = s.run("calendar.new", &json!({"title": "Late"})).unwrap()["id"].as_u64().unwrap();
    let e = s.mailbox.event(id).unwrap();
    assert_eq!((e.start.iso().as_str(), e.end.iso().as_str()), ("2026-10-16T23:45:00", "2026-10-17T00:15:00"));
}

/// Follow Up and a rule's flag fall due when work ends on that day.
#[test]
fn a_flag_falls_due_at_the_end_of_its_own_day() {
    let mut s = session();
    options(&mut s, json!({"workHours": {"thu": ["08:00", "13:30"], "fri": ["08:00", "24:00"]}})).unwrap();
    let id = s.mailbox.messages.keys().next().copied().unwrap();
    for (day, due) in [("2026-10-14", "17:00"), ("2026-10-15", "13:30"), ("2026-10-16", "23:59")] {
        s.run("mail.flag", &json!({"ids": [id], "due": day})).unwrap();
        let at = s.mailbox.message(id).unwrap().flag_due.unwrap();
        assert_eq!((s.wall_at(at).date.iso(), s.wall_at(at).time_short(false)), (day.to_string(), due.to_string()));
        if day == "2026-10-15" {
            assert_eq!(FlagDue::Tomorrow.due(&s.rule_clock()), Some(at));
        }
    }
}

/// The end of the day is by the clock of the day it is due on, not by today's.
#[test]
fn a_flag_due_after_the_clocks_change_stays_on_its_day() {
    // Friday 2026-12-18 12:00 in Berlin, an hour ahead of UTC; in June it is two.
    let now = 1_797_591_600;
    let mut s = Session::in_zone(crate::sample::mailbox(now, 60), now, mailcraft_time::Zone::named("Europe/Berlin").unwrap());
    options(&mut s, json!({"workHours": {"fri": ["08:00", "24:00"]}})).unwrap();
    let id = s.mailbox.messages.keys().next().copied().unwrap();
    s.run("mail.flag", &json!({"ids": [id], "due": "2027-06-18"})).unwrap();
    let at = s.wall_at(s.mailbox.message(id).unwrap().flag_due.unwrap());
    assert_eq!((at.date.iso(), at.time_short(false)), ("2027-06-18".to_string(), "23:59".to_string()));
}

/// Next week's Friday can be on the other side of a clock change from this week's.
#[test]
fn a_rules_flag_for_next_week_goes_by_that_friday() {
    // Monday 2027-03-22 12:00 UTC; Berlin's clocks change on the Sunday after.
    let now = 1_805_716_800;
    let mut s = Session::at(crate::sample::mailbox(now, 0), now, 0);
    let email = s.mailbox.accounts.first().unwrap().email.clone();
    s.prefs.mailbox_hours =
        Some(MailboxHours { email, days: vec![Weekday::Fri], start: 480, end: 1020, zone: "Europe/Berlin".into(), ..Default::default() });
    let id = s.mailbox.messages.keys().next().copied().unwrap();
    for (due, day, end) in [(FlagDue::ThisWeek, "2027-03-26", "16:00"), (FlagDue::NextWeek, "2027-04-02", "15:00")] {
        let at = due.due(&s.rule_clock()).unwrap();
        assert_eq!((s.wall_at(at).date.iso(), s.wall_at(at).time_short(false)), (day.to_string(), end.to_string()));
        s.run("mail.flag", &json!({"ids": [id], "due": day})).unwrap();
        assert_eq!(s.mailbox.message(id).unwrap().flag_due, Some(at), "{day}");
    }
}

/// Work that goes on over the night the clocks change starts by the clock before it and ends by
/// the one after.
#[test]
fn hours_over_a_clock_change_start_and_end_by_the_clock_of_then() {
    let now = 1_805_716_800;
    let mut s = Session::in_zone(crate::sample::mailbox(now, 60), now, mailcraft_time::Zone::named("Europe/Berlin").unwrap());
    let email = s.mailbox.accounts.first().unwrap().email.clone();
    // Saturday's 16:00 to 21:00, seven hours behind UTC, is 23:00 to 4:00 there.
    let (days, saturday) = (vec![Weekday::Sat], Date::new(2027, 3, 27).unwrap());
    s.prefs.mailbox_hours = Some(MailboxHours { email, days, start: 16 * 60, end: 21 * 60, offset: Some(-7 * 60), ..Default::default() });
    // Midnight to five in winter, midnight to six over the change, one to six in summer.
    for (sunday, hours) in [(-6, (0, 300)), (1, (0, 360)), (8, (60, 360))] {
        let day = saturday.add_days(sunday);
        let work = work_hours_on(&s, day);
        assert_eq!((work.on(Weekday::Sun), work.days.clone()), (hours, vec![Weekday::Sun]), "{sunday}");
        assert_eq!(i64::from(day_start(&s, day).minutes_of_day()), hours.0);
    }
}

/// Work that starts in the evening begins then, however long the night before's goes on.
#[test]
fn a_day_begins_with_its_own_work() {
    let mut s = session();
    let email = s.mailbox.accounts.first().unwrap().email.clone();
    s.prefs.mailbox_hours =
        Some(MailboxHours { email, days: vec![Weekday::Sun, Weekday::Mon], start: 480, end: 1080, offset: Some(-720), ..Default::default() });
    let work = work_hours(&s);
    assert_eq!((work.begins_on(Weekday::Mon), work.begins_on(Weekday::Tue)), (Some(1200), None));
    assert_eq!((work.on(Weekday::Mon), work.spans(Weekday::Tue)), ((0, 360), vec![(0, 360)]));
}

/// Berlin on a day of October 2027, whose clocks are put back on Sunday the 31st, with a mailbox
/// that works from `start` to `end` by UTC on `days`.
fn berlin(days: &[Weekday], start: u16, end: u16) -> Session {
    // Friday 2027-10-29 12:00 UTC.
    let now = 1_824_811_200;
    let mut s = Session::in_zone(crate::sample::mailbox(now, 0), now, mailcraft_time::Zone::named("Europe/Berlin").unwrap());
    let email = s.mailbox.accounts.first().unwrap().email.clone();
    s.prefs.mailbox_hours = Some(MailboxHours { email, days: days.to_vec(), start, end, zone: "UTC".into(), ..Default::default() });
    s
}

/// Where the clocks are put back during work, the hour shown twice is worked as often as it is.
#[test]
fn work_goes_on_while_the_clocks_are_put_back() {
    let sunday = Date::new(2027, 10, 31).unwrap();
    // 00:45 to 01:15 UTC is 02:45 to 03:00, then 02:00 to 02:15; to 01:50 it is up to 02:50 again.
    for (start, end, spans) in [
        (45, 75, vec![(120, 135), (165, 180)]),
        (45, 110, vec![(120, 180)]),
        (45, 180, vec![(120, 240)]),
        (0, 30, vec![(120, 150)]),
        (0, 180, vec![(120, 240)]),
        (60, 90, vec![(120, 150)]),
        (480, 1020, vec![(540, 1080)]),
    ] {
        let s = berlin(&[Weekday::Sun], start, end);
        assert_eq!(work_hours_on(&s, sunday).spans(Weekday::Sun), spans, "{start} {end}");
    }
    // In the mailbox's own zone they are the hours it says.
    let mut s = berlin(&[Weekday::Sun], 150, 210);
    s.prefs.mailbox_hours.as_mut().unwrap().zone = "Europe/Berlin".into();
    assert_eq!(work_hours_on(&s, sunday).spans(Weekday::Sun), [(150, 210)]);
}

/// Work from a quarter past midnight to midnight can touch three days here, when the clocks go on
/// meanwhile: each has its part.
#[test]
fn a_days_hours_can_touch_three_days_here() {
    use Weekday::{Mon, Sat, Sun, Tue};
    // St. John's is half an hour ahead of UTC-3 in summer and half an hour behind it in winter.
    let sunday = Date::new(2027, 3, 14).unwrap();
    let now = 1_805_025_600;
    let mut s = Session::in_zone(crate::sample::mailbox(now, 0), now, mailcraft_time::Zone::named("America/St_Johns").unwrap());
    let email = s.mailbox.accounts.first().unwrap().email.clone();
    s.prefs.mailbox_hours = Some(MailboxHours { email, days: vec![Sun], start: 15, end: 1440, offset: Some(-180), ..Default::default() });
    let work = work_hours_on(&s, sunday);
    assert_eq!([Sat, Sun, Mon, Tue].map(|day| work.spans(day)), [vec![(1425, 1440)], vec![(0, 1440)], vec![(0, 30)], vec![]]);
    assert_eq!(work.worked().len(), 3);
    // Said day by day: "00:30" as the end of Saturday's would be Sunday's.
    let said = s.run("view.workHours", &json!({})).unwrap()["hours"].clone();
    let part = |day: &str, start: &str, end: &str| json!({"day": day, "start": start, "end": end});
    assert_eq!(said, json!([part("Sat", "23:45", "24:00"), part("Sun", "00:00", "24:00"), part("Mon", "00:00", "00:30")]));
}

/// A Work Week shows the days worked in it, not those of the days around the date.
#[test]
fn a_work_week_goes_by_its_own_dates() {
    use Weekday::{Fri, Mon, Sun, Thu, Tue, Wed};
    // 22:30 UTC is half past midnight the next day, and the same evening once the clocks are back.
    let mut s = berlin(&[Sun, Mon, Tue, Wed, Thu, Fri], 1350, 1380);
    s.prefs.week_start = Mon;
    for day in 25..=31 {
        s.run("view.goToDate", &json!({"date": format!("2027-10-{day}")})).unwrap();
        s.run("view.workWeek", &json!({})).unwrap();
        let (from, to) = crate::cmd::view::calendar_range(&s);
        assert_eq!((from.iso(), to.iso()), ("2027-10-25".to_string(), "2027-10-31".to_string()), "{day}");
    }
}

/// An agent reads whose working hours count; which ones do is the owner's to say.
#[test]
fn an_agent_asks_before_it_changes_whose_hours_count() {
    use crate::agent::{Access, Class, Verdict, check, classify};
    let s = session();
    // (The question is put, not refused.)
    assert!(matches!(check(&s, "view.workHours", &json!({"own": true}), &[]), Verdict::Ask(..)));
    for params in [json!({}), json!({"own": null})] {
        assert_eq!(classify(&s, "view.workHours", &params), Access::Safe, "{params}");
    }
    for params in [json!({"own": true}), json!({"own": false}), json!({"own": "yes"})] {
        assert_eq!(classify(&s, "view.workHours", &params), Access::Owner(Class::Settings), "{params}");
    }
}

/// The ends of a rule's days are counted from the same moment as the days are.
#[test]
fn a_rules_clock_is_of_one_day() {
    let mut s = session();
    options(&mut s, json!({"workHours": {"thu": ["08:00", "13:30"], "fri": ["08:00", "15:00"]}})).unwrap();
    let thursday = Date::new(2026, 10, 15).unwrap();
    assert_eq!(flag_ends(&s, thursday), [810, 900, 900, 900]);
    assert_eq!(flag_ends(&s, thursday.add_days(1)), [900, 1020, 900, 900]);
}
