// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The message list's and the reading pane's own animations (#1183): the selection's card coming
//! in or gliding to the next row, the message the reading pane shows coming in, the mark of what
//! is chosen gliding; each settles within a quarter of a second and asks for no frames after
//! that, scrolling starts none of them, and with Animations off each is where it ends at once.

use std::time::Duration;

use egui::Shape;
use mailcraft_engine::Session;
use serde_json::json;

use super::*;
use crate::Services;

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;

type Window = egui_kittest::Harness<'static, MailApp>;

/// The sample mailbox with `more` messages more in the Inbox, in a window, through real frames
/// at 60 a second; with animations off when `still`.
fn window(more: u32, still: bool) -> Window {
    let mut app = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
    app.autosave = false;
    app.session.driver.set_auto_sync(false);
    app.overlay_scroll_bars = false;
    if still {
        app.execute("ui.animations", json!({"value": "off"})).unwrap();
    }
    let inbox = app.session.view.folder;
    for i in 0..more {
        let from = mailcraft_model::Address::new(format!("Sender {i}"), format!("s{i}@example.org"));
        let m = Message {
            folder: inbox,
            subject: format!("Message {i}"),
            from,
            date: NOW - 3600,
            received: NOW - 3600 - i64::from(i),
            read: true,
            ..Default::default()
        };
        app.session.mailbox.add_message(m).unwrap();
    }
    app.session.mailbox_changed();
    let mut harness = egui_kittest::Harness::builder()
        .with_accessibility_check(false)
        .allow_missing_glyphs()
        .with_size(vec2(1280.0, 800.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, app: &mut MailApp| {
                let ctx = ui.ctx().clone();
                app.logic(&ctx);
                app.ui(ui);
            },
            app,
        );
    // (The harness stops egui's animations; the window plays them as egui's own style has them.)
    if !still {
        harness.ctx.all_styles_mut(|s| s.animation_time = egui::Style::default().animation_time);
    }
    harness.run_steps(4);
    let _ = harness.state_mut().execute("ui.dismissReminder", json!({"all": true}));
    // (Long enough for anything that started as the window opened to be over.)
    harness.run_steps(30);
    harness
}

/// Every shape the last frame painted, groups opened.
fn shapes(harness: &Window) -> Vec<Shape> {
    fn open(s: &Shape, out: &mut Vec<Shape>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| open(s, out)),
            s => out.push(s.clone()),
        }
    }
    let mut out = Vec::new();
    harness.output().shapes.iter().for_each(|c| open(&c.shape, &mut out));
    out
}

/// How opaque the reading pane's subject `subject` was drawn: its most opaque point (255 when
/// it is drawn whole).
fn subject_alpha(harness: &Window, subject: &str) -> Option<u8> {
    shapes(harness)
        .iter()
        .filter_map(|s| match s {
            Shape::Text(t) if t.galley.text() == subject && t.galley.job.sections.first().is_some_and(|s| s.format.font_id.size == 17.0) => {
                t.galley.rows.iter().flat_map(|r| r.row.visuals.mesh.vertices.iter()).map(|v| v.color.a()).max()
            }
            _ => None,
        })
        .max()
}

/// The fill of a selected row with the focus, as the list draws it whole.
fn selection_fill(harness: &Window) -> Color32 {
    Tokens::get(&harness.ctx).list_row_layers(false, false, Some(true), false).selection.unwrap()
}

/// The tops of the cards drawn in the selection's own colour, whole (as wide as most of a row).
fn cards(harness: &Window) -> Vec<f32> {
    let fill = selection_fill(harness);
    let mut tops: Vec<f32> = shapes(harness)
        .iter()
        .filter_map(|s| match s {
            Shape::Rect(r) if r.fill == fill && r.rect.width() > 300.0 => Some(r.rect.min.y),
            _ => None,
        })
        .collect();
    tops.dedup();
    tops
}

/// Whether the last frame asked for another at once (something still moving).
fn moving(harness: &Window) -> bool {
    harness.output().viewport_output.get(&egui::ViewportId::ROOT).is_some_and(|v| v.repaint_delay == Duration::ZERO)
}

#[test]
fn row_animations_are_evicted_and_stay_empty_when_disabled() {
    let mut harness = window(900, false);
    let cached = row_motion::cache_size(&harness.ctx);
    assert!(cached > 0);
    for offset in (1..=8).map(|page| page as f32 * 2500.0) {
        harness.ctx.data_mut(|d| d.insert_temp(egui::Id::unique("message_list_scroll_to"), offset));
        harness.run_steps(3);
        assert!(row_motion::cache_size(&harness.ctx) <= cached + 12, "scrolled to {offset}");
    }

    harness.state_mut().execute("ui.animations", json!({"value": "off"})).unwrap();
    harness.run_steps(3);
    assert_eq!(row_motion::cache_size(&harness.ctx), 0);

    harness.state_mut().execute("ui.animations", json!({"value": "on"})).unwrap();
    harness.run_steps(3);
    assert!(row_motion::cache_size(&harness.ctx) > 0);
    harness.state_mut().execute("view.calendar", json!({})).unwrap();
    harness.run_steps(3);
    assert_eq!(row_motion::cache_size(&harness.ctx), 0);
}

