// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The motion of dialogs and of the lines across the window (#1183): the scrim dims in when a
//! dialog opens and stays while another takes its place, a line put up after the window started
//! fades in, Command Search's chosen row glides to the next one; each settles within a quarter of a
//! second, and with Animations off each is where it ends at once.

use std::time::Duration;

use egui::epaint::Shape;
use egui::{Event, Key, Modifiers, ViewportId};
use mailcraft_engine::Session;
use serde_json::json;

use crate::people_view::testing::{self, Window};
use crate::settings_notice::SettingsUnread;
use crate::theme::Tokens;
use crate::{MailApp, Services};

/// What the settings notice says, in part.
const NOTICE: &str = "The settings file (ui.json) couldn't be read";

/// Every shape drawn, those in a list of shapes too.
fn each<'a>(shapes: impl IntoIterator<Item = &'a Shape>, seen: &mut impl FnMut(&'a Shape)) {
    for shape in shapes {
        if let Shape::Vec(inner) = shape {
            each(inner, seen);
        } else {
            seen(shape);
        }
    }
}

/// The scrim's shade as `shapes` draw it: the black over the whole of `screen`.
fn scrim(shapes: &[Shape], screen: egui::Rect) -> Option<u8> {
    let mut found = None;
    each(shapes, &mut |s| {
        if let Shape::Rect(r) = s
            && r.rect == screen
            && r.fill.a() > 0
            && (r.fill.r(), r.fill.g(), r.fill.b()) == (0, 0, 0)
        {
            found = Some(r.fill.a());
        }
    });
    found
}

/// How opaque the text that says `needle` is drawn, 0 to 255.
fn text_alpha(shapes: &[Shape], needle: &str) -> Option<u8> {
    let mut found = None;
    each(shapes, &mut |s| {
        if let Shape::Text(text) = s
            && text.galley.text().contains(needle)
        {
            found = Some(text.fallback_color.a());
        }
    });
    found
}

fn drawn(h: &Window) -> Vec<Shape> {
    h.output().shapes.iter().map(|c| c.shape.clone()).collect()
}

/// The window on the sample mailbox, with nothing due to remind of and egui's animations playing
/// (the test harness has them off).
fn window() -> Window {
    let mut h = testing::window("view.mail");
    let _ = h.state_mut().execute("ui.dismissReminder", json!({"all": true}));
    h.ctx.all_styles_mut(|s| s.animation_time = egui::Style::default().animation_time);
    h.run_steps(5);
    h
}

fn open(h: &mut Window, name: &str) {
    h.state_mut().execute("ui.dialog", json!({"name": name})).unwrap();
}

/// Whether the window asked to be drawn again at once (an animation still going).
fn repaints_at_once(h: &Window) -> bool {
    h.output().viewport_output.get(&ViewportId::ROOT).is_some_and(|v| v.repaint_delay == Duration::ZERO)
}

/// A dialog opened after the window started dims what is behind it in: fainter on its first
/// frame, the whole shade within a quarter of a second, and then no more frames are asked for. A
/// dialog taking its place leaves the shade as it is. What is behind can't be clicked from the
/// first frame either way (`dialog_scrim_tests`).
#[test]
fn the_scrim_dims_in_when_a_dialog_opens() {
    let mut h = window();
    let full = Tokens::get(&h.ctx).scrim.a();
    let screen = h.ctx.content_rect();
    // (The first dialog the window ever draws lays its scrim out unseen, as egui does any layer it
    // hasn't drawn before: one is opened and put away first.)
    open(&mut h, "goToDate");
    h.run_steps(30);
    h.state_mut().set_dialog(None);
    h.run_steps(30);
    assert_eq!(scrim(&drawn(&h), screen), None, "no dialog, no scrim");
    open(&mut h, "goToDate");
    h.step();
    let first = scrim(&drawn(&h), screen).expect("the scrim is drawn from the dialog's first frame");
    assert!(first > 0 && first < full, "fainter at first: {first} of {full}");
    h.run_steps(3);
    let later = scrim(&drawn(&h), screen).unwrap_or(0);
    assert!(later > first && later < full, "on its way: {first}, then {later} of {full}");
    h.run_steps(12);
    assert_eq!(scrim(&drawn(&h), screen), Some(full), "all there within a quarter of a second");
    h.step();
    assert!(!repaints_at_once(&h), "settled, it asks for no more frames");
    // Another dialog in its place: the shade stays.
    open(&mut h, "commands");
    h.step();
    assert_eq!(testing::dialog(&h), Some("commands"));
    assert_eq!(scrim(&drawn(&h), screen), Some(full), "the scrim doesn't come in again for the next dialog");
}

