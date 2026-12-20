// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The title row as the window's caption (#1851): where the pointer resizes the window, presses a
//! button, uses a control or drags the window; what each button asks of the window; and the row,
//! File and the opening screen drawn with the three buttons.

use egui::viewport::ResizeDirection;
use egui::{Event, Key, Modifiers, PointerButton, Rect, ViewportCommand, pos2, vec2};
use egui_kittest::kittest::Queryable as _;
use serde_json::json;

use super::*;
use crate::people_view::testing;

fn window() -> Rect {
    Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 800.0))
}

fn row() -> Row {
    let rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(1280.0, 36.0));
    // The quick buttons, the search box and the account at the row's right.
    let controls = vec![
        Rect::from_min_max(pos2(40.0, 4.0), pos2(130.0, 32.0)),
        Rect::from_min_max(pos2(380.0, 4.0), pos2(900.0, 32.0)),
        Rect::from_min_max(pos2(1100.0, 4.0), pos2(1134.0, 32.0)),
    ];
    Row { rect, controls }
}

#[test]
fn the_edges_and_corners_resize_the_window() {
    let w = window();
    for (p, edge) in [
        (pos2(1.0, 400.0), ResizeDirection::West),
        (pos2(1279.0, 400.0), ResizeDirection::East),
        (pos2(640.0, 1.0), ResizeDirection::North),
        (pos2(640.0, 799.0), ResizeDirection::South),
        (pos2(1.0, 1.0), ResizeDirection::NorthWest),
        // Along an edge, near its corner: the corner, as the system's frame has it.
        (pos2(10.0, 2.0), ResizeDirection::NorthWest),
        (pos2(2.0, 10.0), ResizeDirection::NorthWest),
        (pos2(1279.0, 1.0), ResizeDirection::NorthEast),
        (pos2(1.0, 799.0), ResizeDirection::SouthWest),
        (pos2(1279.0, 799.0), ResizeDirection::SouthEast),
        (pos2(1270.0, 798.0), ResizeDirection::SouthEast),
    ] {
        assert_eq!(edge_at(w, p, false), Some(edge), "{p:?}");
    }
    // Inside the band, nothing; nor outside the window.
    assert_eq!(edge_at(w, pos2(EDGE + 1.0, 400.0), false), None);
    assert_eq!(edge_at(w, pos2(640.0, 400.0), false), None);
    assert_eq!(edge_at(w, pos2(-3.0, 400.0), false), None);
}

/// Maximised, the window fills the work area exactly and has no edges to resize from: the button
/// at the screen's top right corner is Close, and the row's top is the row's, not an edge.
#[test]
fn a_maximised_window_has_no_edges_and_close_takes_the_corner() {
    let (w, row) = (window(), row());
    for p in [pos2(1.0, 400.0), pos2(640.0, 799.0), pos2(1.0, 1.0)] {
        assert_eq!(edge_at(w, p, true), None, "{p:?}");
    }
    assert_eq!(part_at(w, &row, pos2(1279.5, 0.0), true), Part::Button(Button::Close));
    assert_eq!(part_at(w, &row, pos2(640.0, 18.0), true), Part::Control);
    assert_eq!(part_at(w, &row, pos2(300.0, 0.5), true), Part::Drag);
    // Not maximised, the same corner resizes, and the button starts below the band.
    assert_eq!(part_at(w, &row, pos2(1279.5, 0.0), false), Part::Edge(ResizeDirection::NorthEast));
    assert_eq!(part_at(w, &row, pos2(1279.0 - CORNER, 20.0), false), Part::Button(Button::Close));
}

#[test]
fn the_row_is_buttons_controls_and_a_drag_area() {
    let (w, row) = (window(), row());
    let y = 18.0;
    assert_eq!(part_at(w, &row, pos2(1280.0 - BUTTON_W * 2.5, y), false), Part::Button(Button::Minimize));
    assert_eq!(part_at(w, &row, pos2(1280.0 - BUTTON_W * 1.5, y), false), Part::Button(Button::Maximize));
    assert_eq!(part_at(w, &row, pos2(1280.0 - BUTTON_W * 0.5, y), false), Part::Button(Button::Close));
    assert_eq!(part_at(w, &row, pos2(80.0, y), false), Part::Control, "a quick button");
    assert_eq!(part_at(w, &row, pos2(600.0, y), false), Part::Control, "the search box");
    assert_eq!(part_at(w, &row, pos2(1120.0, y), false), Part::Control, "the account");
    assert_eq!(part_at(w, &row, pos2(250.0, y), false), Part::Drag, "between the quick buttons and the search box");
    assert_eq!(part_at(w, &row, pos2(1000.0, y), false), Part::Drag, "between the search box and the account");
    assert_eq!(part_at(w, &row, pos2(20.0, y), false), Part::Drag, "the mark");
    assert_eq!(part_at(w, &row, pos2(640.0, 100.0), false), Part::Content);
}