/// Two rows next to each other with no heading between them, neither flagged nor shaded, and a
/// third further down: the first, the next, the far one, each with where it is.
fn rows(harness: &mut Window) -> ((Id, Rect), (Id, Rect), (Id, Rect)) {
    let rows = harness.state_mut().session.rows();
    let plain = |id: Id| harness.state().session.mailbox.message(id).is_some_and(|m| m.flag == FlagStatus::None);
    let drawn: Vec<(Id, Rect)> = rows
        .iter()
        .filter(|r| r.members.len() == 1)
        .filter_map(|r| harness.state().hit.rect("message", r.id).map(|rect| (r.id, rect)))
        .filter(|(id, _)| plain(*id))
        .collect();
    let at = drawn.windows(2).position(|w| (w[1].1.min.y - w[0].1.min.y - w[0].1.height()).abs() < 0.5).unwrap();
    let far = drawn.iter().skip(at + 3).find(|(_, r)| r.min.y > drawn[at + 1].1.max.y + 100.0).copied().unwrap();
    (drawn[at], drawn[at + 1], far)
}

fn select(harness: &mut Window, id: Id) {
    harness.state_mut().execute("mail.select", json!({"id": id})).unwrap();
    harness.step();
}

/// Another message picked: the reading pane shows it at once, fainter at first, then whole within
/// a quarter of a second, and then nothing asks for frames.
#[test]
fn the_reading_pane_shows_another_message_coming_in() {
    let mut harness = window(0, false);
    let ((first, _), _, (far, _)) = rows(&mut harness);
    select(&mut harness, first);
    harness.run_steps(20);
    let subject = harness.state().session.mailbox.message(far).unwrap().subject.clone();
    select(&mut harness, far);
    let alpha = subject_alpha(&harness, &subject).expect("the subject is drawn in the first frame");
    assert!(alpha < 250, "it comes in: {alpha}");
    harness.run_steps(15);
    assert_eq!(subject_alpha(&harness, &subject), Some(255));
    harness.run_steps(2);
    assert!(!moving(&harness), "settled, nothing asks for frames");
}

/// The group of the message read is collapsed: its row stands for no message, and what the
/// reading pane says instead comes in as another message would, though the focus is where it was.
#[test]
fn the_reading_pane_asks_for_an_item_coming_in_when_a_group_is_collapsed() {
    const ASKS: &str = "Select an item to read";
    let mut harness = window(0, false);
    let (id, group) = harness.state_mut().session.rows().iter().find_map(|r| r.group.clone().map(|g| (r.id, g))).unwrap();
    select(&mut harness, id);
    harness.run_steps(30);
    let asks = |harness: &Window| {
        shapes(harness).iter().find_map(|s| if let Shape::Text(t) = s { (t.galley.text() == ASKS).then_some(t.fallback_color.a()) } else { None })
    };
    assert_eq!(asks(&harness), None, "a message is read");
    harness.state_mut().execute("view.collapseGroup", json!({"group": group})).unwrap();
    harness.step();
    assert_eq!(harness.state().session.sel.focus(), Some(id), "the focus stays");
    let alpha = asks(&harness).expect("nothing is read");
    assert!(alpha < 250, "it comes in: {alpha}");
    harness.run_steps(15);
    assert_eq!(asks(&harness), Some(255));
}

/// The pointer crosses a row for one frame: its shade is never stronger after it has left.
#[test]
fn a_rows_fade_turned_round_after_one_frame_never_grows() {
    let ctx = egui::Context::default();
    let scope = crate::swipe::Scope { opening: 1, folder: 1, list: egui::Id::unique("crossed list") };
    let shade = |time: f64, on: bool| {
        frame(&ctx, time, true, |ui| {
            let rect = Rect::from_min_size(pos2(10.0, 10.0), vec2(100.0, 20.0));
            row_motion::RowMotion::new(ui, rect, scope, (1, 0)).toward("pointer", on, crate::motion::HOVER)
        })
    };
    assert_eq!(shade(0.0, false), 0.0);
    let shown = shade(1.0, true);
    assert!(shown > 0.0 && shown < 1.0, "{shown}");
    let after = shade(1.0 + 1.0 / 60.0, false);
    assert!(after < shown, "{shown}, then {after}");
}

