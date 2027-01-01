// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! #2933: the mouse wheel over the Month goes from week to week.
use super::*;

/// Turn the wheel over `pos` by `lines` (up is positive) and let the scrolling settle.
fn wheel(rig: &mut Rig, pos: egui::Pos2, lines: f32) {
    rig.frame(vec![
        egui::Event::PointerMoved(pos),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            source: egui::MouseWheelSource::Wheel,
            delta: vec2(0.0, lines),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    rig.frames(60);
}

#[test]
fn a_notch_of_the_wheel_is_a_week_across_months_and_years() {
    let mut rig = Rig::sample();
    rig.run("view.goToDate", json!({"date": "2026-12-15"}));
    rig.run("view.month", json!({}));
    // December from Sunday to Saturday is five weeks.
    let (from, to) = (d(2026, 11, 29), d(2027, 1, 2));
    assert_eq!(rig.range(), (from, to));
    let over = rig.day("day", d(2026, 12, 16)).unwrap().center();
    wheel(&mut rig, over, -1.0);
    assert_eq!(rig.range(), (from.add_days(7), to.add_days(7)));
    // Two at once, into January; then back over all three and one more.
    wheel(&mut rig, over, -2.0);
    assert_eq!(rig.range(), (from.add_days(21), to.add_days(21)));
    assert!(rig.day("day", to.add_days(21)).is_some() && rig.day("day", from).is_none(), "drawn as it says");
    for _ in 0..4 {
        wheel(&mut rig, over, 1.0);
    }
    assert_eq!(rig.range(), (from.add_days(-7), to.add_days(-7)));
    // Month shows a whole month again.
    rig.run("view.month", json!({}));
    assert_eq!(rig.range(), (d(2026, 11, 1), d(2026, 12, 5)));
}

#[test]
fn the_wheel_beside_the_month_or_in_another_view_leaves_the_days() {
    let mut rig = Rig::sample();
    rig.run("view.month", json!({}));
    let shown = rig.range();
    wheel(&mut rig, pos2(3.0, 400.0), -3.0);
    assert_eq!(rig.range(), shown);
    rig.run("view.week", json!({}));
    let shown = rig.range();
    wheel(&mut rig, pos2(900.0, 500.0), -3.0);
    assert_eq!(rig.range(), shown);
}

#[test]
fn small_moves_of_two_fingers_add_up_to_a_week() {
    let mut rig = Rig::sample();
    rig.run("view.month", json!({}));
    let (from, to) = rig.range();
    let over = rig.day("day", d(2026, 10, 14)).unwrap().center();
    wheel(&mut rig, over, -0.6);
    assert_eq!(rig.range(), (from, to));
    wheel(&mut rig, over, -0.6);
    assert_eq!(rig.range(), (from.add_days(7), to.add_days(7)));
}

#[test]
fn a_notch_on_and_one_back_is_still_the_same_month() {
    let mut rig = Rig::sample();
    rig.run("view.goToDate", json!({"date": "2026-12-15"}));
    rig.run("view.month", json!({}));
    let shown = rig.range();
    let over = rig.day("day", d(2026, 12, 16)).unwrap().center();
    wheel(&mut rig, over, -1.0);
    wheel(&mut rig, over, 1.0);
    assert_eq!(rig.range(), shown);
    rig.run("view.month", json!({}));
    assert_eq!(rig.range(), shown, "December, not the month its first week begins in");
}

#[test]
fn back_on_the_weeks_of_a_month_it_is_that_month_again() {
    let mut rig = Rig::sample();
    rig.run("view.goToDate", json!({"date": "2026-12-15"}));
    rig.run("view.month", json!({}));
    let over = rig.day("day", d(2026, 12, 16)).unwrap().center();
    wheel(&mut rig, over, -1.0);
    assert_eq!(rig.app.session.view.selected_weeks(), Some(5));
    wheel(&mut rig, over, 1.0);
    assert_eq!(rig.app.session.view.selected_weeks(), None);
    // So Back goes to the month before.
    rig.run("view.previous", json!({}));
    assert_eq!(rig.range(), (d(2026, 11, 1), d(2026, 12, 5)));
}

#[test]
fn the_wheel_waits_while_an_event_is_dragged() {
    let mut rig = Rig::sample();
    rig.run("view.month", json!({}));
    let (shown, before) = (rig.range(), rig.event("Design review"));
    let to = rig.day("day", before.start.date.add_days(7)).unwrap().center();
    rig.drag(rig.at("Design review").center(), to);
    wheel(&mut rig, to, -1.0);
    assert_eq!(rig.range(), shown);
    assert_eq!(rig.target().map(|(start, _, _)| start.date), Some(before.start.date.add_days(7)));
    rig.key(egui::Key::Escape);
    rig.drop_at(to);
    wheel(&mut rig, to, -1.0);
    assert_eq!(rig.range().0, shown.0.add_days(7), "and turns again after it");
}

#[test]
fn the_calendars_first_week_is_one_notch_long_too() {
    let mut rig = Rig::sample();
    rig.run("view.month", json!({}));
    let over = rig.day("day", d(2026, 10, 14)).unwrap().center();
    rig.run("view.goToDate", json!({"date": "0001-01-01"}));
    rig.run("view.month", json!({}));
    // The first day there is is a Monday, and the weeks here begin on Sunday.
    assert_eq!(rig.range().0, d(1, 1, 1));
    wheel(&mut rig, over, -1.0);
    assert_eq!(rig.range().0, d(1, 1, 7));
    wheel(&mut rig, over, -1.0);
    assert_eq!(rig.range().0, d(1, 1, 14));
}

#[test]
fn the_wheel_leaves_a_title_being_typed() {
    let mut rig = Rig::sample();
    rig.run("view.month", json!({}));
    let shown = rig.range();
    let first = rig.day("day", d(2026, 9, 27)).unwrap().center();
    rig.click(first, 1);
    rig.type_text("Dentist");
    wheel(&mut rig, first, -1.0);
    assert_eq!(rig.range(), shown);
    let typed = rig.slot().and_then(|slot| slot.text);
    assert_eq!(typed.as_deref(), Some("Dentist"));
}

#[test]
fn the_calendars_last_week_counts_as_one_in_view() {
    let mut rig = Rig::sample();
    rig.run("view.goToDate", json!({"date": "9999-12-15"}));
    rig.run("view.month", json!({}));
    // Five weeks, the last of them cut short by the last day there is.
    assert_eq!(rig.range(), (d(9999, 11, 28), d(9999, 12, 31)));
    let over = rig.day("day", d(9999, 12, 15)).unwrap().center();
    wheel(&mut rig, over, 1.0);
    assert_eq!(rig.range(), (d(9999, 11, 21), d(9999, 12, 25)));
}

#[test]
fn weeks_that_were_picked_stay_as_many() {
    let mut rig = Rig::sample();
    rig.run("view.goToDate", json!({"date": "2026-12-15"}));
    rig.run("view.month", json!({}));
    let over = rig.day("day", d(2026, 12, 16)).unwrap().center();
    rig.run("view.month", json!({"weeks": 5, "start": "2026-11-22"}));
    // The five weeks after it are December's, and are no month for that.
    wheel(&mut rig, over, -1.0);
    assert_eq!((rig.range(), rig.app.session.view.selected_weeks()), ((d(2026, 11, 29), d(2027, 1, 2)), Some(5)));
}

#[test]
fn at_the_calendars_ends_a_month_keeps_its_weeks() {
    let mut rig = Rig::sample();
    rig.run("view.month", json!({}));
    let over = rig.day("day", d(2026, 10, 14)).unwrap().center();
    rig.run("view.goToDate", json!({"date": "9999-12-15"}));
    rig.run("view.month", json!({}));
    let shown = rig.range();
    for _ in 0..2 {
        wheel(&mut rig, over, -1.0);
    }
    for _ in 0..2 {
        wheel(&mut rig, over, 1.0);
    }
    assert_eq!((rig.range(), rig.app.session.view.selected_weeks()), (shown, None));
    rig.run("view.goToDate", json!({"date": "0001-01-01"}));
    rig.run("view.month", json!({}));
    let shown = rig.range();
    wheel(&mut rig, over, 1.0);
    assert_eq!((rig.range(), rig.app.session.view.selected_weeks()), (shown, None));
}

#[test]
fn weeks_picked_after_the_wheel_are_picked_ones() {
    let mut rig = Rig::sample();
    rig.run("view.goToDate", json!({"date": "2026-12-15"}));
    rig.run("view.month", json!({}));
    let over = rig.day("day", d(2026, 12, 16)).unwrap().center();
    wheel(&mut rig, over, -1.0);
    // The very weeks the wheel went to, picked by hand.
    rig.run("view.month", json!({"weeks": 5, "start": "2026-12-06"}));
    wheel(&mut rig, over, 1.0);
    assert_eq!((rig.range(), rig.app.session.view.selected_weeks()), ((d(2026, 11, 29), d(2027, 1, 2)), Some(5)));
}

#[test]
fn the_wheel_leaves_the_menu_a_drop_opened() {
    let mut rig = Rig::sample();
    rig.run("view.month", json!({}));
    let (shown, before) = (rig.range(), rig.event("Design review"));
    let to = rig.day("day", before.start.date.add_days(7)).unwrap().center();
    rig.drag_with(egui::PointerButton::Secondary, rig.at("Design review").center(), to);
    rig.drop_with(egui::PointerButton::Secondary, to);
    assert!(egui::Popup::is_any_open(&rig.ctx), "Move, Copy or Cancel");
    let beside = rig.day("day", d(2026, 10, 1)).unwrap().center();
    wheel(&mut rig, beside, -1.0);
    assert_eq!(rig.range(), shown);
    assert!(egui::Popup::is_any_open(&rig.ctx), "still asked");
}

/// What the weeks are is kept with them: after a restart the wheel still goes back to the whole month,
/// one of six weeks here.
#[test]
fn a_restart_in_between_still_goes_back_to_the_month() {
    let mut rig = Rig::sample();
    rig.run("view.goToDate", json!({"date": "2026-08-15"}));
    rig.run("view.month", json!({}));
    assert_eq!(rig.range(), (d(2026, 7, 26), d(2026, 9, 5)));
    let over = rig.day("day", d(2026, 8, 12)).unwrap().center();
    wheel(&mut rig, over, -1.0);
    let kept = serde_json::to_string(&rig.app.session.view).unwrap();
    rig.app.session.view = serde_json::from_str(&kept).unwrap();
    wheel(&mut rig, over, 1.0);
    assert_eq!((rig.range(), rig.app.session.view.weeks), ((d(2026, 7, 26), d(2026, 9, 5)), 0));
}
