// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File › Options › Animations (#1183): the command, `ui.json`, what egui is told, and the
//! system's setting.

use std::cell::Cell;
use std::rc::Rc;

use mailcraft_engine::Session;
use serde_json::{Value, json};

use crate::motion::{Motion, Tracker};
use crate::{MailApp, Services, UiState};

const NOW: i64 = 1_791_993_600;

fn app(system: Option<bool>) -> MailApp {
    let mut services = Services::default();
    if let Some(on) = system {
        services.animations_enabled = Some(Box::new(move || on));
    }
    let mut a = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), services);
    a.autosave = false;
    a
}

/// Whether egui animates after a frame of `a`'s logic.
fn animates(a: &mut MailApp, ctx: &egui::Context) -> bool {
    a.logic(ctx);
    let style = ctx.global_style();
    let time = style.animation_time;
    assert_eq!(time > 0.0, style.scroll_animation != egui::style::ScrollAnimation::none(), "scrolling follows the same choice");
    time > 0.0
}

#[test]
fn the_command_sets_the_choice_and_refuses_anything_else() {
    let mut a = app(None);
    assert_eq!(a.ui.animations, Motion::System);
    for (value, motion) in [("off", Motion::Off), ("on", Motion::On), (" system ", Motion::System), ("off", Motion::Off)] {
        assert_eq!(a.execute("ui.animations", json!({"value": value})).unwrap()["value"], motion.code());
        assert_eq!(a.ui.animations, motion);
    }
    for junk in
        [json!({}), json!(null), json!([]), json!({"value": "fast"}), json!({"value": false}), json!({"value": null}), json!({"value": ["on"]})]
    {
        assert!(a.execute("ui.animations", junk).is_err());
    }
    assert_eq!(a.ui.animations, Motion::Off);
}

#[test]
fn the_choice_is_saved_and_a_missing_or_unreadable_one_follows_the_system() {
    let ui = UiState { animations: Motion::Off, ..UiState::default() };
    let saved: Value = serde_json::to_value(&ui).unwrap();
    assert_eq!(saved["animations"], "off");
    let back: UiState = serde_json::from_value(saved).unwrap();
    assert_eq!(back.animations, Motion::Off);
    // A file from before there was a choice, and one with a value that isn't one: the rest is kept.
    let old: UiState = serde_json::from_value(json!({"theme": "dark"})).unwrap();
    assert_eq!((old.animations, old.theme), (Motion::System, crate::theme::Appearance::Dark));
    for junk in [json!("slow"), json!(5), json!(null), json!([1]), json!({"a": 1}), json!(true)] {
        let bad: UiState = serde_json::from_value(json!({"theme": "dark", "animations": junk})).unwrap();
        assert_eq!((bad.animations, bad.theme), (Motion::System, crate::theme::Appearance::Dark));
    }
}

/// Off stops egui's animations whatever the system says, On plays them whatever it says, and Use
/// system setting follows it; where it says nothing they play.
#[test]
fn the_window_follows_the_choice_and_the_system() {
    for (system, follows) in [(Some(false), false), (Some(true), true), (None, true)] {
        let mut a = app(system);
        let ctx = egui::Context::default();
        assert_eq!(animates(&mut a, &ctx), follows, "system {system:?}");
        a.execute("ui.animations", json!({"value": "off"})).unwrap();
        assert!(!animates(&mut a, &ctx));
        a.execute("ui.animations", json!({"value": "on"})).unwrap();
        assert!(animates(&mut a, &ctx));
        assert_eq!(ctx.global_style().animation_time, egui::Style::default().animation_time);
        a.execute("ui.animations", json!({"value": "system"})).unwrap();
        assert_eq!(animates(&mut a, &ctx), follows);
    }
}

