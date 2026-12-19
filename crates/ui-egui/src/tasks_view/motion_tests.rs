// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The task list's own animations (#1183): a task ticked off eases into its look, the chosen
//! filter's highlight glides, and another task's details come in.

use egui::Shape;
use serde_json::json;

use super::*;
use crate::people_view::testing;

fn window() -> testing::Window {
    let mut w = testing::window("view.tasks");
    let _ = w.state_mut().execute("ui.dismissReminder", json!({"all": true}));
    // The tests' harness stops egui's animations; these play them, as the window does.
    w.ctx.all_styles_mut(|s| s.animation_time = egui::Style::default().animation_time);
    w.state_mut().execute("view.taskFilter", json!({"value": "all"})).unwrap();
    w.run_steps(30);
    w
}

/// The radii of the circles painted around `center`, and whether each is filled.
fn circles(w: &testing::Window, center: egui::Pos2) -> Vec<(f32, bool)> {
    let at = |c: &egui::epaint::CircleShape| (c.center - center).length() < 0.5;
    testing::painted(w).iter().filter_map(|s| if let Shape::Circle(c) = s { at(c).then_some((c.radius, c.fill.a() > 0)) } else { None }).collect()
}

/// Ticked off, a task's check box fills from the middle out, in place within a quarter of a
/// second, and then nothing asks for frames; ticked on again with animations off, it is an
/// outline at once.
#[test]
fn a_task_ticked_off_eases_into_its_look() {
    let mut w = window();
    let ids = tasks::sorted(&w.state().session, TaskFilter::All);
    let id = *ids.iter().find(|id| w.state().session.mailbox.task(**id).is_some_and(|t| !t.is_complete())).unwrap();
    let check = |w: &testing::Window| check_rect(w.state().hit.rect("task", id).unwrap()).center();
    assert_eq!(circles(&w, check(&w)), [(8.0, false)]);
    w.state_mut().execute("tasks.complete", json!({"id": id})).unwrap();
    w.step();
    w.step();
    let between = circles(&w, check(&w));
    assert!(between.iter().any(|(r, filled)| *filled && *r > 4.0 && *r < 8.5), "{between:?}");
    assert!(between.iter().any(|(_, filled)| !filled), "the outline goes as the fill comes: {between:?}");
    w.run_steps(16);
    assert_eq!(circles(&w, check(&w)), [(8.5, true)]);
    w.run();

    w.state_mut().execute("ui.animations", json!({"value": "off"})).unwrap();
    w.run_steps(3);
    w.state_mut().execute("tasks.complete", json!({"id": id})).unwrap();
    w.step();
    assert_eq!(circles(&w, check(&w)), [(8.0, false)]);
    w.run();
}

/// The chosen filter's highlight glides from the filter chosen before; another task's details
/// fade in. Both are in place within a quarter of a second.
#[test]
fn the_filter_glides_and_the_details_come_in() {
    let mut w = window();
    let t = Tokens::get(&w.ctx);
    // The filters' highlight: the lowest rect a filter's height filled with the selection's colour
    // (the To-Do List and Tasks above them have one of their own).
    let highlight = |w: &testing::Window| {
        let filled = testing::painted(w).into_iter().filter_map(|s| if let Shape::Rect(r) = s { Some(r) } else { None });
        filled
            .filter(|r| r.fill == t.selection && (r.rect.height() - 26.0).abs() < 0.5 && r.rect.width() > 100.0)
            .map(|r| r.rect.min.y)
            .max_by(f32::total_cmp)
            .unwrap()
    };
    let all = highlight(&w);
    w.state_mut().execute("view.taskFilter", json!({"value": "active"})).unwrap();
    w.run_steps(16);
    let active = highlight(&w);
    assert!(active < all);
    w.state_mut().execute("view.taskFilter", json!({"value": "all"})).unwrap();
    w.step();
    let y = highlight(&w);
    assert!(y > active && y < all, "{active} < {y} < {all}");
    w.run_steps(16);
    assert_eq!(highlight(&w), all);

    // The details' title is the largest of the texts that say it.
    let ink = |w: &testing::Window, title: &str| {
        let texts = testing::painted(w).into_iter().filter_map(|s| if let Shape::Text(t) = s { Some(t) } else { None });
        texts.filter(|t| t.galley.text() == title).max_by(|x, y| x.galley.size().y.total_cmp(&y.galley.size().y)).unwrap().fallback_color.a()
    };
    let ids = tasks::sorted(&w.state().session, TaskFilter::All);
    let (a, b) = (ids[0], ids[1]);
    let title = |w: &testing::Window, id: Id| shown_title(w.state().session.mailbox.task(id).unwrap());
    w.state_mut().execute("tasks.select", json!({"id": a})).unwrap();
    w.run_steps(30);
    let settled = ink(&w, &title(&w, a));
    w.state_mut().execute("tasks.select", json!({"id": b})).unwrap();
    w.step();
    assert!(ink(&w, &title(&w, b)) < settled, "the details come in");
    w.run_steps(16);
    assert_eq!(ink(&w, &title(&w, b)), settled);
    w.run();
}

