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
    let mut w = testing::window("view.tasks");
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