/// A change of theme doesn't bring animations back.
#[test]
fn a_new_theme_keeps_animations_off() {
    let mut a = app(None);
    let ctx = egui::Context::default();
    a.execute("ui.animations", json!({"value": "off"})).unwrap();
    assert!(!animates(&mut a, &ctx));
    for theme in ["dark", "light"] {
        a.execute("ui.theme", json!({"value": theme})).unwrap();
        a.execute("ui.highContrast", json!({"on": theme == "dark"})).unwrap();
        assert!(!animates(&mut a, &ctx), "{theme}");
    }
}

/// The system is asked once every few seconds at most, not every frame.
#[test]
fn the_system_is_asked_again_only_after_a_while() {
    let asked = Rc::new(Cell::new(0));
    let counted = asked.clone();
    let ask = move || {
        counted.set(counted.get() + 1);
        false
    };
    let mut tracker = Tracker::default();
    assert_eq!(tracker.system(0.0, Some(&ask)), Some(false));
    assert_eq!(tracker.system(1.0, Some(&ask)), Some(false));
    assert_eq!(tracker.system(4.9, Some(&ask)), Some(false));
    assert_eq!(asked.get(), 1);
    assert_eq!(tracker.system(5.0, Some(&ask)), Some(false));
    assert_eq!(asked.get(), 2);
    // A clock that went back asks again rather than trusting an answer from the future.
    assert_eq!(tracker.system(1.0, Some(&ask)), Some(false));
    assert_eq!(asked.get(), 3);
    assert_eq!(tracker.system(9.0, None), None);
}

fn click(harness: &mut egui_kittest::Harness<'static, MailApp>, pos: egui::Pos2) {
    harness.event(egui::Event::PointerMoved(pos));
    harness.step();
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        harness.step();
    }
    harness.run_steps(3);
}

/// File › Options › General has the choice, in both themes.
#[test]
fn the_choice_is_in_options() {
    use egui_kittest::kittest::Queryable as _;
    for theme in ["light", "dark"] {
        let mut a = app(None);
        a.session.driver.set_auto_sync(false);
        a.execute("ui.theme", json!({"value": theme})).unwrap();
        let mut harness = egui_kittest::Harness::builder()
            .with_accessibility_check(false)
            .allow_missing_glyphs()
            .with_size(egui::vec2(1280.0, 800.0))
            .with_step_dt(1.0 / 60.0)
            .build_ui_state(
                |ui, app: &mut MailApp| {
                    let ctx = ui.ctx().clone();
                    app.logic(&ctx);
                    app.ui(ui);
                },
                a,
            );
        harness.run_steps(4);
        let _ = harness.state_mut().execute("ui.dismissReminder", json!({"all": true}));
        harness.state_mut().execute("ui.backstage", json!({"value": true, "page": "options"})).unwrap();
        harness.run_steps(4);
        if let Ok(dir) = std::env::var("MAILCRAFT_SHOTS_DIR") {
            harness.render().unwrap().save(std::path::Path::new(&dir).join(format!("animations-{theme}.png"))).unwrap();
        }
        // Chosen there, it is the window's at once.
        let combo = harness.state().hit.rect("optionAnimations", 0).expect("the choice in File › Options");
        click(&mut harness, combo.center());
        harness.query_by_label("Never play").expect("its items").click();
        harness.run_steps(3);
        assert_eq!(harness.state().ui.animations, Motion::Off, "{theme}");
        assert_eq!(harness.ctx.global_style().animation_time, 0.0);
    }
}

/// The system is asked only while the choice is to follow it.
#[test]
fn the_system_is_asked_only_to_follow_it() {
    let asked = Rc::new(Cell::new(0));
    let counted = asked.clone();
    let ask = move || {
        counted.set(counted.get() + 1);
        false
    };
    let mut tracker = Tracker::default();
    assert!(tracker.plays(Motion::On, 0.0, Some(&ask)));
    assert!(!tracker.plays(Motion::Off, 10.0, Some(&ask)));
    assert_eq!(asked.get(), 0);
    assert!(!tracker.plays(Motion::System, 20.0, Some(&ask)));
    assert_eq!(asked.get(), 1);
}