#[test]
fn the_three_buttons_stand_together_at_the_right_end_of_the_row() {
    let row = Rect::from_min_max(pos2(0.0, 0.0), pos2(1000.0, 36.0));
    let b = buttons(row);
    assert_eq!(b.map(|(which, _)| which), [Button::Minimize, Button::Maximize, Button::Close]);
    assert_eq!(b[2].1.max, row.max, "Close is flush with the window's corner");
    for (i, (_, r)) in b.iter().enumerate() {
        assert_eq!((r.width(), r.height(), r.min.y), (BUTTON_W, 36.0, 0.0), "{i}");
        if let Some((_, next)) = b.get(i + 1) {
            assert_eq!(r.max.x, next.min.x, "no gap between {i} and the next");
        }
    }
}

#[test]
fn each_button_asks_what_the_systems_does() {
    assert_eq!(command(Button::Minimize, false), ViewportCommand::Minimized(true));
    assert_eq!(command(Button::Maximize, false), ViewportCommand::Maximized(true));
    assert_eq!(command(Button::Maximize, true), ViewportCommand::Maximized(false));
    assert_eq!(command(Button::Close, false), ViewportCommand::Close);
    assert_eq!(command(Button::Close, true), ViewportCommand::Close);
}

fn press(pos: egui::Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
}

/// A press on an edge is the resize's alone: nothing under the edge sees it.
#[test]
fn a_press_on_an_edge_is_taken_for_the_resize() {
    let (w, row) = (window(), row());
    let mut events = vec![Event::PointerMoved(pos2(1.0, 400.0)), press(pos2(1.0, 400.0), true)];
    assert_eq!(take_edge_press(&mut events, w, &row, false), Some(ResizeDirection::West));
    assert_eq!(events, vec![Event::PointerMoved(pos2(1.0, 400.0))]);
    // Elsewhere, and maximised, the press stays.
    for (p, maximized) in [(pos2(640.0, 400.0), false), (pos2(1.0, 400.0), true), (pos2(1279.5, 0.0), true)] {
        let mut events = vec![press(p, true)];
        assert_eq!(take_edge_press(&mut events, w, &row, maximized), None, "{p:?}");
        assert_eq!(events.len(), 1);
    }
    // A release and the other buttons are not a resize.
    let mut events = vec![
        press(pos2(1.0, 400.0), false),
        Event::PointerButton { pos: pos2(1.0, 400.0), button: PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE },
    ];
    assert_eq!(take_edge_press(&mut events, w, &row, false), None);
    assert_eq!(events.len(), 2);
}

fn key(key: Key, pressed: bool, modifiers: Modifiers) -> Event {
    Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }
}

#[test]
fn alt_space_is_the_window_menu_and_types_nothing() {
    let mut events = vec![key(Key::Space, true, Modifiers::ALT), Event::Text(" ".into()), key(Key::Space, false, Modifiers::ALT)];
    assert!(take_alt_space(&mut events));
    assert!(events.is_empty(), "{events:?}");
    // AltGr (Ctrl+Alt) and a plain space are the text's.
    for modifiers in [Modifiers::NONE, Modifiers::ALT | Modifiers::CTRL, Modifiers::ALT | Modifiers::SHIFT] {
        let mut events = vec![key(Key::Space, true, modifiers), Event::Text(" ".into())];
        assert!(!take_alt_space(&mut events), "{modifiers:?}");
        assert_eq!(events.len(), 2);
    }
}

fn captioned() -> testing::Window {
    let mut h = testing::window("view.mail");
    let _ = h.state_mut().execute("ui.dismissReminder", json!({"all": true}));
    h.state_mut().drawn_caption = true;
    h.run_steps(4);
    h
}

fn maximize(h: &mut testing::Window, maximized: bool) {
    h.input_mut().viewports.entry(egui::ViewportId::ROOT).or_default().maximized = Some(maximized);
    h.run_steps(3);
}

/// The row has the three buttons at the window's right end, named for a screen reader, the account
/// left of them; the search box keeps its place. Without the drawn caption (macOS, Linux, the
/// system's caption) there are none.
#[test]
fn the_row_draws_the_windows_buttons() {
    let mut h = testing::window("view.mail");
    let _ = h.state_mut().execute("ui.dismissReminder", json!({"all": true}));
    h.run_steps(3);
    assert!(h.query_by_label("Minimize").is_none() && h.state().hit.rect("captionClose", 0).is_none());

    let mut h = captioned();
    for label in ["Minimize", "Maximize", "Close"] {
        assert!(h.query_by_label(label).is_some(), "{label}");
    }
    // (The test window draws MailCraft 8 points in from its edges.)
    let row = h.state().caption.row.rect;
    let close = h.state().hit.rect("captionClose", 0).expect("Close");
    let max = h.state().hit.rect("captionMaximize", 0).expect("Maximize");
    let min = h.state().hit.rect("captionMinimize", 0).expect("Minimize");
    assert_eq!((close.max, close.min.y, close.height()), (row.max, row.min.y, crate::chrome::TITLE_BAR));
    assert!(row.width() > 1200.0, "{row:?}");
    assert_eq!((min.max.x, max.max.x), (max.min.x, close.min.x));
    assert!(h.state().search_box_shown);
    let search = h.state().hit.rect("searchBox", 0).expect("the search box");
    assert!(search.max.x + 100.0 < min.min.x, "the search box keeps clear of the buttons: {search:?}");
    // Maximised, Maximize is Restore.
    maximize(&mut h, true);
    assert!(h.query_by_label("Restore").is_some() && h.query_by_label("Maximize").is_none());
}

