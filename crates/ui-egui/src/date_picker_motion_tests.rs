// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The calendar's own animations: the ring round the keyboard's day glides from day to day within
//! a month and is in place at once when the calendar opens or turns a page; a month turned to
//! fades in, the one it opens on doesn't; all of it settled at once with animations off.

use egui::epaint::{ClippedShape, RectShape};
use egui::{Id, Key, Shape, StrokeKind, Vec2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use mailcraft_time::{Date, Weekday};

use super::{Calendar, Open, Ring, ring};
use crate::motion;
use crate::theme::Tokens;

fn day(s: &str) -> Date {
    Date::parse_iso(s).unwrap()
}

/// Runs one frame at `time` seconds, animations playing or not.
fn frame<R>(ctx: &egui::Context, time: f64, plays: bool, f: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let mut f = Some(f);
    ctx.all_styles_mut(|s| s.animation_time = if plays { 1.0 / 12.0 } else { 0.0 });
    let input = egui::RawInput { time: Some(time), predicted_dt: 1.0 / 60.0, ..Default::default() };
    let mut out = None;
    ctx.run_ui(input, |ui| {
        if let Some(f) = f.take() {
            out = Some(f(ui));
        }
    })
    .drop_without_applying_deltas();
    out.unwrap()
}

/// The calendar open on `active`'s month with the ring last drawn as `ring`.
fn on(active: Date, ring: Option<Ring>) -> Open {
    Open { month: active.start_of_month(), active, focused: true, fresh: false, turned: false, ring }
}

/// The ring is where its day is the first time it is drawn; glides to the next day within the
/// month, eased, and gets there within its time; is in place at once on another month's page and
/// with animations off.
#[test]
fn the_ring_glides_within_a_month_and_jumps_between_months() {
    let ctx = egui::Context::default();
    let grid = Id::unique("ring grid");
    let (a, b, c, d) = (vec2(0.0, 0.0), vec2(30.0, 0.0), vec2(60.0, 24.0), vec2(90.0, 48.0));
    let first = frame(&ctx, 0.0, true, |ui| ring(ui, grid, on(day("2026-10-14"), None), a));
    assert_eq!(first.at, a);
    let still = frame(&ctx, 0.5, true, |ui| ring(ui, grid, on(day("2026-10-14"), Some(first)), a));
    assert_eq!(still.at, a);
    // To the next day: on its way, then there.
    let going = frame(&ctx, 1.0, true, |ui| ring(ui, grid, on(day("2026-10-15"), Some(still)), b));
    assert!(going.at.x > a.x && going.at.x < b.x && going.at.y == 0.0, "{:?}", going.at);
    assert!(ctx.has_requested_repaint());
    let later = frame(&ctx, 1.05, true, |ui| ring(ui, grid, on(day("2026-10-15"), Some(going)), b));
    assert!(later.at.x > going.at.x && later.at.x < b.x, "{:?}", later.at);
    let there = frame(&ctx, 1.0 + f64::from(motion::GLIDE), true, |ui| ring(ui, grid, on(day("2026-10-15"), Some(later)), b));
    assert_eq!(there.at, b);
    // Another month's page: in place at once.
    let turned = frame(&ctx, 2.0, true, |ui| ring(ui, grid, on(day("2026-11-04"), Some(there)), c));
    assert_eq!(turned.at, c);
    // Off: in place at once within the month too.
    let off = frame(&ctx, 3.0, false, |ui| ring(ui, grid, on(day("2026-11-12"), Some(turned)), d));
    assert_eq!(off.at, d);
}

/// An arrow key held down steps faster than the ring glides: after its first repeat the ring is on
/// the keyboard's day in every frame, and it glides again once the key has rested.
#[test]
fn a_held_arrow_key_keeps_the_ring_on_its_day() {
    let ctx = egui::Context::default();
    let grid = Id::unique("held ring grid");
    let first = day("2026-10-01");
    let at = |n: i64| vec2(30.0 * n as f32, 0.0);
    let step = |time: f64, n: i64, was: Option<Ring>| frame(&ctx, time, true, |ui| ring(ui, grid, on(first.add_days(n), was), at(n)));
    let mut shown = step(0.0, 0, None);
    // The key's first press glides; held, it repeats every other frame.
    shown = step(1.0, 1, Some(shown));
    assert!(shown.at.x > 0.0 && shown.at.x < at(1).x, "{:?}", shown.at);
    let mut time = 1.0;
    for n in 2..20 {
        for _ in 0..2 {
            time += 1.0 / 60.0;
            shown = step(time, n, Some(shown));
            assert_eq!(shown.at, at(n), "on day {n}");
        }
    }
    time += f64::from(motion::GLIDE) + 0.05;
    shown = step(time, 19, Some(shown));
    let last = step(time + 1.0 / 60.0, 20, Some(shown));
    assert!(last.at.x > at(19).x && last.at.x < at(20).x, "{:?}", last.at);
}

/// The ring drawn round the keyboard's day: its rectangle and colour.
fn drawn_ring(h: &Harness<'static, String>) -> Option<RectShape> {
    fn find(shape: &Shape) -> Option<RectShape> {
        match shape {
            Shape::Rect(r) if r.stroke.width == 2.0 && r.stroke_kind == StrokeKind::Outside => Some(r.clone()),
            Shape::Vec(shapes) => shapes.iter().find_map(find),
            _ => None,
        }
    }
    h.output().shapes.iter().find_map(|ClippedShape { shape, .. }| find(shape))
}

fn calendar() -> Harness<'static, String> {
    let mut h = Harness::builder()
        .with_accessibility_check(false)
        .allow_missing_glyphs()
        .with_size(egui::vec2(500.0, 500.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, text: &mut String| {
                let field = Id::unique("motion date field");
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(text).id(field));
                    let calendar = Calendar {
                        field,
                        current: Date::parse_iso(text),
                        today: day("2026-10-14"),
                        week_start: Weekday::Sun,
                        offer_none: false,
                        name: "Pick a date",
                    };
                    if let Some(super::Picked::Day(d)) = calendar.show(ui) {
                        *text = d.iso();
                    }
                });
            },
            "2026-10-20".to_string(),
        );
    // (The harness stops animations; the window's play unless the owner stops them.)
    h.ctx.all_styles_mut(|s| s.animation_time = 1.0 / 12.0);
    h.run_steps(2);
    h
}