/// While animations play the styles are left as they are, and stopping them and playing them
/// again gives back what the styles had.
#[test]
fn playing_again_gives_back_what_the_styles_had() {
    let ctx = egui::Context::default();
    ctx.all_styles_mut(|s| s.animation_time = 0.2);
    let mut tracker = Tracker::default();
    tracker.apply(&ctx, true);
    assert_eq!(ctx.global_style().animation_time, 0.2);
    tracker.apply(&ctx, false);
    assert_eq!(ctx.global_style().animation_time, 0.0);
    tracker.apply(&ctx, true);
    assert_eq!(ctx.global_style().animation_time, 0.2);
}

/// Animations stopped while the mailbox is read stay stoppable and come back once it is open:
/// the window that takes over keeps what the styles had before (#1183, CodeRabbit on the PR).
#[test]
fn the_window_that_takes_over_from_the_opening_one_can_play_them_again() {
    use crate::opening::{Arrival, Build, Opening};
    let off = UiState { animations: Motion::Off, ..UiState::default() };
    let (tx, rx) = std::sync::mpsc::channel();
    let kept = off.clone();
    let build: Build = Box::new(move |arrival: Arrival| {
        let mut app = MailApp::new(Session::at(arrival.mailbox, NOW, 0), Services::default());
        app.autosave = false;
        app.ui = kept;
        app
    });
    let progress = std::sync::Arc::new(mailcraft_engine::io::OpenProgress::default());
    let mut a = MailApp::opening(Opening::new(rx, progress, build), Some(off), None);
    let ctx = egui::Context::default();
    assert!(!animates(&mut a, &ctx), "off while the mailbox is read");
    tx.send(Arrival::opened(mailcraft_engine::sample::mailbox(NOW, 0), None)).unwrap();
    a.logic(&ctx);
    assert!(a.opening.is_none(), "the mailbox is open");
    assert!(!animates(&mut a, &ctx), "still off once it is open");
    a.execute("ui.animations", json!({"value": "on"})).unwrap();
    assert!(animates(&mut a, &ctx));
    assert_eq!(ctx.global_style().animation_time, egui::Style::default().animation_time);
}

// The window's own animations: the helpers they are built from.

use crate::motion;

/// Runs one frame at `time` seconds, `dt` apart from the last, with animations playing or not.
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

/// A glide starts where it is, moves eased toward a new target, gets there within its time and
/// then asks for no more frames; with animations off it jumps.
#[test]
fn a_glide_starts_in_place_and_settles() {
    let ctx = egui::Context::default();
    let id = egui::Id::unique("glide");
    assert_eq!(frame(&ctx, 0.0, true, |ui| motion::glide(ui, id, 10.0, motion::GLIDE)), 10.0);
    assert_eq!(frame(&ctx, 0.1, true, |ui| motion::glide(ui, id, 10.0, motion::GLIDE)), 10.0);
    let first = frame(&ctx, 0.2, true, |ui| motion::glide(ui, id, 110.0, motion::GLIDE));
    assert!(first > 10.0 && first < 110.0, "{first}");
    let later = frame(&ctx, 0.28, true, |ui| motion::glide(ui, id, 110.0, motion::GLIDE));
    assert!(later > first && later < 110.0, "{later}");
    assert_eq!(frame(&ctx, 0.2 + f64::from(motion::GLIDE), true, |ui| motion::glide(ui, id, 110.0, motion::GLIDE)), 110.0);
    // Changed again halfway, it turns from where it is rather than jumping back.
    frame(&ctx, 1.0, true, |ui| motion::glide(ui, id, 0.0, motion::GLIDE));
    let mid = frame(&ctx, 1.05, true, |ui| motion::glide(ui, id, 0.0, motion::GLIDE));
    let turned = frame(&ctx, 1.06, true, |ui| motion::glide(ui, id, 200.0, motion::GLIDE));
    assert!(turned >= mid - 0.01 && turned < 200.0, "{mid} {turned}");
    // Off: where it ends, at once.
    assert_eq!(frame(&ctx, 2.0, false, |ui| motion::glide(ui, id, -40.0, motion::GLIDE)), -40.0);
    // Not a number: given back, never kept (it would ask for frames forever).
    assert!(frame(&ctx, 3.0, true, |ui| motion::glide(ui, id, f32::NAN, motion::GLIDE)).is_nan());
    assert_eq!(frame(&ctx, 3.1, true, |ui| motion::glide(ui, id, -40.0, motion::GLIDE)), -40.0);
}

