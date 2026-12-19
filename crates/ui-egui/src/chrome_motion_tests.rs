// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The status bar's own animations: a progress bar fills smoothly to how far the work has got.

use super::*;

/// One frame of a progress bar at `fraction`, at `time` seconds, with animations playing or not:
/// how wide its fill is painted.
fn fill(ctx: &egui::Context, time: f64, plays: bool, fraction: f32) -> f32 {
    bar(ctx, time, plays, fraction, 800.0).0.width()
}

/// The same, in a window `width` across: where its fill and its track are painted.
fn bar(ctx: &egui::Context, time: f64, plays: bool, fraction: f32, width: f32) -> (Rect, Rect) {
    ctx.all_styles_mut(|s| s.animation_time = if plays { 1.0 / 12.0 } else { 0.0 });
    let t = Tokens::get(ctx);
    let input = egui::RawInput {
        time: Some(time),
        predicted_dt: 1.0 / 60.0,
        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 200.0))),
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| {
        progress_bar(ui, &t, "Updating", fraction, "test_progress_bar");
    });
    out.textures_delta.clear();
    let painted = |fill: egui::Color32| -> Vec<Rect> {
        out.shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Rect(r) if r.fill == fill => Some(r.rect),
                _ => None,
            })
            .collect()
    };
    let (found, track) = (painted(t.accent), painted(t.track));
    assert_eq!((found.len(), track.len()), (1, 1), "{found:?} {track:?}");
    (found[0], track[0])
}

/// The bar starts where the work is, fills on from where it was when the work gets further, gets
/// there within the glide's time and then asks for no frames; with animations off it jumps.
#[test]
fn a_progress_bar_fills_smoothly() {
    let ctx = egui::Context::default();
    crate::theme::install_fonts(&ctx);
    let whole = SYNC_BAR.x;
    assert!((fill(&ctx, 0.0, true, 0.2) - whole * 0.2).abs() < 0.01, "in place the first time");
    assert!((fill(&ctx, 0.1, true, 0.2) - whole * 0.2).abs() < 0.01);
    let first = fill(&ctx, 0.2, true, 0.8);
    assert!(first > whole * 0.2 + 0.01 && first < whole * 0.8 - 0.01, "{first}");
    assert!(ctx.has_requested_repaint());
    assert!((fill(&ctx, 0.2 + f64::from(motion::GLIDE) + 0.01, true, 0.8) - whole * 0.8).abs() < 0.01);
    assert!((fill(&ctx, 0.7, true, 0.8) - whole * 0.8).abs() < 0.01);
    assert!(!ctx.has_requested_repaint(), "settled, it asks for no frames");
    assert!((fill(&ctx, 1.0, false, 1.0) - whole).abs() < 0.01, "off: at once");
}

/// A window made narrower while the bar fills: the fill stays within the track as it is now.
#[test]
fn a_filling_bar_stays_within_a_narrower_track() {
    let ctx = egui::Context::default();
    crate::theme::install_fonts(&ctx);
    bar(&ctx, 0.0, true, 0.3, 800.0);
    bar(&ctx, 0.1, true, 0.3, 800.0);
    // (Narrower than the fill was before: a glide from there would run past the track's end.)
    let narrow = SYNC_BAR.x * 0.15 + 2.0;
    for (i, time) in [0.2, 0.22, 0.26, 0.3, 0.5].into_iter().enumerate() {
        let (fill, track) = bar(&ctx, time, true, 0.9, if i == 0 { 800.0 } else { narrow });
        assert!(fill.min.x >= track.min.x - 0.01 && fill.max.x <= track.max.x + 0.01, "{time}: {fill:?} in {track:?}");
    }
}
