// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! In the window: the two actions a row offers under the pointer are the owner's choice (#1277).

use egui::{Event, PointerButton};
use mailcraft_model::{FlagStatus, FolderKind, Id};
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
fn flag_and_delete_do_what_they_say_in_either_place() {
    for (upper, lower) in [("flag", "delete"), ("delete", "flag")] {
        let (mut w, id) = over_first(upper, lower);
        let flag = |w: &testing::Window| w.state().session.mailbox.message(id).unwrap().flag;
        w.state_mut().execute("mail.complete", json!({"ids": [id]})).unwrap();
        w.run_steps(2);
        for after in [FlagStatus::None, FlagStatus::Flagged, FlagStatus::None] {
            click(&mut w, "messageFlag", id);
            assert_eq!(flag(&w), after, "{upper} {lower}");
        }
        click(&mut w, "messageDelete", id);
        let mb = &w.state().session.mailbox;
        assert_eq!(mb.message(id).and_then(|m| mb.folder(m.folder)).map(|f| f.kind), Some(FolderKind::Deleted));
    }
}

/// In a single line two actions take the time's place; one leaves the time beside it, and no room
/// for the other.
#[test]
fn a_single_action_in_a_single_line_leaves_the_time() {
    for (upper, lower, only) in [("flag", "none", "messageFlag"), ("none", "delete", "messageDelete"), ("flag", "delete", "")] {
        let (mut w, id) = over_first(upper, lower);
        w.state_mut().execute("view.oneLine", json!({"value": true})).unwrap();
        w.run_steps(3);
        let row = w.state().hit.rect("message", id).unwrap().center();
        w.input_mut().events.push(Event::PointerMoved(row));
        w.run_steps(3);
        let time = w.state().hit.rect("messageTime", id);
        if only.is_empty() {
            assert_eq!(time, None);
            continue;
        }
        let (time, action) = (time.unwrap(), w.state().hit.rect(only, id).unwrap());
        let gap = action.min.x - time.max.x;
        assert!((super::QUICK_GAP - 0.01..=super::QUICK_GAP + 0.01).contains(&gap), "{only}: {time:?} {action:?}");
    }
}

/// With no action in the upper place, a flagged message still wears its flag there.
#[test]
fn a_flag_stays_where_no_action_takes_its_place() {
    let (w, id) = over_first("flag", "archive");
    let place = w.state().hit.rect("messageFlag", id).unwrap().center();
    let (mut w, id) = over_first("none", "archive");
    let drawn = |w: &testing::Window| w.output().shapes.iter().any(|s| (s.shape.visual_bounding_rect().center() - place).length() < 4.0);
    for (command, shown) in [("mail.clearFlag", false), ("mail.flag", true), ("mail.complete", true)] {
        w.state_mut().execute(command, json!({"ids": [id]})).unwrap();
        w.run_steps(3);
        assert_eq!(drawn(&w), shown, "{command}");
    }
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