/// The removal of MailCraft's data, which has a shade of its own, dims the window in like a dialog;
/// after the question that leads to it the shade is there already, and stays.
#[test]
fn the_shade_over_a_removal_of_the_data_dims_in_too() {
    for after_question in [false, true] {
        let mut h = window();
        let full = Tokens::get(&h.ctx).scrim.a();
        let screen = h.ctx.content_rect();
        // (Both shades' first layout is unseen: they are drawn once and put away first.)
        open(&mut h, "goToDate");
        h.run_steps(30);
        h.state_mut().set_dialog(None);
        h.state_mut().data_removal = Some(crate::data_removal::Removal::waiting());
        h.run_steps(30);
        assert_eq!(scrim(&drawn(&h), screen), Some(full));
        h.state_mut().data_removal = None;
        h.run_steps(30);
        assert_eq!(scrim(&drawn(&h), screen), None);
        if after_question {
            open(&mut h, "goToDate");
            h.run_steps(30);
            h.state_mut().set_dialog(None);
        }
        h.state_mut().data_removal = Some(crate::data_removal::Removal::waiting());
        h.step();
        let first = scrim(&drawn(&h), screen).expect("a shade from the first frame");
        if after_question {
            assert_eq!(first, full, "the question's shade stays");
        } else {
            assert!(first > 0 && first < full, "fainter at first: {first} of {full}");
        }
        h.run_steps(16);
        assert_eq!(scrim(&drawn(&h), screen), Some(full), "all there within a quarter of a second");
    }
}

/// The questions about the mailbox's encryption dim the window in as well.
#[test]
fn the_shade_over_the_encryption_s_questions_dims_in_too() {
    let mut h = window();
    let full = Tokens::get(&h.ctx).scrim.a();
    let screen = h.ctx.content_rect();
    let say = |h: &mut Window, lines: Option<&str>| h.state_mut().mailbox_encryption.say(lines);
    say(&mut h, Some("Said."));
    h.run_steps(30);
    say(&mut h, None);
    h.run_steps(30);
    assert_eq!(scrim(&drawn(&h), screen), None);
    say(&mut h, Some("Said."));
    h.step();
    let first = scrim(&drawn(&h), screen).expect("a shade from the first frame");
    assert!(first > 0 && first < full, "fainter at first: {first} of {full}");
    h.run_steps(16);
    assert_eq!(scrim(&drawn(&h), screen), Some(full));
}

/// With Animations off the scrim is all there at the dialog's first frame.
#[test]
fn with_animations_off_the_scrim_is_there_at_once() {
    let mut h = window();
    h.state_mut().execute("ui.animations", json!({"value": "off"})).unwrap();
    h.run_steps(3);
    let full = Tokens::get(&h.ctx).scrim.a();
    let screen = h.ctx.content_rect();
    open(&mut h, "goToDate");
    h.run_steps(30);
    h.state_mut().set_dialog(None);
    h.run_steps(30);
    open(&mut h, "goToDate");
    h.step();
    assert_eq!(scrim(&drawn(&h), screen), Some(full));
    // (egui lays out the dialog's new window over its first frames; then nothing more is asked.)
    h.run_steps(2);
    assert_eq!(scrim(&drawn(&h), screen), Some(full));
    assert!(!repaints_at_once(&h));
}

/// A line put up across the window after it started (here the settings notice) fades in: it
/// takes its room at once and its OK answers from the first frame, only what it shows comes in.
/// Off, it is all there at once.
#[test]
fn a_line_put_up_later_fades_in() {
    let mut h = window();
    assert_eq!(text_alpha(&drawn(&h), NOTICE), None);
    h.state_mut().settings_unread = Some(SettingsUnread::LeftInPlace);
    h.step();
    let first = text_alpha(&drawn(&h), NOTICE).expect("the line is drawn at once");
    assert!(first < 255, "fainter at first: {first}");
    assert!(h.state().hit.rect("settingsNoticeOk", 0).is_some(), "its OK is there from the first frame");
    h.run_steps(15);
    assert_eq!(text_alpha(&drawn(&h), NOTICE), Some(255));
    h.step();
    assert!(!repaints_at_once(&h), "settled, it asks for no more frames");
    // Put away and up again with Animations off: at once.
    h.state_mut().settings_unread = None;
    h.state_mut().execute("ui.animations", json!({"value": "off"})).unwrap();
    h.run_steps(5);
    h.state_mut().settings_unread = Some(SettingsUnread::CouldntRead);
    h.step();
    assert_eq!(text_alpha(&drawn(&h), NOTICE), Some(255));
}

/// A window that starts with a line up shows it as it is: only a change comes in.
#[test]
fn a_line_the_window_starts_with_is_there_at_once() {
    let now = testing::now();
    let mut app = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(now, 0), now, 0), Services::default());
    app.autosave = false;
    app.settings_unread = Some(SettingsUnread::LeftInPlace);
    // (A context of its own plays egui's animations, as the window's does.)
    let ctx = egui::Context::default();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0));
    let mut first = None;
    for n in 0..8 {
        let input = egui::RawInput { screen_rect: Some(screen), time: Some(f64::from(n) / 60.0), predicted_dt: 1.0 / 60.0, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        });
        let shapes: Vec<Shape> = std::mem::take(&mut out.shapes).into_iter().map(|c| c.shape).collect();
        out.drop_without_applying_deltas();
        if let Some(alpha) = text_alpha(&shapes, NOTICE) {
            first = Some(alpha);
            break;
        }
    }
    assert!(ctx.global_style().animation_time > 0.0, "animations play here");
    assert_eq!(first, Some(255), "the line the window starts with doesn't fade in");
}

