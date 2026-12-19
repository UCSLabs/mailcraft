// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The interface style: the setting, and what it leaves alone.

use serde_json::json;

use super::*;
use crate::UiState;

#[test]
fn the_style_is_off_until_chosen_and_survives_junk() {
    assert!(!UiState::default().mac_interface);
    let saved: UiState = serde_json::from_value(json!({"macInterface": "yes please"})).unwrap();
    assert!(!saved.mac_interface);
    let saved: UiState = serde_json::from_value(json!({"macInterface": true})).unwrap();
    assert!(saved.mac_interface);
}

#[test]
fn the_command_switches_it_and_refuses_other_values() {
    let mut app = MailApp::new(mailcraft_engine::Session::at(mailcraft_engine::sample::mailbox(0, 0), 0, 0), Default::default());
    app.run("ui.interfaceStyle", json!({"value": "mac"})).unwrap();
    assert!(app.ui.mac_interface);
    assert!(in_use(&app));
    assert!(app.run("ui.interfaceStyle", json!({"value": 3})).is_err());
    app.run("view.calendar", json!({})).unwrap();
    assert!(!in_use(&app), "the other modules keep the ribbon");
    app.run("ui.interfaceStyle", json!({"value": "classic"})).unwrap();
    assert!(!app.ui.mac_interface);
}