/// What a pane shows is in at once the first time, and comes in when it changes; off, at once.
#[test]
fn appearing_is_for_changes_only() {
    let ctx = egui::Context::default();
    let id = egui::Id::unique("pane");
    assert_eq!(frame(&ctx, 0.0, true, |ui| motion::appear(ui, id, 1, motion::APPEAR)), 1.0);
    assert_eq!(frame(&ctx, 0.1, true, |ui| motion::appear(ui, id, 1, motion::APPEAR)), 1.0);
    let start = frame(&ctx, 0.2, true, |ui| motion::appear(ui, id, 2, motion::APPEAR));
    assert!(start > 0.0 && start < 1.0, "{start}");
    assert!(ctx.has_requested_repaint());
    let later = frame(&ctx, 0.3, true, |ui| motion::appear(ui, id, 2, motion::APPEAR));
    assert!(later > start && later < 1.0, "{later}");
    assert_eq!(frame(&ctx, 0.2 + f64::from(motion::APPEAR), true, |ui| motion::appear(ui, id, 2, motion::APPEAR)), 1.0);
    assert_eq!(frame(&ctx, 1.0, false, |ui| motion::appear(ui, id, 3, motion::APPEAR)), 1.0);
    // Faded in, the content is drawn fainter but where it is.
    let faint = frame(&ctx, 2.0, true, |ui| {
        motion::fade_in(ui, id, 4);
        ui.opacity()
    });
    assert!((0.25..1.0).contains(&faint), "{faint}");
    assert_eq!(motion::rise(0.0), motion::RISE);
    assert_eq!(motion::rise(1.0), 0.0);
    assert_eq!(motion::rise(f32::NAN), 0.0);
}

/// A button's fill fades from its rest to its hover colour; mixing from transparent is the colour
/// at that opacity, and junk amounts never leave the two colours.
#[test]
fn fills_mix_between_their_colours() {
    let hover = egui::Color32::from_rgb(200, 100, 50);
    assert_eq!(motion::mix(egui::Color32::TRANSPARENT, hover, 0.0), egui::Color32::TRANSPARENT);
    assert_eq!(motion::mix(egui::Color32::TRANSPARENT, hover, 1.0), hover);
    assert_eq!(motion::mix(egui::Color32::TRANSPARENT, hover, 7.0), hover);
    assert_eq!(motion::mix(egui::Color32::TRANSPARENT, hover, -1.0), egui::Color32::TRANSPARENT);
    assert_eq!(motion::mix(egui::Color32::TRANSPARENT, hover, f32::NAN), hover);
    let half = motion::mix(egui::Color32::TRANSPARENT, hover, 0.5);
    assert!(half.a() > 100 && half.a() < 155, "{half:?}");
    let r = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(80.0, 26.0));
    assert_eq!(motion::pushed(r, 0.0), r);
    let p = motion::pushed(r, 1.0);
    assert!(r.contains_rect(p) && p != r && (r.width() - p.width()) <= 3.0, "{p:?}");
    assert_eq!(motion::pushed(r, f32::NAN), r);
}

