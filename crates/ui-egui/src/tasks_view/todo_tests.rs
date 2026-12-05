// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The To-Do List: the flagged messages among the tasks (#2369).

use mailcraft_model::FlagStatus;
use serde_json::json;

use super::*;
use crate::people_view::testing;

fn flagged(w: &testing::Window) -> Vec<Id> {
    let mut ids: Vec<Id> = w.state().session.mailbox.messages.values().filter(|m| m.flag == FlagStatus::Flagged).map(|m| m.id).collect();
    ids.sort_unstable();
    ids
}

#[test]
fn the_flagged_messages_are_rows_of_the_list_and_count() {
    let mut w = testing::window("view.tasks");
    let ctx = w.state().ctx.clone().unwrap();
    let ids = flagged(&w);
    assert_eq!(ids.len(), 2);
    let l = lists(w.state(), &ctx);
    let rows: Vec<Id> = l.layout.rows.iter().map(|r| r.id).collect();
    assert!(ids.iter().all(|id| rows.contains(id) && l.mail.contains_key(id)), "{rows:?}");
    let tasks = w.state().session.mailbox.tasks.values().filter(|t| !t.is_complete()).count();
    assert_eq!(l.counts[0], tasks + 2, "Active counts the flagged messages too");
    // Painted, each as a row of its own that can be clicked.
    w.run_steps(3);
    assert!(ids.iter().all(|id| w.state().hit.rect("todoMessage", *id).is_some()));
    // The tasks alone: no message.
    w.state_mut().execute("view.todoList", json!({"value": false})).unwrap();
    let l = lists(w.state(), &ctx);
    assert!(l.mail.is_empty() && l.layout.rows.iter().all(|r| !ids.contains(&r.id)));
    assert_eq!(l.counts[0], tasks);
}

#[test]
fn the_tick_marks_the_message_complete_and_again_flags_it() {
    let mut w = testing::window("view.tasks");
    let id = flagged(&w)[0];
    // All: a message marked complete moves to Completed, still in the list.
    w.state_mut().execute("view.taskFilter", json!({"value": "all"})).unwrap();
    // The tick at the row's left: Mark Complete, then flagged again.
    for expected in [FlagStatus::Complete, FlagStatus::Flagged] {
        w.run_steps(3);
        let tick = check_rect(w.state().hit.rect("todoMessage", id).unwrap()).center();
        testing::click(&mut w, tick, egui::PointerButton::Primary, 1);
        assert_eq!(w.state().session.mailbox.message(id).unwrap().flag, expected);
    }
}

#[test]
fn space_marks_the_selected_message_complete_and_again_flags_it() {
    let mut w = testing::window("view.tasks");
    let id = flagged(&w)[0];
    w.state_mut().execute("todo.select", json!({"message": id})).unwrap();
    w.run_steps(3);
    testing::key(&mut w, egui::Key::Space);
    assert_eq!(w.state().session.mailbox.message(id).unwrap().flag, FlagStatus::Complete);
    testing::key(&mut w, egui::Key::Space);
    assert_eq!(w.state().session.mailbox.message(id).unwrap().flag, FlagStatus::Flagged);
}

#[test]
fn up_and_down_select_a_messages_row() {
    let mut w = testing::window("view.tasks");
    let ctx = w.state().ctx.clone().unwrap();
    let l = lists(w.state(), &ctx);
    // The row before the first message's: a task's, selected; Down then selects the message.
    let at = l.layout.rows.iter().position(|r| l.mail.contains_key(&r.id)).unwrap();
    assert!(at > 0, "the sample's undated messages come after its dated tasks");
    let (before, message) = (l.layout.rows[at - 1].id, l.layout.rows[at].id);
    w.state_mut().execute("tasks.select", json!({"id": before})).unwrap();
    w.run_steps(3);
    testing::key(&mut w, egui::Key::ArrowDown);
    assert_eq!((w.state().session.sel.task, w.state().session.sel.todo_message), (None, Some(message)));
    testing::key(&mut w, egui::Key::ArrowUp);
    assert_eq!((w.state().session.sel.task, w.state().session.sel.todo_message), (Some(before), None));
}

#[test]
fn a_flag_due_next_week_is_under_next_week() {
    let mut w = testing::window("view.tasks");
    let ctx = w.state().ctx.clone().unwrap();
    let id = flagged(&w)[0];
    // Wednesday the 14th: next week (from Sunday) runs to the 24th.
    w.state_mut().execute("mail.flag", json!({"ids": [id], "due": "2026-10-20"})).unwrap();
    let l = lists(w.state(), &ctx);
    let mut heading = None;
    let mut under = None;
    for r in &l.layout.rows {
        if let Some(Heading::Due(b)) = r.heading {
            heading = Some(b);
        }
        if r.id == id {
            under = heading;
        }
    }
    assert_eq!(under, Some(Bucket::NextWeek));
}
