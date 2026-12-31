// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File › Options › Calendar: the working days and each one's hours (#2831), and what the
//! calendar and the dialogs make of them.

use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use mailcraft_engine::cmd::calendar_settings::{MailboxHours, work_hours};
use mailcraft_time::Weekday;
use serde_json::json;

use crate::people_view::testing::{self, Window};

fn options_window() -> Window {
    let mut w = testing::window("view.mail");
    w.state_mut().execute("ui.backstage", json!({"value": true, "page": "options"})).unwrap();
    w.run_steps(5);
    w
}

fn shot(w: &mut Window, name: &str) {
    if let Ok(dir) = std::env::var("MAILCRAFT_SHOTS_DIR") {
        w.render().unwrap().save(std::path::Path::new(&dir).join(format!("{name}.png"))).unwrap();
    }
}

fn tick(w: &mut Window, day: &str) {
    w.get_by_role_and_label(Role::CheckBox, day).scroll_to_me();
    w.run_steps(4);
    w.get_by_role_and_label(Role::CheckBox, day).click();
    w.run_steps(4);
}

#[test]
fn a_day_is_ticked_and_given_its_own_hours() {
    let mut w = options_window();
    tick(&mut w, tl!("Saturday"));
    assert!(w.state().session.prefs.work_days.contains(&Weekday::Sat));
    shot(&mut w, "work-days");
    let start = format!("{}: {}", tl!("Saturday"), tl!("Start"));
    w.get_by_role_and_label(Role::ComboBox, &start).click();
    w.run_steps(4);
    let half_past_nine = crate::dates::time(9, 30, w.state().session.prefs.twelve_hour);
    w.get_by_role_and_label(Role::Button, &half_past_nine).click_accesskit();
    w.run_steps(4);
    let work = work_hours(&w.state().session);
    assert_eq!((work.on(Weekday::Sat), work.on(Weekday::Fri)), ((570, 1020), (480, 1020)));
    // Off again: no hours to choose, and they are kept for when it is ticked once more.
    tick(&mut w, tl!("Saturday"));
    let session = &w.state().session;
    assert_eq!((work_hours(session).spans(Weekday::Sat), session.prefs.day_hours.len()), (vec![], 1));
}

#[test]
fn the_last_working_day_stays() {
    let mut w = options_window();
    w.state_mut().execute("file.options", json!({"workDays": ["wed"]})).unwrap();
    w.run_steps(4);
    tick(&mut w, tl!("Wednesday"));
    assert_eq!(w.state().session.prefs.work_days, [Weekday::Wed]);
}

#[test]
fn a_day_ends_at_24_and_not_at_the_time_it_begins() {
    let mut w = options_window();
    let end = format!("{}: {}", tl!("Friday"), tl!("End"));
    for (twelve, said) in [(false, "24:00"), (true, "12:00 AM")] {
        w.state_mut().execute("file.options", json!({"twelveHour": twelve, "workEnd": 24, "workHours": {"fri": ["08:00", "24:00"]}})).unwrap();
        w.run_steps(4);
        assert_eq!(w.get_by_role_and_label(Role::ComboBox, &end).value().as_deref(), Some(said));
        assert_eq!(crate::dates::day_minutes(24 * 60, twelve), said);
        // The usual hours above say it the same way, and none says the day's beginning.
        let ends: Vec<_> = w.query_all_by_role(Role::ComboBox).filter_map(|field| field.value()).collect();
        assert!(ends.iter().filter(|field| *field == said).count() >= 2 && !ends.iter().any(|field| field == "00:00"), "{ends:?}");
    }
    assert_eq!((crate::dates::day_minutes(0, false), crate::dates::day_minutes(20 * 60, false)), ("00:00".into(), "20:00".into()));
}

/// So does the line that says what the mailbox has.
#[test]
fn a_mailbox_whose_day_ends_at_midnight_says_24() {
    let mut w = options_window();
    let session = &mut w.state_mut().session;
    let email = session.mailbox.accounts.first().unwrap().email.clone();
    session.prefs.mailbox_hours = Some(MailboxHours { email, days: vec![Weekday::Mon], start: 480, end: 1440, ..Default::default() });
    w.state_mut().execute("file.options", json!({"twelveHour": false})).unwrap();
    w.run_steps(4);
    assert!(w.query_by_label_contains("08:00 – 24:00").is_some());
}

/// Hours nobody would set, as a settings file can have them, still draw.
#[test]
fn odd_settings_are_drawn() {
    let mut w = options_window();
    for (start, end) in [(200, 3), (255, 255), (0, 0), (24, 24), (23, 255)] {
        let prefs = &mut w.state_mut().session.prefs;
        (prefs.work_start, prefs.work_end) = (start, end);
        w.run_steps(3);
    }
    w.state_mut().session.prefs.work_days.clear();
    w.run_steps(3);
}

