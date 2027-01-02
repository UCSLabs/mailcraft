// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The title row's search box at rest and in use (#3733): small while nobody uses it, as wide as
//! it gets from the moment it has the keyboard until it is left empty, and nothing beside it
//! moves.

use egui::{Key, PointerButton, Rect, Shape};
use serde_json::json;

use crate::chrome::{SEARCH_REST, search_box_id};
use crate::people_view::testing::{self, Window};

fn window(view: &str) -> Window {
    let mut h = testing::window(view);
    let _ = h.state_mut().execute("ui.dismissReminder", json!({"all": true}));
    settle(&mut h);
    h
}

/// Long enough for the box to have grown or shrunk.
fn settle(h: &mut Window) {
    h.run_steps(30);
}

fn rect(h: &Window) -> Rect {
    h.state().hit.rect("searchBox", 0).expect("the search box")
}

fn wide(h: &Window) -> bool {
    rect(h).width() > SEARCH_REST + 50.0
}

fn has_buttons(h: &Window) -> bool {
    h.state().hit.rect("advancedSearchButton", 0).is_some()
}

fn click_box(h: &mut Window) {
    let at = rect(h).center();
    testing::click(h, at, PointerButton::Primary, 1);
    settle(h);
}

/// A click on empty space: the status bar.
fn click_away(h: &mut Window) {
    let at = h.ctx.content_rect().center_bottom() - egui::vec2(0.0, 6.0);
    testing::click(h, at, PointerButton::Primary, 1);
    settle(h);
}

fn press(h: &mut Window, key: Key) {
    for pressed in [true, false] {
        h.input_mut().events.push(egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE });
    }
    settle(h);
}

#[test]
fn it_is_small_at_rest_and_wide_while_it_has_the_keyboard() {
    for view in ["view.mail", "view.calendar", "view.people"] {
        let mut h = window(view);
        let rest = rect(&h);
        assert!((rest.width() - SEARCH_REST).abs() < 0.5 && !has_buttons(&h), "{view}: {rest:?}");
        click_box(&mut h);
        assert!(wide(&h), "{view}: {:?}", rect(&h));
        assert_eq!(has_buttons(&h), view == "view.mail");
        assert!((rect(&h).center() - rest.center()).length() < 1.0, "{view}: it grows to both sides");
        click_away(&mut h);
        assert_eq!(rect(&h), rest, "{view}");
    }
}

#[test]
fn the_shortcut_widens_it_and_escape_makes_it_small() {
    let mut h = window("view.mail");
    h.state_mut().execute("ui.focusSearch", json!({})).unwrap();
    settle(&mut h);
    assert!(wide(&h));
    testing::text(&mut h, "budget");
    press(&mut h, Key::Escape);
    press(&mut h, Key::Escape);
    assert_eq!(h.state().session.view.search, "");
    assert!(!wide(&h) && !has_buttons(&h));
}

#[test]
fn it_stays_wide_while_it_holds_a_search() {
    let mut h = window("view.mail");
    click_box(&mut h);
    testing::text(&mut h, "budget");
    click_away(&mut h);
    assert!(!h.ctx.memory(|m| m.has_focus(search_box_id())));
    assert!(wide(&h) && has_buttons(&h));
    // A search a command makes shows whole too.
    h.state_mut().execute("view.clearSearch", json!({})).unwrap();
    settle(&mut h);
    assert!(!wide(&h));
    h.state_mut().execute("view.search", json!({"query": "from:maya"})).unwrap();
    settle(&mut h);
    assert!(wide(&h));
}

/// A click on a button in the box takes the keyboard from its text: the box must not shrink from
/// under the pointer before the click is done.
#[test]
fn its_buttons_can_be_clicked_while_it_is_empty() {
    let mut h = window("view.mail");
    click_box(&mut h);
    let button = h.state().hit.rect("advancedSearchButton", 0).unwrap();
    testing::click(&mut h, button.center(), PointerButton::Primary, 1);
    settle(&mut h);
    assert!(h.state().advanced_search.is_some() && wide(&h), "Advanced Search opened, and the box stays wide over it");
    h.state_mut().execute("ui.advancedSearch", json!({"value": false})).unwrap();
    click_away(&mut h);
    assert!(!wide(&h));
    // The scope, at the right end.
    click_box(&mut h);
    let scope = rect(&h).right_center() - egui::vec2(20.0, 0.0);
    testing::click(&mut h, scope, PointerButton::Primary, 1);
    settle(&mut h);
    assert!(egui::Popup::is_any_open(&h.ctx) && wide(&h), "the scope's menu is open under it");
}

/// Tab goes from the text to the buttons, which keep the box wide.
#[test]
fn the_keyboard_reaches_its_buttons() {
    let mut h = window("view.mail");
    h.state_mut().execute("ui.focusSearch", json!({})).unwrap();
    settle(&mut h);
    press(&mut h, Key::Tab);
    assert!(!h.ctx.memory(|m| m.has_focus(search_box_id())), "the keyboard went on");
    assert!(wide(&h) && has_buttons(&h));
}

/// Where each text of `names` is drawn.
fn drawn(shapes: &[Shape], names: &[&str], out: &mut Vec<Rect>) {
    for s in shapes {
        match s {
            Shape::Text(t) if names.contains(&t.galley.text()) => out.push(t.galley.rect.translate(t.pos.to_vec2())),
            Shape::Vec(v) => drawn(v, names, out),
            _ => {}
        }
    }
}

#[test]
fn nothing_beside_it_moves() {
    let mut h = window("view.mail");
    // The two pills on its right (what is on its left is laid out before it).
    let pills = |h: &Window| -> Vec<Rect> {
        let shapes: Vec<Shape> = h.output().shapes.iter().map(|c| c.shape.clone()).collect();
        let mut found = Vec::new();
        drawn(&shapes, &["Copy Diagnostics", "Report a Problem"], &mut found);
        found
    };
    let before = pills(&h);
    assert_eq!(before.len(), 2, "both are found: {before:?}");
    click_box(&mut h);
    assert!(wide(&h));
    assert_eq!(pills(&h), before);
}

#[test]
fn without_animations_it_changes_at_once() {
    let mut h = window("view.mail");
    h.state_mut().execute("ui.animations", json!({"value": "off"})).unwrap();
    settle(&mut h);
    h.state_mut().execute("ui.focusSearch", json!({})).unwrap();
    h.run_steps(1);
    let first = rect(&h);
    settle(&mut h);
    assert!(wide(&h));
    assert_eq!(rect(&h), first, "no widths between the two");
}
