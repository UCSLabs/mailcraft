// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The lists' own animations (#1183): what comes in when the selection changes, the highlight
//! that glides from row to row, and the helpers they share with the calendar.

use egui::{Shape, pos2, vec2};
use serde_json::json;

use super::*;

/// Runs one frame at `time` seconds, with animations playing or not.
fn frame<R>(ctx: &egui::Context, time: f64, plays: bool, f: impl FnOnce(&mut Ui) -> R) -> R {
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

/// What is shown is in at once the first time, and comes in when it changes; a change on the heels
/// of the one before (a key held down) is there at once, and so is each one after it until one has
/// come in. Off, at once.
#[test]
fn what_comes_in_fades_once_and_not_while_a_key_steps() {
    let ctx = egui::Context::default();
    let id = egui::Id::unique("arrived");
    let at = |time: f64, key: u32| frame(&ctx, time, true, |ui| arrived(ui, id, key));
    assert_eq!(at(0.0, 1), 1.0);
    assert_eq!(at(0.5, 1), 1.0);
    let start = at(1.0, 2);
    assert!(start > 0.0 && start < 1.0, "{start}");
    assert!(ctx.has_requested_repaint());
    let later = at(1.05, 2);
    assert!(later > start && later < 1.0, "{later}");
    // The next ones, while it is still coming in: at once.
    assert_eq!(at(1.08, 3), 1.0);
    assert_eq!(at(1.11, 4), 1.0);
    assert_eq!(at(1.12, 4), 1.0);
    assert_eq!(at(1.11 + f64::from(motion::APPEAR), 4), 1.0);
    // Once that has come in, a change fades again, and is in within its time.
    let again = at(3.0, 5);
    assert!(again > 0.0 && again < 1.0, "{again}");
    assert_eq!(at(3.0 + f64::from(motion::APPEAR), 5), 1.0);
    // Off: at once.
    assert_eq!(frame(&ctx, 4.0, false, |ui| arrived(ui, id, 6)), 1.0);
    // Faded in, the content is drawn fainter but where it is.
    let faint = frame(&ctx, 5.0, true, |ui| {
        fade_in(ui, id, 7);
        ui.opacity()
    });
    assert!((0.25..1.0).contains(&faint), "{faint}");
    assert_eq!(frame(&ctx, 6.0, true, |ui| (fade_in(ui, id, 7), ui.opacity()).1), 1.0);
}

/// A highlight starts where it is, glides to a new place in view and gets there within its time;
/// one going out of view, one that follows the pointer (nothing in view to glide in), one that
/// wasn't drawn in the last frame and one with animations off are there at once.
#[test]
fn a_highlight_glides_only_where_it_can_be_followed() {
    let ctx = egui::Context::default();
    let id = egui::Id::unique("glide_to");
    let view = Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(10.0, 300.0)));
    let a = Rect::from_min_size(pos2(0.0, 0.0), vec2(10.0, 20.0));
    let b = a.translate(vec2(0.0, 100.0));
    let to = |time: f64, target: Rect, within: Option<Rect>| frame(&ctx, time, true, |ui| glide_to(ui, id, target, within));
    assert_eq!(to(0.0, a, view), a);
    assert_eq!(to(0.1, a, view), a);
    let first = to(0.2, b, view);
    assert!(first.min.y > 0.0 && first.min.y < 100.0 && (first.height() - 20.0).abs() < 0.01, "{first:?}");
    assert!(ctx.has_requested_repaint());
    let later = to(0.26, b, view);
    assert!(later.min.y > first.min.y && later.min.y < 100.0, "{later:?}");
    assert_eq!(to(0.2 + f64::from(motion::GLIDE), b, view), b);
    // Out of view, or following the pointer: there at once.
    let far = a.translate(vec2(0.0, 1000.0));
    assert_eq!(to(1.0, far, view), far);
    assert_eq!(to(1.1, a, None), a);
    // A frame without it: back, it starts where it is going.
    frame(&ctx, 2.0, true, |_| ());
    assert_eq!(to(2.1, b, view), b);
    // Off: at once.
    assert_eq!(frame(&ctx, 3.0, false, |ui| glide_to(ui, id, a, view)), a);
    // Not a number: given back, never kept.
    let junk = Rect::from_min_size(pos2(f32::NAN, 0.0), vec2(1.0, 1.0));
    assert!(!to(4.0, junk, view).is_finite());
    assert_eq!(to(4.1, b, view), b);
    // Scrolled while it glides, so that where it is has gone out of view while where it goes
    // hasn't: there at once, never missing; and nothing more to do.
    let scrolling = egui::Id::unique("glide_to_scrolled");
    let to = |time: f64, target: Rect, within: Option<Rect>| frame(&ctx, time, true, |ui| glide_to(ui, scrolling, target, within));
    assert_eq!(to(5.0, a, view), a);
    let on_its_way = to(5.1, b, view);
    assert!(on_its_way.min.y > 0.0 && on_its_way.max.y < 95.0, "{on_its_way:?}");
    let scrolled = Some(Rect::from_min_size(pos2(0.0, 95.0), vec2(10.0, 300.0)));
    assert_eq!(to(5.11, b, scrolled), b);
    assert_eq!(to(5.12, b, scrolled), b);
    // (egui draws one more frame after a frame that asked for one.)
    assert!(!ctx.has_requested_repaint());
}