#[test]
fn the_calendar_shows_each_days_hours() {
    let mut w = testing::window("view.week");
    w.state_mut().execute("file.options", json!({"workHours": {"fri": ["10:30", "13:00"], "mon": ["06:00", "12:00"]}})).unwrap();
    w.run_steps(5);
    // Drawn as working time, a day after the other: Monday, Tuesday, (today has its own colour,)
    // Thursday and Friday.
    let surface = crate::theme::Tokens::get(&w.ctx).surface;
    let lit: Vec<f32> = w
        .output()
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Rect(r) if r.fill == surface => Some(r.rect.height()),
            _ => None,
        })
        .collect();
    let hours = |days: &[f32]| days.iter().zip([6.0, 9.0, 9.0, 2.5]).all(|(h, want)| (h / days[1] * 9.0 - want).abs() < 0.01);
    assert!(lit.windows(4).any(hours), "{lit:?}");
    shot(&mut w, "work-days-week");
    w.state_mut().execute("ui.theme", json!({"value": "dark"})).unwrap();
    w.run_steps(5);
    shot(&mut w, "work-days-week-dark");
}

/// The day that only the night of the day before runs into opens on that night's work.
#[test]
fn the_day_after_a_late_one_opens_at_midnight() {
    // The hours written beside the grid that are in sight, on a day and on its week.
    let hours_of = |days: Vec<Weekday>, end: u16, view: &str, day: &str| -> Vec<String> {
        let mut w = testing::window("view.month");
        let email = w.state().session.mailbox.accounts.first().unwrap().email.clone();
        // Monday's eight to five, ten hours behind, is 18:00 to 3:00 here.
        let theirs = MailboxHours { email, days, start: 480, end, offset: Some(-600), ..Default::default() };
        w.state_mut().session.prefs.mailbox_hours = Some(theirs);
        w.state_mut().execute("view.goToDate", json!({"date": day})).unwrap();
        w.state_mut().execute(view, json!({})).unwrap();
        w.run_steps(5);
        let texts: Vec<String> = w
            .output()
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(text) if s.clip_rect.contains(text.pos) => Some(text.galley.text().to_string()),
                _ => None,
            })
            .collect();
        // (An hour is written as its small AM or PM and then its figures.)
        texts.windows(2).filter(|pair| pair[0] == "AM" || pair[0] == "PM").map(|pair| pair.join(" ")).collect()
    };
    let hours = |view: &str, day: &str| hours_of(vec![Weekday::Mon], 1020, view, day);
    let sees = |shown: &[String], hour: &str| shown.iter().any(|text| text == hour);
    let (tuesday, monday, week) = (hours("view.day", "2026-10-20"), hours("view.day", "2026-10-19"), hours("view.week", "2026-10-20"));
    assert!(sees(&tuesday, "AM 2") && !sees(&tuesday, "PM 7"), "{tuesday:?}");
    assert!(sees(&monday, "PM 7") && !sees(&monday, "AM 2"), "{monday:?}");
    // The week opens on the evening that work starts on, not on the end of that night.
    assert!(sees(&week, "PM 7") && !sees(&week, "AM 2"), "{week:?}");
    // So does a day whose night before is the longer part: 18:00 to 7:00, on Sunday and Monday.
    let monday = hours_of(vec![Weekday::Sun, Weekday::Mon], 1260, "view.day", "2026-10-19");
    assert!(sees(&monday, "PM 7") && !sees(&monday, "AM 2"), "{monday:?}");
}

/// In the smallest window (`with_min_inner_size` in `apps/mailcraft/src/main.rs`) both times of a
/// day can be reached: they go under it. In a wide one they stand beside it.
#[test]
fn a_narrow_window_has_both_times_in_sight() {
    for (width, beside) in [(1280.0, true), (760.0, false)] {
        let mut w = options_window();
        w.set_size(egui::vec2(width, 480.0));
        w.run_steps(4);
        let day = w.get_by_role_and_label(Role::CheckBox, tl!("Wednesday"));
        day.scroll_to_me();
        w.run_steps(4);
        let day = w.get_by_role_and_label(Role::CheckBox, tl!("Wednesday")).rect();
        let time = |name: &str| w.get_by_role_and_label(Role::ComboBox, &format!("{}: {name}", tl!("Wednesday"))).rect();
        let (start, end) = (time(tl!("Start")), time(tl!("End")));
        assert!(start.right() < end.left() && end.right() <= width, "{width}: {start} {end}");
        assert_eq!(start.top() < day.bottom(), beside, "{width}: {day} {start}");
    }
}