/// A change made while animations are off is where it ends, and isn't played afterwards when
/// they are turned on again just after.
#[test]
fn a_change_made_with_animations_off_is_not_played_later() {
    let ctx = egui::Context::default();
    let (pane, marker) = (egui::Id::unique("pane_off"), egui::Id::unique("glide_off"));
    frame(&ctx, 0.0, true, |ui| (motion::appear(ui, pane, 1, motion::APPEAR), motion::glide(ui, marker, 0.0, motion::GLIDE)));
    assert_eq!(
        frame(&ctx, 1.0, false, |ui| (motion::appear(ui, pane, 2, motion::APPEAR), motion::glide(ui, marker, 50.0, motion::GLIDE))),
        (1.0, 50.0)
    );
    assert_eq!(
        frame(&ctx, 1.02, true, |ui| (motion::appear(ui, pane, 2, motion::APPEAR), motion::glide(ui, marker, 50.0, motion::GLIDE))),
        (1.0, 50.0)
    );
    // Turned on, the next change plays again.
    let (shown, at) = frame(&ctx, 2.0, true, |ui| (motion::appear(ui, pane, 3, motion::APPEAR), motion::glide(ui, marker, 100.0, motion::GLIDE)));
    assert!(shown < 1.0 && at > 50.0 && at < 100.0, "{shown} {at}");
}

/// What comes in with `rise_in` is painted below its place and fainter, then in its place; what
/// can be clicked is where it is laid out from the first frame. `shift` leaves alone a range that
/// isn't there.
#[test]
fn rising_in_moves_only_what_is_painted() {
    let ctx = egui::Context::default();
    let id = egui::Id::unique("rising");
    let place = egui::Rect::from_min_size(egui::pos2(20.0, 40.0), egui::vec2(100.0, 30.0));
    let draw = |time: f64, plays: bool, key: u32| {
        ctx.all_styles_mut(|s| s.animation_time = if plays { 1.0 / 12.0 } else { 0.0 });
        let input = egui::RawInput { time: Some(time), predicted_dt: 1.0 / 60.0, ..Default::default() };
        let mut clicked_at = None;
        let mut out = ctx.run_ui(input, |ui| {
            let resp = motion::rise_in(ui, id, key, |ui| {
                let resp = ui.allocate_rect(place, egui::Sense::click());
                ui.painter().rect_filled(place, 0.0, egui::Color32::RED);
                resp
            });
            clicked_at = Some(resp.rect);
            // Whatever comes after is its own.
            assert_eq!(ui.opacity(), 1.0);
        });
        out.textures_delta.clear();
        let painted = out.shapes.iter().find_map(|c| match &c.shape {
            egui::Shape::Rect(r) if r.fill.r() > 0 && r.fill.g() == 0 => Some((r.rect, r.fill.a())),
            _ => None,
        });
        (clicked_at.unwrap(), painted.unwrap())
    };
    assert_eq!(draw(0.0, true, 1), (place, (place, 255)), "in at once the first time");
    let (clicked, (painted, alpha)) = draw(0.5, true, 2);
    assert_eq!(clicked, place, "clicked where it is laid out");
    assert!(painted.min.y > place.min.y && painted.min.y <= place.min.y + motion::RISE, "{painted:?}");
    assert_eq!(painted.size(), place.size());
    assert!(alpha < 255);
    assert_eq!(draw(0.5 + f64::from(motion::APPEAR) + 0.01, true, 2), (place, (place, 255)));
    assert_eq!(draw(1.0, false, 3), (place, (place, 255)), "off: at once");
    // A mark from beyond what was painted (another pass, another layer) moves nothing.
    let input = egui::RawInput { time: Some(2.0), ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| {
        ui.painter().rect_filled(place, 0.0, egui::Color32::RED);
        motion::shift(ui, egui::layers::ShapeIdx(usize::MAX), egui::vec2(0.0, 10.0));
        motion::shift(ui, motion::mark(ui), egui::vec2(f32::NAN, 10.0));
    });
    out.textures_delta.clear();
    assert!(out.shapes.iter().any(|c| matches!(&c.shape, egui::Shape::Rect(r) if r.rect == place)));
}