/// A row picked further away: its card comes in where it is, and is whole within a quarter of a
/// second. One step down to the next row: the card glides there, between the two rows at first.
#[test]
fn the_selection_comes_in_and_glides_to_the_next_row() {
    let mut harness = window(0, false);
    let ((first, a), (next, b), (far, c)) = rows(&mut harness);
    select(&mut harness, first);
    harness.run_steps(20);
    assert_eq!(cards(&harness), vec![a.min.y + 1.0], "at rest, the card is on the row picked");

    select(&mut harness, far);
    assert!(!cards(&harness).contains(&(c.min.y + 1.0)), "the far row's card comes in, not whole at once");
    harness.run_steps(15);
    assert_eq!(cards(&harness), vec![c.min.y + 1.0]);

    select(&mut harness, first);
    harness.run_steps(20);
    select(&mut harness, next);
    let tops = cards(&harness);
    assert!(tops.len() == 1 && tops[0] > a.min.y + 1.0 && tops[0] < b.min.y + 1.0, "between the rows: {tops:?} ({a:?}, {b:?})");
    // Where a row can be clicked doesn't move with it.
    assert_eq!(harness.state().hit.rect("message", next), Some(b));
    harness.run_steps(15);
    assert_eq!(cards(&harness), vec![b.min.y + 1.0]);
    harness.run_steps(2);
    assert!(!moving(&harness));
}

/// The pointer's shade on a row fades in, and a message marked unread has its dot fade in: each
/// partly drawn in the first frame and whole within a quarter of a second.
#[test]
fn the_pointers_shade_and_the_unread_dot_fade_in() {
    let mut harness = window(0, false);
    let (_, _, (far, c)) = rows(&mut harness);
    let t = Tokens::get(&harness.ctx);
    let shade = t.list_row_layers(false, false, None, true).hover.unwrap();
    let shaded = |harness: &Window| {
        shapes(harness).iter().find_map(|s| match s {
            Shape::Rect(r) if c.contains_rect(r.rect) && r.rect.width() > 300.0 && r.fill.a() > 0 => Some(r.fill),
            _ => None,
        })
    };
    harness.event(egui::Event::PointerMoved(pos2(c.center().x - 100.0, c.center().y)));
    harness.step();
    let first = shaded(&harness).expect("a shade in the first frame");
    assert!(first != shade && first.a() < shade.a(), "{first:?} {shade:?}");
    harness.run_steps(15);
    assert_eq!(shaded(&harness), Some(shade));

    let dot = |harness: &Window| {
        shapes(harness).iter().find_map(|s| match s {
            Shape::Circle(d) if c.contains(d.center) && d.fill.a() > 0 => Some(d.fill),
            _ => None,
        })
    };
    harness.event(egui::Event::PointerMoved(pos2(5.0, 5.0)));
    harness.run_steps(15);
    if harness.state().session.mailbox.message(far).is_some_and(|m| !m.read) {
        harness.state_mut().execute("mail.markRead", json!({"ids": [far]})).unwrap();
        harness.run_steps(15);
    }
    assert_eq!(dot(&harness), None);
    harness.state_mut().execute("mail.markUnread", json!({"ids": [far]})).unwrap();
    harness.step();
    let first = dot(&harness).expect("the dot in the first frame");
    assert!(first != t.accent && first.a() < t.accent.a(), "{first:?}");
    harness.run_steps(15);
    assert_eq!(dot(&harness), Some(t.accent));
    harness.run_steps(2);
    assert!(!moving(&harness));
}

#[test]
fn quick_actions_fade_out_after_their_hit_targets_are_removed() {
    let icon_alpha = |harness: &Window, at: Rect, flag: bool| {
        shapes(harness)
            .into_iter()
            .filter(|s| at.contains_rect(s.visual_bounding_rect()))
            .filter_map(|s| match s {
                Shape::Mesh(mesh) if flag => mesh.vertices.iter().map(|v| v.color.a()).max(),
                Shape::Path(path) if !flag => match path.stroke.color {
                    egui::epaint::ColorMode::Solid(color) => Some(color.a()),
                    _ => None,
                },
                _ => None,
            })
            .max()
            .unwrap_or(0)
    };

    for still in [false, true] {
        let mut harness = window(0, still);
        harness.state_mut().execute("view.readingPane", json!({"value": "off"})).unwrap();
        harness.state_mut().execute("view.columns", json!({"enabled": true})).unwrap();
        harness.run_steps(15);
        let (_, _, (id, row)) = rows(&mut harness);
        harness.state_mut().execute("mail.toggleFlag", json!({"ids": [id]})).unwrap();
        harness.event(egui::Event::PointerMoved(row.center()));
        harness.run_steps(15);

        let (delete, flag) = ("messageDelete", "messageFlag");
        let delete_at = harness.state().hit.rect(delete, id).unwrap();
        let flag_at = harness.state().hit.rect(flag, id).unwrap();
        let opacity = |harness: &Window| [icon_alpha(harness, delete_at, false), icon_alpha(harness, flag_at, true)];
        assert_eq!(opacity(&harness), [255, 255]);

        harness.event(egui::Event::PointerMoved(pos2(5.0, 5.0)));
        harness.step();
        assert!(harness.state().hit.rect(delete, id).is_none() && harness.state().hit.rect(flag, id).is_none());
        let fading = opacity(&harness);
        if still {
            assert_eq!(fading, [0, 0]);
        } else {
            assert!(fading.iter().all(|alpha| (1..255).contains(alpha)), "{fading:?}");
            harness.run_steps(15);
            assert_eq!(opacity(&harness), [0, 0]);
        }
    }
}