/// The To-Do List and Tasks above the filters have a highlight of their own, which glides from
/// one to the other as the filters' does, and is in place within a quarter of a second.
#[test]
fn the_to_do_list_and_tasks_highlight_glides_too() {
    let mut w = window();
    let t = Tokens::get(&w.ctx);
    // Theirs: the topmost rect a row's height filled with the selection's colour.
    let highlight = |w: &testing::Window| {
        let filled = testing::painted(w).into_iter().filter_map(|s| if let Shape::Rect(r) = s { Some(r) } else { None });
        filled
            .filter(|r| r.fill == t.selection && (r.rect.height() - 26.0).abs() < 0.5 && r.rect.width() > 100.0)
            .map(|r| r.rect.min.y)
            .min_by(f32::total_cmp)
            .unwrap()
    };
    w.state_mut().execute("view.todoList", json!({"value": true})).unwrap();
    w.run_steps(30);
    let to_do = highlight(&w);
    w.state_mut().execute("view.todoList", json!({"value": false})).unwrap();
    w.step();
    w.step();
    let y = highlight(&w);
    w.run_steps(16);
    let tasks = highlight(&w);
    assert!(to_do < y && y < tasks, "{to_do} < {y} < {tasks}");
    w.run();
}

/// A task ticked off out of sight with animations off is done when Tasks is shown again, though
/// they were turned on in between: the tick isn't played afterwards.
#[test]
fn a_task_ticked_off_out_of_sight_is_not_ticked_again() {
    let mut w = window();
    let ids = tasks::sorted(&w.state().session, TaskFilter::All);
    let id = *ids.iter().find(|id| w.state().session.mailbox.task(**id).is_some_and(|t| !t.is_complete())).unwrap();
    w.state_mut().execute("view.calendar", json!({})).unwrap();
    w.run_steps(3);
    w.state_mut().execute("ui.animations", json!({"value": "off"})).unwrap();
    w.run_steps(3);
    w.state_mut().execute("tasks.complete", json!({"id": id})).unwrap();
    w.run_steps(3);
    w.state_mut().execute("ui.animations", json!({"value": "on"})).unwrap();
    w.run_steps(3);
    w.state_mut().execute("view.tasks", json!({})).unwrap();
    w.step();
    let center = check_rect(w.state().hit.rect("task", id).unwrap()).center();
    assert_eq!(circles(&w, center), [(8.5, true)]);
}

/// The task above the selected one is done and leaves the list: the highlight goes up with the
/// selected one's row at once. Another task picked, it glides.
#[test]
fn the_highlight_stays_on_a_task_whose_row_moves() {
    let mut w = window();
    w.state_mut().execute("view.taskFilter", json!({"value": "active"})).unwrap();
    w.run_steps(3);
    let t = Tokens::get(&w.ctx);
    let row = |w: &testing::Window, id: Id| w.state().hit.rect("task", id).unwrap();
    let ids: Vec<Id> =
        tasks::sorted(&w.state().session, TaskFilter::Active).into_iter().filter(|id| w.state().hit.rect("task", *id).is_some()).collect();
    let (first, chosen, other) = (ids[0], ids[1], ids[2]);
    let highlight = |w: &testing::Window| {
        let list = row(w, chosen);
        let filled = testing::painted(w).into_iter().filter_map(|s| if let Shape::Rect(r) = s { Some(r) } else { None });
        filled.filter(|r| r.fill == t.selection && (r.rect.size() - list.size()).length() < 0.5).map(|r| r.rect.min.y).next().unwrap()
    };
    w.state_mut().execute("tasks.select", json!({"id": chosen})).unwrap();
    w.run_steps(30);
    let before = row(&w, chosen).min.y;
    assert_eq!(highlight(&w), before);
    w.state_mut().execute("tasks.complete", json!({"id": first})).unwrap();
    w.step();
    let after = row(&w, chosen).min.y;
    assert!(after < before, "its row went up: {before} {after}");
    assert_eq!(highlight(&w), after);
    w.run_steps(20);
    w.state_mut().execute("tasks.select", json!({"id": other})).unwrap();
    w.step();
    let (from, y, to) = (row(&w, chosen).min.y, highlight(&w), row(&w, other).min.y);
    assert!(from < y && y < to, "{from} < {y} < {to}");
}
