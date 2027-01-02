// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What takes the window's place comes in (#1183's choice stops it): File slides in as it opens and
//! the window comes back as it closes; a reply takes the reading pane's place rising into it. Only
//! what is painted moves: what can be clicked is where it is from the first frame.

use egui::epaint::ClippedShape;
use egui::{Pos2, Rect, vec2};
use mailcraft_engine::Session;
use serde_json::json;

use crate::{MailApp, Services, motion};

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;

fn app() -> MailApp {
    let mut app = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
    app.autosave = false;
    app.session.driver.set_auto_sync(false);
    let _ = app.execute("ui.dismissReminder", json!({"all": true}));
    app
}

/// One frame of the whole window at `time` seconds, 1280 × 800, with animations playing or not:
/// what was painted.
fn frame(ctx: &egui::Context, app: &mut MailApp, time: f64, plays: bool) -> Vec<ClippedShape> {
    let _ = app.execute("ui.animations", json!({"value": if plays { "on" } else { "off" }}));
    ctx.all_styles_mut(|s| s.animation_time = if plays { 1.0 / 12.0 } else { 0.0 });
    let input = egui::RawInput {
        time: Some(time),
        predicted_dt: 1.0 / 60.0,
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0))),
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| {
        let ctx = ui.ctx().clone();
        app.logic(&ctx);
        app.ui(ui);
    });
    out.textures_delta.clear();
    out.shapes
}

/// File's column of pages: the rectangle 210 wide and the window's height (less a title bar), and
/// how opaque it is painted.
fn column(shapes: &[ClippedShape]) -> Option<(Rect, u8)> {
    shapes.iter().find_map(|c| match &c.shape {
        egui::Shape::Rect(r) if (r.rect.width() - 210.0).abs() < 0.01 && r.rect.height() > 600.0 => Some((r.rect, r.fill.a())),
        _ => None,
    })
}

/// The most opaque text painted within `area`, and where the highest of those is. (Only within:
/// what is over the window in layers of its own, the sync bar's line say, comes and goes by
/// itself.)
fn texts_in(shapes: &[ClippedShape], area: Rect) -> (u8, f32) {
    shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Text(t) if area.contains(t.pos) && !t.galley.is_empty() => Some((t.fallback_color.a(), t.pos.y)),
            _ => None,
        })
        .fold((0, f32::INFINITY), |(a, y), (b, z)| (a.max(b), y.min(z)))
}

/// The panes under the ribbon and above the status bar, 1280 × 800: all of them, and the reading
/// pane alone (right of the message list).
const PANES: Rect = Rect { min: egui::pos2(60.0, 140.0), max: egui::pos2(1280.0, 760.0) };
const READING: Rect = Rect { min: egui::pos2(720.0, 140.0), max: egui::pos2(1280.0, 760.0) };

#[test]
fn file_slides_in_as_it_opens_and_the_window_comes_back_as_it_closes() {
    let ctx = egui::Context::default();
    let mut app = app();
    frame(&ctx, &mut app, 0.0, true);
    assert!(column(&frame(&ctx, &mut app, 0.1, true)).is_none(), "File is closed");
    let (whole, _) = texts_in(&frame(&ctx, &mut app, 0.15, true), PANES);
    assert_eq!(whole, 255, "the window, settled");

    app.run("ui.backstage", json!({"value": true, "page": "info"})).unwrap();
    let (first, faint) = column(&frame(&ctx, &mut app, 0.2, true)).expect("File's column");
    assert!(first.min.x < 0.0 && first.min.x > -100.0, "it comes in from the left: {first:?}");
    assert!(faint < 255, "fading in");
    assert!(ctx.has_requested_repaint());
    let (later, _) = column(&frame(&ctx, &mut app, 0.26, true)).expect("File's column");
    assert!(later.min.x > first.min.x && later.min.x < 0.0, "{first:?} {later:?}");
    let settled = 0.2 + f64::from(motion::OPEN) + 0.01;
    let (open, solid) = column(&frame(&ctx, &mut app, settled, true)).expect("File's column");
    assert_eq!((open.min.x, solid), (0.0, 255), "in its place within its time");

    // Back: the window comes back in, and is whole within the time. (The next frame a sixtieth of
    // a second on, as on a screen: egui's own fades count the time between frames.)
    app.run("ui.backstage", json!({"value": false})).unwrap();
    // (The reminders' window, which has come up meanwhile, is a window of its own over the panes.)
    let _ = app.execute("ui.dismissReminder", json!({"all": true}));
    let (back, _) = texts_in(&frame(&ctx, &mut app, settled + 1.0 / 60.0, true), PANES);
    assert!(back < 255, "the window comes back in: {back}");
    let mut time = settled + 1.0 / 60.0;
    while time < settled + 1.0 / 60.0 + f64::from(motion::OPEN) + 0.01 {
        time += 1.0 / 60.0;
        frame(&ctx, &mut app, time, true);
    }
    assert_eq!(texts_in(&frame(&ctx, &mut app, time + 1.0 / 60.0, true), PANES).0, 255);

    // Off: File is there at once, and so is the window after it.
    app.run("ui.backstage", json!({"value": true, "page": "options"})).unwrap();
    assert_eq!(column(&frame(&ctx, &mut app, 2.0, false)), Some((open, 255)));
    app.run("ui.backstage", json!({"value": false})).unwrap();
    assert_eq!(texts_in(&frame(&ctx, &mut app, 2.1, false), PANES).0, 255);
}

