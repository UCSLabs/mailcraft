// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The card look's details of a task, as the design has them: the list keeps a width of its own
//! and the details take the rest; a ring ticks the task off beside its title, a star makes it
//! important, and its fields are rows of their own.

use egui_kittest::kittest::{NodeT as _, Queryable as _};
use serde_json::json;

use crate::people_view::testing;

#[test]
fn the_card_looks_task_details_are_the_designs() {
    let mut w = testing::modern_window("view.tasks");
    let tasks = &w.state().session.mailbox.tasks;
    let id = tasks.values().find(|t| !t.is_complete() && t.importance == mailcraft_model::Importance::Normal).map(|t| t.id).unwrap();
    w.state_mut().execute("tasks.select", json!({"id": id})).unwrap();
    w.run_steps(4);
    // (The ribbon's Mark Complete is a check box of the same name: the ring is a button.)
    let button = |n: &egui_kittest::Node<'_>| n.accesskit_node().role() == egui::accesskit::Role::Button;
    for label in ["Mark Complete", "Important", "Edit", "Delete", "Close"] {
        assert!(w.query_all_by_label(label).any(|n| button(&n)), "{label}");
    }
    // The star: important, and back.
    w.get_by_label("Important").click();
    w.run_steps(3);
    assert_eq!(w.state().session.mailbox.tasks[&id].importance, mailcraft_model::Importance::High);
    w.get_by_label("Not Important").click();
    w.run_steps(3);
    assert_eq!(w.state().session.mailbox.tasks[&id].importance, mailcraft_model::Importance::Normal);
    // The ring ticks it off.
    w.query_all_by_label("Mark Complete").find(|n| button(n)).expect("the ring").click();
    w.run_steps(3);
    assert!(w.state().session.mailbox.tasks[&id].is_complete());
}

/// In the card look a flagged message in the To-Do List is a row as a task's: its subject level
/// with the ring, and where it is on the line under it.
#[test]
fn a_flagged_message_is_a_row_as_a_tasks_in_the_card_look() {
    let mut w = testing::modern_window("view.tasks");
    w.state_mut().execute("view.todoList", json!({"value": true})).unwrap();
    w.run_steps(4);
    let flagged =
        w.state().session.mailbox.messages.values().find(|m| m.flag == mailcraft_model::FlagStatus::Flagged).map(|m| (m.id, m.subject.clone()));
    let (id, subject) = flagged.expect("a flagged message in the sample");
    let row = w.state().hit.rect("todoMessage", id).expect("its row");
    let texts: Vec<(String, egui::Rect)> = w
        .output()
        .shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Text(t) if row.contains_rect(c.shape.visual_bounding_rect()) => {
                Some((t.galley.text().to_string(), c.shape.visual_bounding_rect()))
            }
            _ => None,
        })
        .collect();
    let at = |text: &str| texts.iter().find(|(t, _)| t == text).map(|(_, r)| r.center().y).unwrap_or_else(|| panic!("{text} in {texts:?}"));
    assert!((at(&subject) - (row.min.y + 18.0)).abs() < 2.0, "the subject level with the ring");
    assert!((at("Inbox") - (row.min.y + 37.0)).abs() < 2.0, "where it is, on the line under it");
}

/// A right click on a row that isn't picked picks it, which opens the details and moves the list
/// to a pane beside them: its menu opens all the same.
#[test]
fn the_first_right_click_on_a_task_opens_its_menu() {
    for theme in ["modernLight", "light"] {
        let mut w = testing::modern_window("view.tasks");
        w.state_mut().execute("ui.theme", json!({"value": theme})).unwrap();
        w.state_mut().execute("ui.dismissReminder", json!({"all": true})).unwrap();
        w.state_mut().execute("tasks.select", json!({"id": null})).unwrap();
        w.run_steps(4);
        let mut ids: Vec<u64> = w.state().session.mailbox.tasks.values().filter(|t| !t.is_complete()).map(|t| t.id).collect();
        ids.sort_unstable();
        let (id, row) = ids.iter().find_map(|id| Some((*id, w.state().hit.rect("task", *id)?))).expect("a task's row");
        testing::click(&mut w, row.center(), egui::PointerButton::Secondary, 1);
        w.run_steps(3);
        assert_eq!(w.state().session.sel.task, Some(id), "{theme}");
        assert!(egui::Popup::is_any_open(&w.ctx), "{theme}: its menu");
    }
}
