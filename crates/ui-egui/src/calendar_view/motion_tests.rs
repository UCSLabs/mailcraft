// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The calendar's own animations (#1183): other days fade in, an event under the pointer tints
//! and a selected one's outline comes in, and the picked time glides where the keys move it.

use egui::epaint::{RectShape, TextShape};
use egui::{Event as Input, Key, Modifiers, Shape};

use super::*;
use crate::people_view::testing;

/// The week of the sample's today, the reminders put away, settled.
fn week() -> testing::Window {
    let mut w = testing::window("view.calendar");
    w.state_mut().session.driver.set_auto_sync(false);
    let _ = w.state_mut().execute("ui.dismissReminder", json!({"all": true}));
    // The tests' harness stops egui's animations; these play them, as the window does.
    w.ctx.all_styles_mut(|s| s.animation_time = egui::Style::default().animation_time);
    w.state_mut().execute("view.week", json!({})).unwrap();
    w.run_steps(30);
    w
}

fn texts(w: &testing::Window) -> Vec<TextShape> {
    testing::painted(w).into_iter().filter_map(|s| if let Shape::Text(t) = s { Some(t) } else { None }).collect()
}

fn rects(w: &testing::Window) -> Vec<RectShape> {
    testing::painted(w).into_iter().filter_map(|s| if let Shape::Rect(r) = s { Some(r) } else { None }).collect()
}

/// The title over the grid, as the header paints it: where, and how strong its ink.
fn title(w: &testing::Window) -> (f32, u8) {
    let s = &w.state().session;
    let (from, to) = calendar_range(s);
    let month = (s.view.calendar == CalView::Month && s.view.selected_weeks().is_none()).then_some(s.view.date);
    let text = range_title(month, from, to);
    let shape = texts(w).into_iter().find(|t| t.galley.text() == text).unwrap();
    (shape.pos.y, shape.fallback_color.a())
}

/// How strong the ink of the grid's weekday headings is.
fn monday(w: &testing::Window) -> u8 {
    let monday = texts(w).into_iter().find(|t| matches!(t.galley.text(), "Monday" | "Mon")).unwrap();
    monday.fallback_color.a()
}

/// An event under the pointer is tinted in steps as the pointer comes: half way is between the
/// two, and the ends are the event's own colours.
#[test]
fn an_event_tints_as_the_pointer_comes() {
    for t in [Tokens::light(), Tokens::dark(), Tokens::dark().high_contrast()] {
        let ev = Event::default();
        let of = |hover: f32| look(&ev, t.blue, t.blue, &t, hover, false).fill;
        let (rest, half, full) = (of(0.0), of(0.5), of(1.0));
        assert_eq!(rest, mix(t.surface, t.blue, t.data_soft(false)));
        assert_ne!(rest, full);
        for (r, h, f) in [(rest.r(), half.r(), full.r()), (rest.g(), half.g(), full.g()), (rest.b(), half.b(), full.b())] {
            assert!(h >= r.min(f) && h <= r.max(f), "{rest:?} {half:?} {full:?}");
        }
        // Junk is the event at rest.
        assert_eq!(of(f32::NAN), rest);
    }
}

/// Forward fades the grid in and the title rises into its place; within a quarter of a second
/// both are where they end and nothing asks for frames. Off, they are there at once.
#[test]
fn other_days_come_in() {
    let mut w = week();
    let (y, ink) = title(&w);
    let heading = monday(&w);
    w.state_mut().execute("view.next", json!({})).unwrap();
    w.step();
    let (moving, faint) = title(&w);
    assert!(moving > y && moving <= y + motion::RISE, "{y} {moving}");
    assert!(faint < ink && monday(&w) < heading, "{faint} {ink}");
    w.run_steps(16);
    assert_eq!(title(&w), (y, ink));
    assert_eq!(monday(&w), heading);
    w.run();

    w.state_mut().execute("ui.animations", json!({"value": "off"})).unwrap();
    w.run_steps(3);
    w.state_mut().execute("view.next", json!({})).unwrap();
    w.step();
    assert_eq!(title(&w), (y, ink));
    assert_eq!(monday(&w), heading);
    w.run();
}

/// The selected event's outline comes in, and is the accent within a quarter of a second.
#[test]
fn a_selected_event_is_outlined_as_it_comes() {
    let mut w = week();
    let outlines = |w: &testing::Window| rects(w).into_iter().filter(|r| r.stroke.width == 2.0 && r.stroke.color.a() > 0).collect::<Vec<_>>();
    assert!(outlines(&w).is_empty());
    let lunch = w.state().session.mailbox.events.values().find(|e| e.title.starts_with("Lunch with Dev")).unwrap().id;
    w.state_mut().execute("calendar.select", json!({"id": lunch})).unwrap();
    w.step();
    w.step();
    let coming = outlines(&w);
    assert!(coming.len() == 1 && coming.iter().all(|r| r.stroke.color.a() < 255), "{coming:?}");
    w.run_steps(16);
    let t = Tokens::get(&w.ctx);
    assert_eq!(outlines(&w).iter().map(|r| r.stroke.color).collect::<Vec<_>>(), [t.accent]);
    w.run();
}

/// The picked time moved by a key glides a row down, where it is in view, and ends where the
/// pick is.
#[test]
fn the_picked_time_glides_with_the_keys() {
    let mut w = week();
    let t = Tokens::get(&w.ctx);
    let key = |w: &mut testing::Window, pressed: bool| {
        w.input_mut().events.push(Input::Key { key: Key::ArrowDown, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
    };
    // Where the pick is (the hit map has its place), and where its mark is painted.
    let pick = |w: &testing::Window| {
        let day = load_slot(&w.ctx).unwrap().start.date;
        w.state().hit.rect("slot", u64::try_from(day.to_days()).unwrap()).unwrap()
    };
    let mark =
        |w: &testing::Window, at: Rect| rects(w).into_iter().find(|r| r.fill == t.selection && (r.rect.min.x - at.min.x).abs() < 0.5).unwrap().rect;
    // The first key picks the start of the working day, at once.
    testing::key(&mut w, Key::ArrowDown);
    w.run_steps(20);
    let first = pick(&w);
    assert_eq!(mark(&w, first), first);
    key(&mut w, true);
    w.step();
    key(&mut w, false);
    w.step();
    let next = pick(&w);
    assert!(next.min.y > first.min.y);
    let between = mark(&w, next);
    assert!(between.min.y > first.min.y && between.min.y < next.min.y, "{first:?} {between:?} {next:?}");
    w.run_steps(16);
    assert_eq!(mark(&w, next), next);
    w.run();
}

/// With the pointer over an event, every view comes in and then asks for no more frames (once
/// egui's own tooltip, which comes after a wait, has come in too).
#[test]
fn every_view_settles() {
    let mut w = week();
    let lunch = w.state().session.mailbox.events.values().find(|e| e.title.starts_with("Lunch with Dev")).unwrap().id;
    let over = w.state().hit.rect("event", lunch).unwrap().center();
    w.input_mut().events.push(Input::PointerMoved(over));
    for view in ["view.day", "view.workWeek", "view.month", "view.week"] {
        w.state_mut().execute(view, json!({})).unwrap();
        w.run_steps(60);
        w.run();
    }
}