/// A glide or a change halfway when animations are turned off is where it ends; turned on again
/// before its time is up, it isn't taken up again (nothing jumps back), with the same target and
/// the same thing shown.
#[test]
fn a_change_stopped_halfway_is_not_taken_up_again() {
    let ctx = egui::Context::default();
    let (pane, marker) = (egui::Id::unique("pane_halfway"), egui::Id::unique("glide_halfway"));
    let both = |time: f64, plays: bool, key: u32, target: f32| {
        frame(&ctx, time, plays, |ui| (motion::appear(ui, pane, key, motion::APPEAR), motion::glide(ui, marker, target, motion::GLIDE)))
    };
    both(0.0, true, 1, 0.0);
    let (shown, at) = both(1.0, true, 2, 100.0);
    assert!(shown < 1.0 && at < 100.0, "on its way: {shown} {at}");
    assert_eq!(both(1.05, false, 2, 100.0), (1.0, 100.0), "off: where it ends");
    assert_eq!(both(1.08, true, 2, 100.0), (1.0, 100.0), "on again before its time: still there");
    assert!(!ctx.has_requested_repaint());
}

/// Turned round halfway (the pointer leaves a button before its fade is over), a fade goes back
/// from where it was painted: the opacity never jumps to where the other way's curve would have it.
#[test]
fn a_fade_turned_round_halfway_goes_back_from_where_it_is() {
    const STEP: f64 = 1.0 / 60.0;
    let ctx = egui::Context::default();
    let (id, scope) = (egui::Id::unique("turned"), egui::Id::unique("turned_pieces"));
    // (A second long, so that a frame moves it little and a jump stands out.)
    let both = |time: f64, on: bool| frame(&ctx, time, true, |ui| (motion::toward(ui, id, on, 1.0), motion::toward_drawn(ui, scope, id, on, 1.0)));
    assert_eq!(both(0.0, false), (0.0, 0.0), "where it is said to be at first");
    let mut time = 1.0;
    let mut shown = both(time, true);
    while time < 1.5 {
        time += STEP;
        shown = both(time, true);
    }
    assert!(shown.0 > 0.5 && shown.0 < 1.0 && shown.0 == shown.1, "on its way in: {shown:?}");
    let mut was = shown;
    for _ in 0..90 {
        time += STEP;
        let now = both(time, false);
        for (before, after) in [(was.0, now.0), (was.1, now.1)] {
            assert!(after <= before && before - after < 0.1, "back down smoothly, from {before} to {after}");
        }
        was = now;
    }
    assert!(was.0 < 0.01 && was.1 < 0.01, "and out: {was:?}");
}

/// What [`motion::toward_drawn`] keeps goes once a pass doesn't draw it: drawn again later, it
/// starts where it is said to be, while one drawn all along fades from where it was. Off, nothing
/// is kept at all.
#[test]
fn fades_of_what_comes_and_goes_are_kept_only_while_drawn() {
    let ctx = egui::Context::default();
    let scope = egui::Id::unique("pieces");
    let (kept, gone, other) = (egui::Id::unique("kept"), egui::Id::unique("gone"), egui::Id::unique("other"));
    let draw = |time: f64, plays: bool, pieces: &[(egui::Id, bool)]| {
        frame(&ctx, time, plays, |ui| pieces.iter().map(|(id, on)| motion::toward_drawn(ui, scope, *id, *on, motion::HOVER)).collect::<Vec<_>>())
    };
    draw(0.0, true, &[(kept, false), (gone, false)]);
    draw(0.1, true, &[(kept, true), (gone, true)]);
    assert_eq!(draw(1.0, true, &[(kept, true), (gone, true)]), [1.0, 1.0], "both in");
    // A pass draws the one and not the other (the calendar paged on), then both are drawn again.
    draw(1.1, true, &[(kept, true), (other, false)]);
    let [k, g] = draw(1.2, true, &[(kept, false), (gone, false)])[..] else { panic!("two") };
    assert!(k > 0.0 && k < 1.0, "drawn all along: fades out from where it was ({k})");
    assert_eq!(g, 0.0, "let go of: starts afresh where it is said to be");
    // A pass that doesn't draw any of them lets all of them go.
    draw(2.0, true, &[(kept, true)]);
    frame(&ctx, 2.1, true, |_| ());
    assert_eq!(draw(2.2, true, &[(kept, false)]), [0.0]);
    // Off: where they end, and nothing is kept, here or for a glide (what was kept goes at once).
    let kept_on = ctx.data(|d| d.len());
    assert_eq!(draw(3.0, false, &[(kept, true)]), [1.0]);
    let before = ctx.data(|d| d.len());
    assert!(before < kept_on, "let go of: {kept_on} then {before}");
    let many: Vec<(egui::Id, bool)> = (0..50).map(|i| (egui::Id::unique(("off", i)), i % 2 == 0)).collect();
    let shown = draw(3.1, false, &many);
    assert!(shown.iter().zip(&many).all(|(v, (_, on))| *v == if *on { 1.0 } else { 0.0 }));
    frame(&ctx, 3.2, false, |ui| {
        for (id, on) in &many {
            motion::toward(ui, *id, *on, motion::HOVER);
        }
    });
    assert_eq!(ctx.data(|d| d.len()), before, "nothing kept with animations off");
}