/// With Animations off, everything is where it ends in the very frame it changes.
#[test]
fn with_animations_off_everything_is_where_it_ends_at_once() {
    let mut harness = window(0, true);
    let ((first, _), (next, b), (far, c)) = rows(&mut harness);
    select(&mut harness, first);
    harness.step();
    let subject = harness.state().session.mailbox.message(far).unwrap().subject.clone();
    select(&mut harness, far);
    assert_eq!(subject_alpha(&harness, &subject), Some(255));
    assert_eq!(cards(&harness), vec![c.min.y + 1.0]);
    select(&mut harness, first);
    select(&mut harness, next);
    assert_eq!(cards(&harness), vec![b.min.y + 1.0]);
    // (A frame or two for the list to bring the row into view, far shorter than any fade.)
    harness.run_steps(2);
    assert!(!moving(&harness));
    // A row under the pointer is shaded at once.
    let shade = Tokens::get(&harness.ctx).list_row_layers(false, false, None, true).hover.unwrap();
    harness.event(egui::Event::PointerMoved(c.center()));
    harness.step();
    harness.step();
    assert!(shapes(&harness).iter().any(|s| matches!(s, Shape::Rect(r) if r.fill == shade && c.contains_rect(r.rect))));
}

/// Scrolling the list starts nothing: the rows that come into view are drawn as they are.
#[test]
fn scrolling_alone_starts_nothing() {
    let mut harness = window(60, false);
    let ((first, _), ..) = rows(&mut harness);
    select(&mut harness, first);
    harness.run_steps(30);
    assert!(!moving(&harness));
    for to in [900.0f32, 2400.0, 0.0] {
        harness.ctx.data_mut(|d| d.insert_temp(egui::Id::unique("message_list_scroll_to"), to));
        harness.step();
        harness.step();
        assert!(!moving(&harness), "scrolled to {to}");
    }
}

/// Runs one frame at `time` seconds with animations playing or not.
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

/// The mark of what is chosen (the list's and Gmail's tabs, the suggestion the arrow keys chose):
/// where it is at once the first time; gliding from where it was when the choice changes, and only
/// then (a layout changing under it is followed exactly); coming in when nothing was chosen and
/// going where it was when nothing is; at once with animations off.
#[test]
fn a_mark_glides_only_when_the_choice_changes() {
    let ctx = egui::Context::default();
    let id = egui::Id::unique("mark");
    let at = |x: f32| Rect::from_min_size(pos2(x, 40.0), vec2(30.0, 2.0));
    let origin = pos2(100.0, 0.0);
    let mark = |time: f64, plays: bool, key: Option<u8>, target: Option<Rect>| frame(&ctx, time, plays, |ui| marker(ui, id, key, origin, target));
    assert_eq!(mark(0.0, true, Some(1), Some(at(110.0))), Some((at(110.0), 1.0)));
    // The same choice, its tab wider or further on: there at once.
    assert_eq!(mark(0.1, true, Some(1), Some(at(125.0))), Some((at(125.0), 1.0)));
    // Another: from where it was toward the new place, and there within its time.
    let (r, strength) = mark(0.2, true, Some(2), Some(at(200.0))).unwrap();
    assert!(r.min.x > 125.0 && r.min.x < 200.0 && strength == 1.0, "{r:?}");
    assert!(ctx.has_requested_repaint());
    assert_eq!(mark(0.45, true, Some(2), Some(at(200.0))), Some((at(200.0), 1.0)));
    // Nothing chosen: it goes where it was, then is gone.
    let (r, strength) = mark(1.0, true, None, None).unwrap();
    assert!(r == at(200.0) && strength < 1.0, "{strength}");
    assert_eq!(mark(1.3, true, None, None), None);
    // Chosen again: it comes in where it is.
    let (r, strength) = mark(2.0, true, Some(3), Some(at(150.0))).unwrap();
    assert!(r == at(150.0) && strength > 0.0 && strength < 1.0, "{strength}");
    // Off: where it ends, at once.
    assert_eq!(mark(3.0, false, Some(1), Some(at(110.0))), Some((at(110.0), 1.0)));
    assert_eq!(mark(3.1, false, None, None), None);
}