/// What is on File's page rises into its place; the page's ground is there from the first frame,
/// so that no strip of the window shows over it.
#[test]
fn files_page_rises_on_a_ground_that_stays_put() {
    let ctx = egui::Context::default();
    let mut app = app();
    frame(&ctx, &mut app, 0.0, true);
    frame(&ctx, &mut app, 0.1, true);
    frame(&ctx, &mut app, 0.15, true);
    // The page's ground is right of the column, 210 wide, down to the window's foot.
    let ground = |shapes: &[ClippedShape]| {
        let found = shapes.iter().find_map(|c| match &c.shape {
            egui::Shape::Rect(r) if (r.rect.min.x - 210.0).abs() < 0.01 && r.rect.width() > 900.0 && r.rect.height() > 600.0 => {
                Some((r.rect, c.clip_rect))
            }
            _ => None,
        });
        found.expect("the page's ground")
    };
    let heading = |shapes: &[ClippedShape]| {
        let found = shapes.iter().find_map(|c| match &c.shape {
            egui::Shape::Text(t) if t.galley.text() == "About MailCraft" => Some(t.pos.y),
            _ => None,
        });
        found.expect("the page's heading")
    };
    app.run("ui.backstage", json!({"value": true, "page": "about"})).unwrap();
    let first = frame(&ctx, &mut app, 0.2, true);
    let settled = frame(&ctx, &mut app, 0.2 + f64::from(motion::OPEN) + 0.01, true);
    assert_eq!(ground(&first), ground(&settled), "the ground is in its place");
    let rise = heading(&first) - heading(&settled);
    assert!(rise > 5.0, "the page's heading comes from below: {rise}");
}

#[test]
fn a_reply_rises_into_the_reading_pane() {
    let ctx = egui::Context::default();
    let mut app = app();
    let folder = app.session.view.folder;
    let id = app.session.mailbox.messages.values().find(|m| m.folder == folder && !m.draft).map(|m| m.id).expect("a message in the folder");
    app.run("mail.select", json!({"id": id})).unwrap();
    frame(&ctx, &mut app, 0.0, true);
    frame(&ctx, &mut app, 0.5, true);
    let (read, top) = texts_in(&frame(&ctx, &mut app, 0.6, true), READING);
    assert_eq!(read, 255, "the message read, settled");

    app.run("mail.reply", json!({})).unwrap();
    assert!(app.session.compose.is_some(), "the reply is being written");
    let (faint, _) = texts_in(&frame(&ctx, &mut app, 1.0, true), READING);
    assert!(faint < 255, "the reply comes in: {faint}");
    let (whole, _) = texts_in(&frame(&ctx, &mut app, 1.0 + f64::from(motion::APPEAR) + 0.01, true), READING);
    assert_eq!(whole, 255, "and is in within its time");

    // Put away, the message read comes back the same way; off, at once.
    app.run("compose.discard", json!({})).unwrap();
    assert!(app.session.compose.is_none());
    let (faint, below) = texts_in(&frame(&ctx, &mut app, 2.0, true), READING);
    assert!(faint < 255, "the message read comes back in: {faint}");
    assert!(below > top, "rising from below its place: {top} {below}");
    let (whole, settled) = texts_in(&frame(&ctx, &mut app, 2.0 + f64::from(motion::APPEAR) + 0.01, true), READING);
    assert_eq!((whole, settled), (255, top));
    app.run("mail.reply", json!({})).unwrap();
    assert_eq!(texts_in(&frame(&ctx, &mut app, 3.0, false), READING).0, 255);
}

/// A module changed under File with animations off is there when File closes, though they were
/// turned on again in between: the window comes back as it does on a module that was there all
/// along. One that changes in sight comes in.
#[test]
fn a_module_changed_under_file_is_not_played_when_it_closes() {
    // (Well under the ribbon, whose commands come in by themselves.)
    const MODULE: Rect = Rect { min: egui::pos2(60.0, 220.0), max: egui::pos2(1280.0, 740.0) };
    let comes_back = |under_file: bool| {
        let ctx = egui::Context::default();
        let mut app = app();
        if !under_file {
            app.execute("view.calendar", json!({})).unwrap();
        }
        // (The first two frames only bring the fonts in.)
        for time in [0.0, 0.1, 0.2, 0.5] {
            frame(&ctx, &mut app, time, true);
        }
        app.run("ui.backstage", json!({"value": true, "page": "info"})).unwrap();
        frame(&ctx, &mut app, 1.0, true);
        app.execute("view.calendar", json!({})).unwrap();
        assert!(app.ui.backstage, "File stays open");
        frame(&ctx, &mut app, 1.5, false);
        // (On again while File is still open: the styles have it from the second frame on.)
        frame(&ctx, &mut app, 1.6, true);
        frame(&ctx, &mut app, 1.7, true);
        app.run("ui.backstage", json!({"value": false})).unwrap();
        let _ = app.execute("ui.dismissReminder", json!({"all": true}));
        let (back, _) = texts_in(&frame(&ctx, &mut app, 2.0, true), MODULE);
        assert_eq!(texts_in(&frame(&ctx, &mut app, 2.5, true), MODULE).0, 255, "settled");
        app.execute("view.people", json!({})).unwrap();
        assert!(texts_in(&frame(&ctx, &mut app, 3.0, true), MODULE).0 < 255, "another module comes in");
        back
    };
    let as_usual = comes_back(false);
    assert!(as_usual > 0 && as_usual < 255, "the window comes back in: {as_usual}");
    assert_eq!(comes_back(true), as_usual);
}
