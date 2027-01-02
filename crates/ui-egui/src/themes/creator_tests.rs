// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Create Theme (#1203), worked by hand in the window: every way through it ends in a theme or
//! says why not.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use mailcraft_engine::Session;
use mailcraft_model::theme_file::Part;
use serde_json::json;

use crate::{MailApp, Services, UiState};

const NOW: i64 = 1_791_993_600;
type Window = Harness<'static, MailApp>;

/// File › Options with Create Theme open, in a window `height` high.
fn creating(ui: UiState, height: f32) -> Window {
    let mut app = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
    app.autosave = false;
    app.ui.themes = ui.themes;
    app.execute("ui.backstage", json!({"page": "options"})).unwrap();
    let mut h = Harness::builder().with_accessibility_check(false).allow_missing_glyphs().with_size(egui::vec2(1280.0, height)).build_ui_state(
        |ui, app: &mut MailApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        app,
    );
    h.run_steps(4);
    h.get_by_role_and_label(Role::Button, "Create Theme…").scroll_to_me();
    h.run_steps(8);
    press(&mut h, Role::Button, "Create Theme…");
    h
}

fn press(h: &mut Window, role: Role, label: &str) {
    // The popup's is the last drawn.
    h.get_all_by_role_and_label(role, label).last().unwrap().click();
    h.run_steps(6);
}

fn write(h: &mut Window, label: &str, text: &str, replace: bool) {
    h.get_by_role_and_label(Role::TextInput, label).focus();
    h.run_steps(2);
    if replace {
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.run_steps(2);
    }
    // A key at a time, as it is typed.
    for c in text.chars() {
        h.event(egui::Event::Text(c.to_string()));
        h.run_steps(2);
    }
}

fn can_press(h: &Window, label: &str) -> bool {
    h.query_by_role_and_label(Role::Button, label).is_some_and(|n| !n.accesskit_node().is_disabled())
}

fn color(h: &Window, at: usize, part: Part) -> Option<[u8; 3]> {
    h.state().ui.themes[at].colors().get(part).map(|c| [c.0, c.1, c.2])
}

fn says(h: &Window, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

#[test]
fn a_light_theme_and_a_dark_one_are_made_from_the_colors_offered() {
    for base in ["Light", "Dark"] {
        let mut h = creating(UiState::default(), 900.0);
        press(&mut h, Role::RadioButton, base);
        write(&mut h, "Name", "Mine", false);
        press(&mut h, Role::Button, "Create Theme");
        let made = &h.state().ui.themes;
        assert_eq!(made.len(), 1, "{base}");
        assert_eq!(made[0].dark(), base == "Dark");
        assert_eq!(h.state().ui.theme_file, "Mine");
        assert!(!says(&h, "Enter a name"), "{base}: it closes");
    }
}

#[test]
fn a_color_code_is_typed_a_key_at_a_time() {
    let mut h = creating(UiState::default(), 900.0);
    write(&mut h, "Name", "Typed", false);
    write(&mut h, "Accent", "#E0A4", true);
    assert!(says(&h, "“Accent” isn't a color"), "half a code is said, and kept");
    assert!(!can_press(&h, "Create Theme"));
    write(&mut h, "Accent", "58", false);
    press(&mut h, Role::Button, "Create Theme");
    assert_eq!(color(&h, 0, Part::Accent), Some([0xE0, 0xA4, 0x58]));
}

#[test]
fn a_color_that_would_be_refused_is_said_before_it_is_tried() {
    let mut h = creating(UiState::default(), 900.0);
    write(&mut h, "Name", "Glare", false);
    write(&mut h, "Window", "#FFFFFF", true);
    assert!(says(&h, "“Window” is too light or too dark"));
    assert!(!can_press(&h, "Create Theme"));
    // Light has colours of its own, and going back finds the dark ones as they were left.
    press(&mut h, Role::RadioButton, "Light");
    assert!(can_press(&h, "Create Theme"));
    press(&mut h, Role::RadioButton, "Dark");
    assert!(says(&h, "“Window” is too light or too dark"));
}

#[test]
fn a_theme_of_the_owners_is_replaced_only_by_a_button_that_says_so() {
    let mut h = creating(UiState::default(), 900.0);
    write(&mut h, "Name", "Mine", false);
    press(&mut h, Role::Button, "Create Theme");
    press(&mut h, Role::Button, "Create Theme…");
    assert!(says(&h, "Enter a name"), "a new one starts empty");
    write(&mut h, "Name", "Mine", false);
    write(&mut h, "Accent", "#E0A458", true);
    assert!(says(&h, "You already have a theme with that name") && h.query_by_role_and_label(Role::Button, "Create Theme").is_none());
    press(&mut h, Role::Button, "Replace Theme");
    assert_eq!(h.state().ui.themes.len(), 1);
    assert_eq!(color(&h, 0, Part::Accent), Some([0xE0, 0xA4, 0x58]));
}

#[test]
fn the_name_of_a_theme_of_mailcrafts_is_not_taken() {
    let mut h = creating(UiState::default(), 900.0);
    write(&mut h, "Name", "slate", false);
    assert!(says(&h, "Give yours another one") && !can_press(&h, "Create Theme"));
}

#[test]
fn the_button_is_in_the_window() {
    for height in [560.0, 720.0, 900.0] {
        let h = creating(UiState::default(), height);
        let button = h.get_by_role_and_label(Role::Button, "Create Theme").rect();
        assert!(button.min.y >= 0.0 && button.max.y <= height, "{height}: {button:?}");
    }
}
