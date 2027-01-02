// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The ribbon's own animations: the underline of the tab in view glides to the tab chosen, and
//! the commands under it come in where they are.

use egui::epaint::ClippedShape;
use mailcraft_engine::Session;

use super::*;
use crate::Services;

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;

/// One frame of the ribbon at `time` seconds, with animations playing or not: what was painted.
fn frame(ctx: &egui::Context, app: &mut MailApp, time: f64, plays: bool) -> Vec<ClippedShape> {
    ctx.all_styles_mut(|s| s.animation_time = if plays { 1.0 / 12.0 } else { 0.0 });
    let input = egui::RawInput {
        time: Some(time),
        predicted_dt: 1.0 / 60.0,
        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0))),
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| show(app, ui));
    out.textures_delta.clear();
    out.shapes
}

/// The underline of the tab in view, in the row of tabs.
fn underline(shapes: &[ClippedShape], t: &Tokens) -> Rect {
    let found: Vec<Rect> = shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Rect(r) if r.fill == t.accent_text && (r.rect.height() - 2.0).abs() < 0.01 && r.rect.max.y <= TAB_H => Some(r.rect),
            _ => None,
        })
        .collect();
    assert_eq!(found.len(), 1, "{found:?}");
    found[0]
}

/// How opaque the strongest words of the row of tabs are, and of the commands under it: whole,
/// both have words in an opaque colour; coming in, the commands have none.
fn strongest(shapes: &[ClippedShape]) -> (u8, u8) {
    shapes.iter().fold((0, 0), |(tabs, band), c| match &c.shape {
        egui::Shape::Text(text) if text.pos.y < TAB_H => (tabs.max(text.fallback_color.a()), band),
        egui::Shape::Text(text) => (tabs, band.max(text.fallback_color.a())),
        _ => (tabs, band),
    })
}

fn app() -> MailApp {
    let mut app = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
    app.autosave = false;
    app
}

/// Another tab chosen: the underline glides from the tab it was under to it, its width with it,
/// and the commands come in while the tabs stay as they are; within the glide's time both are
/// where they end, and nothing asks for frames. Off, both are there at once.
#[test]
fn the_underline_glides_to_the_tab_chosen_and_its_commands_come_in() {
    let ctx = egui::Context::default();
    crate::theme::install_fonts(&ctx);
    let t = Tokens::get(&ctx);
    let mut app = app();
    let shapes = frame(&ctx, &mut app, 0.0, true);
    let home = underline(&shapes, &t);
    assert_eq!(strongest(&shapes), (255, 255), "in at once the first time");
    assert_eq!(underline(&frame(&ctx, &mut app, 0.1, true), &t), home);
    app.run("ui.tab", serde_json::json!({"tab": "View"})).unwrap();
    let shapes = frame(&ctx, &mut app, 0.2, true);
    let first = underline(&shapes, &t);
    let (tabs, band) = strongest(&shapes);
    assert_eq!(tabs, 255, "the tabs stay as they are");
    assert!(band > 60 && band < 255, "the commands come in: {band}");
    let shapes = frame(&ctx, &mut app, 0.2 + f64::from(motion::GLIDE.max(motion::APPEAR)) + 0.01, true);
    let view = underline(&shapes, &t);
    assert_eq!(strongest(&shapes), (255, 255));
    assert!(view.min.x > home.max.x, "{home:?} {view:?}");
    assert!(first.min.x > home.min.x + 0.01 && first.min.x < view.min.x - 0.01, "{home:?} {first:?} {view:?}");
    assert_eq!(underline(&frame(&ctx, &mut app, 0.9, true), &t), view);
    assert!(!ctx.has_requested_repaint(), "settled, the ribbon asks for no frames");
    // Off: under Home again at once, its commands whole.
    app.run("ui.tab", serde_json::json!({"tab": "Home"})).unwrap();
    let shapes = frame(&ctx, &mut app, 1.0, false);
    assert_eq!(underline(&shapes, &t), home);
    assert_eq!(strongest(&shapes), (255, 255));
}