/// Turned round after its very first frame (the pointer only crosses a button), a fade goes back
/// from what that frame painted: it is never stronger after the pointer has left.
#[test]
fn a_fade_turned_round_after_one_frame_never_grows() {
    const STEP: f64 = 1.0 / 60.0;
    let ctx = egui::Context::default();
    let (id, scope) = (egui::Id::unique("crossed"), egui::Id::unique("crossed_pieces"));
    let both = |time: f64, on: bool| {
        frame(&ctx, time, true, |ui| (motion::toward(ui, id, on, motion::HOVER), motion::toward_drawn(ui, scope, id, on, motion::HOVER)))
    };
    both(0.0, false);
    let shown = both(1.0, true);
    assert!(shown.0 > 0.0 && shown.0 < 1.0 && shown.0 == shown.1, "its first frame: {shown:?}");
    let after = both(1.0 + STEP, false);
    assert!(after.0 < shown.0 && after.1 < shown.1, "{shown:?}, then {after:?}");
}

/// What changes while it isn't drawn (a dialog closed on its fifth row and opened again on the
/// first, a button greyed under the pointer, a module changed under File) is where it ends when it
/// is drawn again: a change nobody saw isn't played afterwards. The next one in sight is.
#[test]
fn what_changes_out_of_sight_is_not_played_when_it_comes_back() {
    let ctx = egui::Context::default();
    let (fade, marker, pane) = (egui::Id::unique("fade_away"), egui::Id::unique("glide_away"), egui::Id::unique("pane_away"));
    let draw = |time: f64, on: bool, target: f32, key: u32| {
        frame(&ctx, time, true, |ui| {
            (
                motion::toward(ui, fade, on, motion::HOVER),
                motion::glide(ui, marker, target, motion::GLIDE),
                motion::appear(ui, pane, key, motion::APPEAR),
            )
        })
    };
    draw(0.0, false, 0.0, 1);
    assert_eq!(draw(0.1, false, 0.0, 1), (0.0, 0.0, 1.0));
    frame(&ctx, 0.2, true, |_| ());
    assert_eq!(draw(0.3, true, 100.0, 2), (1.0, 100.0, 1.0), "where it ends");
    assert_eq!(draw(0.32, true, 100.0, 2), (1.0, 100.0, 1.0), "and it stays there");
    let (faded, at, shown) = draw(1.0, false, 0.0, 3);
    assert!(faded > 0.0 && faded < 1.0 && at > 0.0 && at < 100.0 && shown < 1.0, "in sight it plays: {faded} {at} {shown}");
    // Out of sight on its way: where it ends as well.
    frame(&ctx, 1.02, true, |_| ());
    assert_eq!(draw(1.04, false, 0.0, 3), (0.0, 0.0, 1.0));
}
