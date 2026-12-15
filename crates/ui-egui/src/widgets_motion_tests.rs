// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The buttons' own animations: a fill fading in under the pointer and out after it, a checked
//! button's colour and ring fading in, a press that gives, a filled button taking on its colour
//! as it comes to be usable; each settled at once with animations off and asking for no frames
//! once settled, and none of them moving what can be clicked.

use egui::epaint::{ClippedShape, RectShape};
use egui::{Color32, Event, Modifiers, PointerButton, Pos2, Rect, Response, Sense, Shape, Ui, pos2};

use super::{bg, plain_button, primary_button};
use crate::motion;
use crate::theme::Tokens;

/// Where the flat button of these tests is, and a place away from it.
const AT: Rect = Rect::from_min_max(pos2(20.0, 20.0), pos2(84.0, 44.0));
const AWAY: Pos2 = pos2(400.0, 400.0);
/// One frame's time at 60 frames a second.
const DT: f64 = 1.0 / 60.0;
/// Long enough for any of them to settle.
const SETTLED: f64 = 0.25;

/// Runs one frame at `time` seconds with `events`, animations playing or not: what `f` gave and
/// every rectangle painted.
fn frame<R>(ctx: &egui::Context, time: f64, plays: bool, events: Vec<Event>, f: impl FnOnce(&mut Ui) -> R) -> (R, Vec<RectShape>) {
    let mut f = Some(f);
    ctx.all_styles_mut(|s| s.animation_time = if plays { 1.0 / 12.0 } else { 0.0 });
    let input = egui::RawInput { time: Some(time), predicted_dt: 1.0 / 60.0, events, ..Default::default() };
    let mut out = None;
    let full = ctx.run_ui(input, |ui| {
        if let Some(f) = f.take() {
            out = Some(f(ui));
        }
    });
    let mut rects = Vec::new();
    for ClippedShape { shape, .. } in &full.shapes {
        collect(shape, &mut rects);
    }
    full.drop_without_applying_deltas();
    (out.unwrap(), rects)
}

fn collect(shape: &Shape, out: &mut Vec<RectShape>) {
    match shape {
        Shape::Rect(r) => out.push(r.clone()),
        Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, out)),
        _ => {}
    }
}

/// What was painted inside `within`.
fn painted(rects: &[RectShape], within: Rect) -> Option<RectShape> {
    rects.iter().find(|r| within.contains_rect(r.rect)).cloned()
}

/// The colour of the ring drawn inside `within`, apart from its fill.
fn ring(rects: &[RectShape], within: Rect) -> Option<Color32> {
    rects.iter().find(|r| within.contains_rect(r.rect) && r.stroke.width > 0.0).map(|r| r.stroke.color)
}

fn moved(to: Pos2) -> Vec<Event> {
    vec![Event::PointerMoved(to)]
}

