// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! In the window: the two actions a row offers under the pointer are the owner's choice (#1277).

use egui::{Event, PointerButton};
use mailcraft_model::{FolderKind, Id};
use serde_json::json;

use crate::people_view::testing;

const PLACES: [&str; 4] = ["messageDelete", "messageArchive", "messageMarkRead", "messageFlag"];

/// The window with `upper` and `lower` chosen, the pointer over the first message, and its id.
fn over_first(upper: &str, lower: &str) -> (testing::Window, Id) {
    let mut w = testing::window("view.mail");
    w.state_mut().execute("ui.dismissReminder", json!({"all": true})).unwrap();
    w.state_mut().execute("ui.rowAction", json!({"place": "upper", "action": upper})).unwrap();
    w.state_mut().execute("ui.rowAction", json!({"place": "lower", "action": lower})).unwrap();
    w.run_steps(3);
    let id = w.state_mut().session.rows()[0].id;
    let row = w.state().hit.rect("message", id).unwrap().center();
    w.input_mut().events.push(Event::PointerMoved(row));
    w.run_steps(2);
    (w, id)
}

fn offered(w: &testing::Window, id: Id) -> Vec<&'static str> {
    PLACES.into_iter().filter(|place| w.state().hit.rect(place, id).is_some()).collect()
}

fn click(w: &mut testing::Window, place: &str, id: Id) {
    let at = w.state().hit.rect(place, id).unwrap().center();
    testing::click(w, at, PointerButton::Primary, 1);
    w.run_steps(2);
}

#[test]
fn archive_in_place_of_delete_archives() {
    let (mut w, id) = over_first("flag", "archive");
    assert_eq!(offered(&w, id), ["messageArchive", "messageFlag"]);
    let (archive, flag) = (w.state().hit.rect("messageArchive", id).unwrap(), w.state().hit.rect("messageFlag", id).unwrap());
    assert!(archive.center().y > flag.center().y, "the lower one");
    click(&mut w, "messageArchive", id);
    let mb = &w.state().session.mailbox;
    assert_eq!(mb.message(id).and_then(|m| mb.folder(m.folder)).map(|f| f.kind), Some(FolderKind::Archive));
}

#[test]
fn mark_as_read_goes_both_ways_and_nothing_is_nothing() {
    let (mut w, id) = over_first("read", "none");
    assert_eq!(offered(&w, id), ["messageMarkRead"]);
    let read = |w: &testing::Window| w.state().session.mailbox.message(id).unwrap().read;
    let before = read(&w);
    click(&mut w, "messageMarkRead", id);
    assert_eq!(read(&w), !before);
    click(&mut w, "messageMarkRead", id);
    assert_eq!(read(&w), before);
    let (w, id) = over_first("none", "none");
    assert!(offered(&w, id).is_empty());
}

#[test]
fn the_choice_is_flag_and_delete_until_it_is_made_and_a_wrong_one_is_refused() {
    let ui: crate::UiState = serde_json::from_str("{}").unwrap();
    assert_eq!((ui.row_action_upper, ui.row_action_lower), (crate::swipe::Action::Flag, crate::swipe::Action::Delete));
    let mut w = testing::window("view.mail");
    for wrong in [json!({"place": "middle", "action": "flag"}), json!({"place": "upper", "action": "erase"}), json!({})] {
        assert!(w.state_mut().execute("ui.rowAction", wrong).is_err());
    }
    assert_eq!(w.state().ui.row_action_upper, crate::swipe::Action::Flag);
}
