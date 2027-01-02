// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Every window of the system is told MailCraft's theme once more soon after it has opened, where
//! the system has another one (#3665). That Windows then paints its title bar right can't be seen
//! without a window; that it is told can.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use egui::{RawInput, SystemTheme, Theme, ThemePreference, ViewportCommand, ViewportId};
use mailcraft_engine::Session;

use crate::theme::Appearance;
use crate::windows::show_own_window;
use crate::{MailApp, Services, reminders};

/// The frames are this far apart, in seconds.
const FRAME: f64 = 0.02;

/// The input of frame number `n` of `viewport`, on a system with the theme `system`.
fn input(viewport: ViewportId, n: u32, system: Theme) -> RawInput {
    let mut input = RawInput {
        viewport_id: viewport,
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))),
        time: Some(1.0 + f64::from(n) * FRAME),
        system_theme: Some(system),
        ..Default::default()
    };
    input.viewports.insert(viewport, egui::ViewportInfo::default());
    input
}

/// The themes `viewport` was told in a frame.
fn told(out: egui::FullOutput, viewport: ViewportId) -> Vec<SystemTheme> {
    let commands = out.viewport_output.get(&viewport).map(|v| v.commands.clone()).unwrap_or_default();
    out.drop_without_applying_deltas();
    let theme = |c| if let ViewportCommand::SetTheme(t) = c { Some(t) } else { None };
    commands.into_iter().filter_map(theme).collect()
}

/// The frames, of `count`, in which a window was told its theme, and which one.
fn frames(count: u32, mut frame: impl FnMut(u32) -> Vec<SystemTheme>) -> Vec<(u32, SystemTheme)> {
    (0..count).flat_map(|n| frame(n).into_iter().map(move |t| (n, t))).collect()
}

fn app(theme: Appearance) -> MailApp {
    // Wednesday 2026-10-14 16:00 UTC: the sample has reminders due then.
    const NOW: i64 = 1_791_993_600;
    let mut app = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
    app.autosave = false;
    app.ui.theme = theme;
    app
}

/// What the main window is told in its first frames.
fn main_window(theme: Appearance, system: Theme) -> Vec<(u32, SystemTheme)> {
    let (mut app, ctx) = (app(theme), egui::Context::default());
    frames(20, |n| {
        let out = ctx.run_ui(input(ViewportId::ROOT, n, system), |ui| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        });
        told(out, ViewportId::ROOT)
    })
}

/// A new window may hear the system's theme only after its first frames.
#[test]
fn a_window_that_hears_the_systems_theme_late_is_told_its_own_again() {
    let told_when = |heard: u32, system: Theme| {
        let ctx = egui::Context::default();
        ctx.options_mut(|o| o.theme_preference = ThemePreference::Light);
        frames(20, |n| {
            let mut input = input(ViewportId::ROOT, n, system);
            input.system_theme = input.system_theme.filter(|_| n >= heard);
            told(ctx.run_ui(input, |ui| crate::window_theme::tell_again(ui.ctx())), ViewportId::ROOT)
        })
    };
    assert_eq!(told_when(3, Theme::Dark), twice(SystemTheme::Light));
    assert_eq!(told_when(3, Theme::Light), [(0, SystemTheme::Light)], "nothing to put right");
    assert_eq!(told_when(u32::MAX, Theme::Dark), [(0, SystemTheme::Light)], "never heard");
}

/// Once by egui, at the end of the first frame, and once more a tenth of a second after the second.
fn twice(theme: SystemTheme) -> Vec<(u32, SystemTheme)> {
    vec![(0, theme), (6, theme)]
}

#[test]
fn the_main_window_is_told_its_theme_again_where_the_system_has_another() {
    assert_eq!(main_window(Appearance::Light, Theme::Dark), twice(SystemTheme::Light));
    assert_eq!(main_window(Appearance::Dark, Theme::Light), twice(SystemTheme::Dark));
}

#[test]
fn a_window_made_with_the_right_theme_is_told_once() {
    assert_eq!(main_window(Appearance::Light, Theme::Light), [(0, SystemTheme::Light)]);
    assert_eq!(main_window(Appearance::Dark, Theme::Dark), [(0, SystemTheme::Dark)]);
    assert_eq!(main_window(Appearance::System, Theme::Dark), [(0, SystemTheme::Dark)]);
}

#[test]
fn the_reminders_window_is_told_its_theme_again() {
    let (mut app, ctx) = (app(Appearance::Light), egui::Context::default());
    ctx.set_embed_viewports(false);
    let viewport = reminders::viewport();
    let mut paint = None;
    for n in 0..6 {
        let out = ctx.run_ui(input(ViewportId::ROOT, n, Theme::Dark), |ui| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        });
        paint = out.viewport_output.get(&viewport).and_then(|v| v.viewport_ui_cb.clone()).or(paint);
        out.drop_without_applying_deltas();
    }
    let paint = paint.expect("the sample has reminders due");
    let told = frames(20, |n| told(ctx.run_ui(input(viewport, n, Theme::Dark), |ui| paint(ui)), viewport));
    assert_eq!(told, twice(SystemTheme::Light));
}

/// A message, an appointment or a module in a window of its own, each time it is opened.
#[test]
fn a_window_of_its_own_is_told_its_theme_again_each_time_it_opens() {
    let ctx = egui::Context::default();
    ctx.set_embed_viewports(false);
    ctx.options_mut(|o| o.theme_preference = ThemePreference::Light);
    let viewport = ViewportId::from_hash_of("message window");
    // The window's frame number, for its input; its commands come with the main window's output.
    let frame = Arc::new(AtomicU32::new(0));
    let number = frame.clone();
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut window| {
        let input = input(window.ids.this, number.load(Ordering::Relaxed), Theme::Dark);
        ctx.run_ui(input, |ui| (window.viewport_ui_cb)(ui)).drop_without_applying_deltas();
    });
    let open = |n: u32, open: bool| {
        frame.store(n, Ordering::Relaxed);
        let main = ctx.run_ui(input(ViewportId::ROOT, n, Theme::Dark), |ui| {
            if open {
                show_own_window(ui.ctx(), viewport, egui::ViewportBuilder::default(), |_, _| ());
            }
        });
        told(main, viewport)
    };
    assert_eq!(frames(20, |n| open(n, true)), twice(SystemTheme::Light));
    assert!(open(20, false).is_empty(), "closed");
    assert_eq!(frames(20, |n| open(n, true)), twice(SystemTheme::Light));
}