/// A click on a button asks the window for what the system's own does.
#[test]
fn the_buttons_minimise_maximise_restore_and_close() {
    let mut h = captioned();
    let commands = |h: &testing::Window| h.output().viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.commands.clone()).unwrap_or_default();
    for (kind, maximized, wanted) in [
        ("captionMinimize", false, ViewportCommand::Minimized(true)),
        ("captionMaximize", false, ViewportCommand::Maximized(true)),
        ("captionMaximize", true, ViewportCommand::Maximized(false)),
        ("captionClose", false, ViewportCommand::Close),
    ] {
        maximize(&mut h, maximized);
        let at = h.state().hit.rect(kind, 0).expect(kind).center();
        h.run_steps(45);
        h.input_mut().events.push(Event::PointerMoved(at));
        h.step();
        h.input_mut().events.push(press(at, true));
        h.step();
        h.input_mut().events.push(press(at, false));
        h.step();
        assert!(commands(&h).contains(&wanted), "{kind}: {:?}", commands(&h));
    }
}

/// A right click on the row's empty parts, and Alt+Space, ask the host for the window's menu; a
/// right click on a control is the control's.
#[test]
fn a_right_click_on_the_row_and_alt_space_open_the_window_menu() {
    let mut h = captioned();
    assert_eq!(h.state_mut().take_window_menu(), None);
    let qat_end = h.state().caption.row.controls.first().expect("the quick buttons").max.x;
    let at = pos2(qat_end + 20.0, 18.0);
    assert_eq!(part_at(h.ctx.content_rect(), &h.state().caption.row, at, false), Part::Drag);
    testing::click(&mut h, at, PointerButton::Secondary, 1);
    let menu = h.state_mut().take_window_menu().expect("the window menu");
    assert!((menu - at).length() < 1.0, "{menu:?}");
    let search = h.state().hit.rect("searchBox", 0).expect("the search box").center();
    testing::click(&mut h, search, PointerButton::Secondary, 1);
    assert_eq!(h.state_mut().take_window_menu(), None);

    let mut raw = egui::RawInput { screen_rect: Some(h.ctx.content_rect()), ..Default::default() };
    raw.events = vec![key(Key::Space, true, Modifiers::ALT), key(Key::Space, false, Modifiers::ALT)];
    h.state_mut().raw_input_hook(&mut raw);
    assert!(raw.events.is_empty());
    let row = h.state().caption.row.rect;
    assert_eq!(h.state_mut().take_window_menu(), Some(pos2(0.0, row.max.y)), "under the row, at the window's left");
}

/// Before the frame, a press on an edge becomes the resize, at the start of the frame.
#[test]
fn a_press_on_an_edge_resizes_the_window() {
    let mut h = captioned();
    let mut raw = egui::RawInput { screen_rect: Some(h.ctx.content_rect()), ..Default::default() };
    raw.events = vec![Event::PointerMoved(pos2(400.0, 798.0)), press(pos2(400.0, 798.0), true)];
    h.state_mut().raw_input_hook(&mut raw);
    assert_eq!(raw.events, vec![Event::PointerMoved(pos2(400.0, 798.0))]);
    assert_eq!(h.state().caption.hover, Some(ResizeDirection::South));
    h.step();
    let commands = h.output().viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.commands.clone()).unwrap_or_default();
    assert!(commands.contains(&ViewportCommand::BeginResize(ResizeDirection::South)), "{commands:?}");
    // Not in a window whose caption is the system's.
    let mut h = testing::window("view.mail");
    let mut raw = egui::RawInput { screen_rect: Some(h.ctx.content_rect()), ..Default::default() };
    raw.events = vec![press(pos2(400.0, 798.0), true)];
    h.state_mut().raw_input_hook(&mut raw);
    assert_eq!(raw.events.len(), 1);
}

/// File and the opening screen have no title row: the caption is drawn across their top alone.
#[test]
fn file_has_the_caption_too() {
    let mut h = captioned();
    h.state_mut().execute("ui.backstage", json!({"value": true})).unwrap();
    h.run_steps(4);
    for kind in ["captionMinimize", "captionMaximize", "captionClose"] {
        assert!(h.state().hit.rect(kind, 0).is_some(), "{kind}");
    }
    assert!(h.query_by_label("Close").is_some());
}