/// The rects of the last frame filled with `fill`.
fn filled(w: &testing::Window, fill: Color32) -> Vec<Rect> {
    testing::painted(w).iter().filter_map(|s| if let Shape::Rect(r) = s { (r.fill == fill).then_some(r.rect) } else { None }).collect()
}

/// The People list's highlight glides from the contact selected before to the one selected now,
/// and the card of the new one fades in; both are in place within a quarter of a second, and then
/// nothing asks for frames. Off, both are there at once.
#[test]
fn the_selection_glides_down_the_list_and_the_card_comes_in() {
    let mut w = testing::window("view.people");
    let _ = w.state_mut().execute("ui.dismissReminder", json!({"all": true}));
    // The tests' harness stops egui's animations; these play them, as the window does.
    w.ctx.all_styles_mut(|s| s.animation_time = egui::Style::default().animation_time);
    let ctx = w.ctx.clone();
    let rows = list_layout(w.state(), &ctx).rows.clone();
    let (a, b) = (rows.first().unwrap().id, rows.get(1).unwrap().id);
    w.state_mut().execute("people.select", json!({"id": a})).unwrap();
    w.run_steps(30);
    let t = Tokens::get(&ctx);
    let row = |w: &testing::Window, id: Id| w.state().hit.rect("contact", id).unwrap();
    let (ra, rb) = (row(&w, a), row(&w, b));
    let highlight = |w: &testing::Window| {
        let list = row(w, a);
        filled(w, t.selection).into_iter().find(|r| (r.min.x - list.min.x).abs() < 0.5 && (r.height() - ROW_H).abs() < 0.5).unwrap()
    };
    // The card's name is the largest of the texts that say it.
    let card_ink = |w: &testing::Window, name: &str| {
        let texts = testing::painted(w).into_iter().filter_map(|s| if let Shape::Text(t) = s { Some(t) } else { None });
        let named = texts.filter(|t| t.galley.text() == name).max_by(|x, y| x.galley.size().y.total_cmp(&y.galley.size().y)).unwrap();
        named.fallback_color.a()
    };
    let name_b = shown_name(w.state().session.mailbox.contacts.get(&b).unwrap());
    assert_eq!(highlight(&w).min.y, ra.min.y);
    let settled_ink = card_ink(&w, &shown_name(w.state().session.mailbox.contacts.get(&a).unwrap()));

    w.state_mut().execute("people.select", json!({"id": b})).unwrap();
    w.step();
    let y = highlight(&w).min.y;
    assert!(y > ra.min.y && y < rb.min.y, "{} < {y} < {}", ra.min.y, rb.min.y);
    assert!(card_ink(&w, &name_b) < settled_ink, "the card comes in");
    w.run_steps(16);
    assert_eq!(highlight(&w).min.y, rb.min.y);
    assert_eq!(card_ink(&w, &name_b), settled_ink);
    w.run();

    // Off: where they end, at once.
    w.state_mut().execute("ui.animations", json!({"value": "off"})).unwrap();
    w.run_steps(3);
    w.state_mut().execute("people.select", json!({"id": a})).unwrap();
    w.step();
    assert_eq!(highlight(&w).min.y, ra.min.y);
    w.run();
}