/// Opened, the calendar's month is there at once; a month turned to fades in, with the ring round
/// the keyboard's day in it, and is in once its time is up, asking for nothing more; an arrow key
/// within the month moves the ring on its way, and it gets there.
#[test]
fn a_month_turned_to_fades_in_and_the_one_it_opens_on_does_not() {
    let mut h = calendar();
    let ink = Tokens::get(&h.ctx).text;
    h.get_by_label("Pick a date").click();
    h.run_steps(2);
    h.event(egui::Event::PointerGone);
    // (The menu's own fade in, egui's, is over by then.)
    h.run_steps(20);
    let opened = drawn_ring(&h).expect("the ring round the field's day");
    assert_eq!(opened.stroke.color, ink, "nothing fades in when it opens");
    h.run();
    // Page Down: November, coming in.
    h.key_press(Key::PageDown);
    h.step();
    let turned = drawn_ring(&h).expect("the ring in November");
    assert!(turned.stroke.color.a() < ink.a(), "{:?} fades in", turned.stroke.color);
    h.run_steps(15);
    assert_eq!(drawn_ring(&h).map(|r| r.stroke.color), Some(ink), "in");
    h.run();
    // An arrow within the month: the ring sets out, and gets there.
    let from = drawn_ring(&h).expect("ring").rect;
    h.key_press(Key::ArrowRight);
    h.step();
    let going = drawn_ring(&h).expect("ring").rect;
    h.run_steps(15);
    let there = drawn_ring(&h).expect("ring").rect;
    assert!(going.min.x > from.min.x && going.min.x < there.min.x, "{from:?} {going:?} {there:?}");
    assert_eq!(going.size(), there.size(), "it glides, it doesn't stretch");
    assert!((there.min.x - from.min.x - super::CELL.x).abs() < 0.01, "a day on");
    h.run();
}

/// Ring offsets are those of the grid's cells, row by row.
#[test]
fn cells_are_laid_out_week_by_week() {
    assert_eq!(super::cell_offset(0), Vec2::ZERO);
    assert_eq!(super::cell_offset(8), vec2(super::CELL.x, super::CELL.y));
    assert_eq!(super::cell_offset(41), vec2(6.0 * super::CELL.x, 5.0 * super::CELL.y));
}