fn button(pressed: bool) -> Vec<Event> {
    vec![Event::PointerButton { pos: AT.center(), button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]
}

/// A flat button of the ribbon's kind at [`AT`], `checked` or not.
fn flat(ui: &mut Ui, checked: bool) -> Response {
    let resp = ui.interact(AT, egui::Id::unique("flat button"), Sense::click());
    bg(ui, AT, &resp, checked, &Tokens::get(ui.ctx()));
    resp
}

/// Frames at rest, so that a change comes one frame after a calm one.
fn calm(ctx: &egui::Context, plays: bool, checked: bool) -> f64 {
    for time in [0.0, 0.5, 1.0] {
        let (_, rects) = frame(ctx, time, plays, moved(AWAY), |ui| flat(ui, checked));
        assert_eq!(painted(&rects, AT).is_some(), checked, "at rest, only a checked button has a fill");
    }
    1.0
}

/// Under the pointer the fill fades in, is the hover colour once settled and then asks for no
/// more frames, and fades out again when the pointer goes.
#[test]
fn a_flat_button_fades_in_under_the_pointer_and_out_after_it() {
    let ctx = egui::Context::default();
    let t = Tokens::get(&ctx);
    let start = calm(&ctx, true, false);
    let (_, rects) = frame(&ctx, start + DT, true, moved(AT.center()), |ui| flat(ui, false));
    let first = painted(&rects, AT).expect("a fill on the first frame").fill;
    assert!(first != t.hover && first.a() > 0, "{first:?} is on its way to {:?}", t.hover);
    assert!(ctx.has_requested_repaint(), "it asks for the next frame");
    let (_, rects) = frame(&ctx, start + DT + SETTLED, true, vec![], |ui| flat(ui, false));
    assert_eq!(painted(&rects, AT).map(|r| r.fill), Some(t.hover));
    let (_, rects) = frame(&ctx, start + DT + 2.0 * SETTLED, true, vec![], |ui| flat(ui, false));
    assert_eq!(painted(&rects, AT).map(|r| (r.rect, r.fill)), Some((AT, t.hover)), "settled, it stays");
    assert!(!ctx.has_requested_repaint(), "and asks for nothing more");
    // The pointer goes: on its way out, then gone.
    let gone = start + DT + 3.0 * SETTLED;
    frame(&ctx, gone, true, vec![], |ui| flat(ui, false));
    let (_, rects) = frame(&ctx, gone + DT, true, moved(AWAY), |ui| flat(ui, false));
    let leaving = painted(&rects, AT).expect("still there on the first frame").fill;
    assert!(leaving != t.hover && leaving.a() > 0, "{leaving:?}");
    let (_, rects) = frame(&ctx, gone + DT + SETTLED, true, vec![], |ui| flat(ui, false));
    assert!(painted(&rects, AT).is_none(), "nothing painted once it has gone");
}

/// With animations off the fill is the hover colour on the first frame, and gone on the first
/// frame after.
#[test]
fn with_animations_off_a_button_is_where_it_ends_at_once() {
    let ctx = egui::Context::default();
    let t = Tokens::get(&ctx);
    let start = calm(&ctx, false, false);
    let (_, rects) = frame(&ctx, start + DT, false, moved(AT.center()), |ui| flat(ui, false));
    assert_eq!(painted(&rects, AT).map(|r| (r.rect, r.fill)), Some((AT, t.hover)));
    // (The pointer's own news settles in a frame or two.)
    frame(&ctx, start + DT + SETTLED, false, vec![], |ui| flat(ui, false));
    frame(&ctx, start + DT + 2.0 * SETTLED, false, vec![], |ui| flat(ui, false));
    assert!(!ctx.has_requested_repaint(), "nothing on its way");
    let later = start + DT + 2.0 * SETTLED;
    let (_, rects) = frame(&ctx, later + DT, false, button(true), |ui| flat(ui, false));
    let down = painted(&rects, AT).expect("pressed");
    assert_eq!(down.fill, t.pressed);
    assert!(down.rect.width() < AT.width(), "it gives at once");
    let (_, rects) = frame(&ctx, later + 2.0 * DT, false, button(false), |ui| flat(ui, false));
    assert_eq!(painted(&rects, AT).map(|r| r.rect), Some(AT));
    let (_, rects) = frame(&ctx, later + 3.0 * DT, false, moved(AWAY), |ui| flat(ui, false));
    assert!(painted(&rects, AT).is_none());
}

/// Pressed, the fill gives: painted a little smaller about its centre, while what can be clicked
/// stays where it was, and the click still lands.
#[test]
fn a_press_gives_without_moving_what_can_be_clicked() {
    let ctx = egui::Context::default();
    let t = Tokens::get(&ctx);
    let start = calm(&ctx, true, false);
    frame(&ctx, start + DT, true, moved(AT.center()), |ui| flat(ui, false));
    let (resp, rects) = frame(&ctx, start + DT + SETTLED, true, button(true), |ui| flat(ui, false));
    assert_eq!(resp.rect, AT);
    let (resp, rects_later) = frame(&ctx, start + DT + 2.0 * SETTLED, true, vec![], |ui| flat(ui, false));
    assert_eq!(resp.rect, AT, "what can be clicked doesn't move");
    for r in [painted(&rects, AT), painted(&rects_later, AT)] {
        let r = r.expect("pressed, it is filled");
        assert!(AT.contains_rect(r.rect) && r.rect != AT && (r.rect.center() - AT.center()).length() < 0.01, "{:?}", r.rect);
    }
    assert_eq!(painted(&rects_later, AT).map(|r| r.fill), Some(t.pressed));
    let (resp, _) = frame(&ctx, start + DT + 3.0 * SETTLED, true, button(false), |ui| flat(ui, false));
    assert!(resp.clicked(), "the click lands");
    let (_, rects) = frame(&ctx, start + DT + 4.0 * SETTLED, true, vec![], |ui| flat(ui, false));
    assert_eq!(painted(&rects, AT).map(|r| (r.rect, r.fill)), Some((AT, t.hover)), "back to its size, under the pointer");
}

/// Turned on, a checked button's colour and its ring fade in; turned off, they fade out.
#[test]
fn a_checked_button_fades_its_colour_and_ring_in() {
    let ctx = egui::Context::default();
    let t = Tokens::get(&ctx);
    let start = calm(&ctx, true, false);
    let (_, rects) = frame(&ctx, start + DT, true, vec![], |ui| flat(ui, true));
    let first = painted(&rects, AT).expect("on its way in");
    assert!(first.fill != t.checked && first.fill.a() > 0, "{:?}", first.fill);
    let edge = ring(&rects, AT).expect("its ring on its way in");
    assert!(edge != t.focus_ring && edge.a() > 0, "{edge:?}");
    let (_, rects) = frame(&ctx, start + DT + SETTLED, true, vec![], |ui| flat(ui, true));
    let on = painted(&rects, AT).expect("checked");
    assert_eq!((on.fill, ring(&rects, AT)), (t.checked, Some(t.focus_ring)));
    // Turned off a frame after a calm one: on its way out, then gone.
    let calm = start + DT + 2.0 * SETTLED;
    frame(&ctx, calm, true, vec![], |ui| flat(ui, true));
    let (_, rects) = frame(&ctx, calm + DT, true, vec![], |ui| flat(ui, false));
    let off = painted(&rects, AT).expect("on its way out");
    assert!(off.fill != t.checked && off.fill.a() > 0, "{:?}", off.fill);
    let (_, rects) = frame(&ctx, calm + DT + SETTLED, true, vec![], |ui| flat(ui, false));
    assert!(painted(&rects, AT).is_none());
    // Seen checked the first time, it is checked at once.
    let fresh = egui::Context::default();
    let (_, rects) = frame(&fresh, 0.0, true, vec![], |ui| flat(ui, true));
    assert_eq!(painted(&rects, AT).map(|r| r.fill), Some(t.checked));
}

/// A filled button takes on the app colour as it comes to be usable, from the greyed colour it
/// had; seen the first time it is in its colour at once.
#[test]
fn a_filled_button_takes_on_its_colour_as_it_comes_to_be_usable() {
    let ctx = egui::Context::default();
    let t = Tokens::get(&ctx);
    let send = |enabled: bool| move |ui: &mut Ui| primary_button(ui, "Send", enabled).rect;
    let fill = |rects: &[RectShape], at: Rect| painted(rects, at.expand(0.5)).map(|r| r.fill);
    let mut at = Rect::NOTHING;
    for time in [0.0, 0.5, 1.0] {
        let (rect, rects) = frame(&ctx, time, true, moved(AWAY), send(false));
        assert_eq!(fill(&rects, rect), Some(t.pressed));
        at = rect;
    }
    let (rect, rects) = frame(&ctx, 1.0 + DT, true, vec![], send(true));
    assert_eq!(rect, at, "where it was");
    let first = fill(&rects, rect).expect("filled");
    assert!(first != t.pressed && first != t.accent, "{first:?}");
    let (_, rects) = frame(&ctx, 1.0 + DT + SETTLED, true, vec![], send(true));
    assert_eq!(fill(&rects, rect), Some(t.accent));
    let fresh = egui::Context::default();
    let (rect, rects) = frame(&fresh, 0.0, true, vec![], send(true));
    assert_eq!(fill(&rects, rect), Some(t.accent));
}

/// An outlined button fades from the field's colour to the hover colour, keeping its outline.
#[test]
fn an_outlined_button_fades_from_its_rest_colour() {
    let ctx = egui::Context::default();
    let t = Tokens::get(&ctx);
    let close = |ui: &mut Ui| plain_button(ui, "Close").rect;
    let mut at = Rect::NOTHING;
    for time in [0.0, 0.5, 1.0] {
        let (rect, rects) = frame(&ctx, time, true, moved(AWAY), close);
        assert_eq!(painted(&rects, rect.expand(0.5)).map(|r| r.fill), Some(t.input));
        at = rect;
    }
    let (_, rects) = frame(&ctx, 1.0 + DT, true, moved(at.center()), close);
    let first = painted(&rects, at.expand(0.5)).expect("filled");
    assert!(first.fill != t.input && first.fill != t.hover, "{:?}", first.fill);
    assert_eq!(first.stroke.color, t.input_border);
    let (_, rects) = frame(&ctx, 1.0 + DT + SETTLED, true, vec![], close);
    assert_eq!(painted(&rects, at.expand(0.5)).map(|r| r.fill), Some(t.hover));
}

/// The fill mixes as the helpers say: nothing at rest is nothing painted (no shape at all).
#[test]
fn a_button_at_rest_paints_nothing() {
    let ctx = egui::Context::default();
    let t = Tokens::get(&ctx);
    let (_, rects) = frame(&ctx, 0.0, true, moved(AWAY), |ui| {
        let resp = ui.interact(AT, egui::Id::unique("rest"), Sense::click());
        super::paint_button_fill(ui, AT, 4.0, &resp, &t);
        let (r, fill) = super::button_fill(ui, AT, &resp, t.input, t.hover, t.pressed);
        assert_eq!((r, fill), (AT, t.input));
    });
    assert!(painted(&rects, AT).is_none(), "{rects:?}");
    assert_eq!(motion::mix(Color32::TRANSPARENT, t.hover, 0.0), Color32::TRANSPARENT);
}

/// A button greyed under the pointer, which then goes away, shows no hover when it can be used
/// again; one the pointer is still over has it at once.
#[test]
fn a_button_greyed_under_the_pointer_forgets_it() {
    let ctx = egui::Context::default();
    let draw = |time: f64, at: Pos2, enabled: bool| {
        frame(&ctx, time, true, moved(at), |ui| {
            let icon = super::icon_button(ui, "delete", "Delete", 16.0, enabled).rect;
            (icon, super::icon_text_button(ui, "delete", "Delete", enabled).rect)
        })
    };
    let ((icon, text), _) = draw(0.0, AWAY, true);
    let hover = Tokens::get(&ctx).hover;
    let mut time = 0.5;
    for r in [icon, text] {
        draw(time, r.center(), true);
        let (_, lit) = draw(time + SETTLED, r.center(), true);
        assert!(lit.iter().any(|s| s.rect == r && s.fill == hover), "under the pointer");
        draw(time + 0.5, r.center(), false);
        draw(time + 0.5 + DT, AWAY, false);
        let (_, back) = draw(time + 0.5 + 2.0 * DT, AWAY, true);
        assert!(
            !back.iter().any(|s| r.expand(0.5).contains_rect(s.rect) && s.fill.a() > 0 && s.rect.width() > 20.0),
            "nothing of it is left: {back:?}"
        );
        time += 1.0;
    }
}