/// Command Search's chosen row: Down moves the choice at once, and its fill glides there from the
/// row it was on, under the rows, settling within a quarter of a second.
#[test]
fn the_chosen_command_glides_to_the_next_one() {
    let mut h = window();
    open(&mut h, "commands");
    h.run_steps(30);
    let fill = Tokens::get(&h.ctx).selection;
    let chosen = |h: &Window| {
        let mut found = None;
        each(&drawn(h), &mut |s| {
            if let Shape::Rect(r) = s
                && r.fill == fill
                && (r.rect.height() - 30.0).abs() < 0.01
            {
                found = Some(r.rect.min.y);
            }
        });
        found
    };
    let from = chosen(&h).expect("the first command is chosen");
    h.input_mut().events.push(Event::Key { key: Key::ArrowDown, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
    h.step();
    h.input_mut().events.push(Event::Key { key: Key::ArrowDown, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE });
    assert!(matches!(h.state().dialog, Some(crate::dialogs::Dialog::Commands { selected: 1, .. })), "Down chose the next one at once");
    let on_the_way = chosen(&h).expect("drawn");
    let to = from + 31.0;
    assert!(on_the_way > from && on_the_way < to, "on its way: {from} → {on_the_way} → {to}");
    h.run_steps(15);
    let there = chosen(&h).expect("drawn");
    assert!((there - to).abs() < 0.01, "on the next row: {there}, not {to}");
    h.step();
    assert!(!repaints_at_once(&h), "settled, it asks for no more frames");
}

/// Where the chosen row's fill of Command Search is, `width` wide when that is known: while
/// egui fades the dialog in, the fill hasn't its colour yet.
fn chosen_command(h: &Window, width: Option<f32>) -> Option<egui::Rect> {
    let fill = Tokens::get(&h.ctx).selection;
    let mut found = None;
    each(&drawn(h), &mut |s| {
        if let Shape::Rect(r) = s
            && width.map_or(r.fill == fill, |w| (r.rect.width() - w).abs() < 0.01 && r.fill.a() > 0)
            && (r.rect.height() - 30.0).abs() < 0.01
        {
            found = Some(r.rect);
        }
    });
    found
}

/// Closed on a row further down and opened again, Command Search has its first row chosen from
/// the first frame: the choice of the time before doesn't glide back.
#[test]
fn a_list_opened_again_starts_on_its_first_row() {
    let mut h = window();
    open(&mut h, "commands");
    h.run_steps(30);
    let first = chosen_command(&h, None).expect("the first command is chosen");
    if let Some(crate::dialogs::Dialog::Commands { selected, .. }) = h.state_mut().dialog.as_mut() {
        *selected = 5;
    }
    h.run_steps(30);
    assert!(chosen_command(&h, None).expect("drawn").min.y > first.min.y + 100.0, "further down");
    h.state_mut().set_dialog(None);
    h.run_steps(5);
    open(&mut h, "commands");
    let opened = (0..5).find_map(|_| {
        h.step();
        chosen_command(&h, Some(first.width()))
    });
    assert_eq!(opened, Some(first));
}

/// Closed on Contributors and opened again, About shows its first tab as a dialog opened for the
/// first time does: it isn't a tab picked.
#[test]
fn about_opened_again_does_not_bring_its_tab_in() {
    use crate::dialogs::{AboutTab, Dialog};
    const SAID: &str = "Made by UCS Labs";
    let mut h = window();
    let opened_after = |h: &mut Window, tab: AboutTab| {
        h.state_mut().set_dialog(Some(Dialog::About(tab)));
        h.run_steps(30);
        h.state_mut().set_dialog(None);
        h.run_steps(30);
        h.state_mut().set_dialog(Some(Dialog::About(AboutTab::About)));
        h.run_steps(3);
        let shown = text_alpha(&drawn(h), SAID).expect("the first tab");
        h.state_mut().set_dialog(None);
        h.run_steps(30);
        shown
    };
    let as_usual = opened_after(&mut h, AboutTab::About);
    assert_eq!(opened_after(&mut h, AboutTab::Contributors), as_usual);
    // Picked while it is open, a tab does come in.
    h.state_mut().set_dialog(Some(Dialog::About(AboutTab::Contributors)));
    h.run_steps(30);
    h.state_mut().dialog = Some(Dialog::About(AboutTab::About));
    h.step();
    assert!(text_alpha(&drawn(&h), SAID).expect("the first tab") < 255);
}
