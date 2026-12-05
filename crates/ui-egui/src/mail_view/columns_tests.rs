// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! #344: real header clicks, saved configuration and aligned cells.
use super::*;
use crate::people_view::testing;
use egui::PointerButton;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use mailcraft_engine::SortBy;

#[test]
fn headers_sort_in_both_directions_and_selection_survives() {
    let mut w = testing::window("view.mail");
    w.state_mut().execute("ui.dismissReminder", json!({"all":true})).unwrap();
    w.state_mut().execute("view.readingPane", json!({"value":"off"})).unwrap();
    w.state_mut().execute("view.columns", json!({"enabled":true})).unwrap();
    w.run_steps(3);
    let id = w.state_mut().session.rows().first().unwrap().id;
    w.state_mut().execute("mail.select", json!({"id":id})).unwrap();
    w.run_steps(2);
    let selected = w.state().session.sel.clone();
    let center = w.state().hit.rect("columnHeader", Column::Subject as u64).unwrap().center();
    testing::click(&mut w, center, PointerButton::Primary, 1);
    assert_eq!(w.state().session.view.sort, SortBy::Subject);
    assert!(!w.state().session.view.sort_descending);
    testing::click(&mut w, center, PointerButton::Primary, 1);
    assert!(w.state().session.view.sort_descending);
    assert_eq!(w.state().session.sel, selected);
}

#[test]
fn settings_round_trip_keeps_order_widths_and_enabled_state() {
    let mut w = testing::window("view.mail");
    let value = json!({"enabled":true,"items":[{"column":"subject","width":390},{"column":"size","width":110}]});
    w.state_mut().execute("view.columns", value.clone()).unwrap();
    let prefs = w.state().prefs();
    let prefs = serde_json::from_value(serde_json::to_value(prefs).unwrap()).unwrap();
    let mut next = MailApp::new(
        mailcraft_engine::Session::at(mailcraft_engine::sample::mailbox(testing::now(), 0), testing::now(), 0),
        crate::Services::default(),
    );
    next.apply_prefs(prefs);
    assert_eq!(json!(next.session.prefs.columns), value);
    next.execute("view.reset", json!({})).unwrap();
    assert!(!next.session.prefs.columns.enabled);
}

#[test]
fn rendered_cells_align_with_headers_and_the_scrollbar_stays_on_screen() {
    let mut mailbox = mailcraft_engine::sample::mailbox(testing::now(), 0);
    let folder = mailbox.inbox().unwrap();
    let account = mailbox.default_account().unwrap().id;
    for i in 0..80 {
        mailbox
            .add_message(Message { folder, account, date: testing::now() - i, subject: format!("Synthetic column row {i}"), ..Default::default() })
            .unwrap();
    }
    let mut w = testing::window_on(mailbox, "view.mail");
    // The scroll bar in a lane of its own, as off a Mac (on one it floats over the rows).
    w.state_mut().overlay_scroll_bars = false;
    w.state_mut().execute("ui.dismissReminder", json!({"all":true})).unwrap();
    w.state_mut().execute("view.columns", json!({"enabled":true})).unwrap();
    w.state_mut().execute("view.readingPane", json!({"value":"off"})).unwrap();
    w.run_steps(4);
    let check = |w: &testing::Window| {
        let id = w
            .state()
            .session
            .mailbox
            .messages
            .keys()
            .copied()
            .find(|id| w.state().hit.rect("messageColumn", id * 16 + Column::Subject as u64).is_some())
            .unwrap();
        for column in [Column::From, Column::Subject, Column::Date] {
            let head = w.state().hit.rect("columnHeader", column as u64).unwrap();
            let body = w.state().hit.rect("messageColumn", id * 16 + column as u64).unwrap();
            assert!((head.min.x - body.min.x - 4.0).abs() < 0.1);
            assert!((body.max.x - head.max.x - 4.0).abs() < 0.1);
        }
        let scrollbar = w.state().hit.rect("listScroll", 0).unwrap();
        let sort = w.state().hit.rect("listSort", 1).unwrap();
        assert!(scrollbar.max.x <= sort.max.x + 50.0, "{scrollbar:?} outside {sort:?}");
    };
    check(&w);
    w.state_mut().execute("view.readingPane", json!({"value":"bottom"})).unwrap();
    w.run_steps(4);
    check(&w);
}

#[test]
fn resizing_a_column_changes_width_without_sorting() {
    use egui::{Event, Modifiers};
    let mut w = testing::window("view.mail");
    w.state_mut().execute("ui.dismissReminder", json!({"all":true})).unwrap();
    w.state_mut().execute("view.readingPane", json!({"value":"off"})).unwrap();
    w.state_mut().execute("view.columns", json!({"enabled":true})).unwrap();
    w.run_steps(3);
    let sort = (w.state().session.view.sort, w.state().session.view.sort_descending);
    let before = w.state().session.prefs.columns.items.iter().find(|c| c.column == Column::From).unwrap().width;
    let start = w.state().hit.rect("columnResize", Column::From as u64).unwrap().center();
    w.input_mut().events.push(Event::PointerMoved(start));
    w.step();
    w.input_mut().events.push(Event::PointerButton { pos: start, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    w.step();
    let end = start + vec2(55.0, 0.0);
    w.input_mut().events.push(Event::PointerMoved(end));
    w.step();
    w.input_mut().events.push(Event::PointerButton { pos: end, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    w.step();
    let after = w.state().session.prefs.columns.items.iter().find(|c| c.column == Column::From).unwrap().width;
    assert!(after > before, "{before} -> {after}");
    assert_eq!((w.state().session.view.sort, w.state().session.view.sort_descending), sort);
}

/// Press at `from`, move to `to` over a few frames, and let go.
fn drag(w: &mut testing::Window, from: egui::Pos2, to: egui::Pos2) {
    use egui::{Event, Modifiers};
    w.run_steps(45);
    w.input_mut().events.push(Event::PointerMoved(from));
    w.step();
    w.input_mut().events.push(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    w.step();
    for k in 1..=6 {
        w.input_mut().events.push(Event::PointerMoved(from + (to - from) * (k as f32 / 6.0)));
        w.step();
    }
    w.input_mut().events.push(Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    w.run_steps(2);
}

fn shown(w: &testing::Window) -> Vec<Column> {
    w.state().session.prefs.columns.items.iter().map(|c| c.column).collect()
}

fn press(w: &mut testing::Window, kind: &str, id: u64) {
    let at = w.state().hit.rect(kind, id).unwrap_or_else(|| panic!("no {kind} {id}")).center();
    testing::click(w, at, PointerButton::Primary, 1);
}

#[test]
fn show_columns_adds_moves_and_removes_as_outlooks_does() {
    use Column::*;
    let mut w = testing::window("view.mail");
    w.state_mut().execute("ui.dismissReminder", json!({"all":true})).unwrap();
    assert!(!w.state().session.prefs.columns.enabled);
    w.state_mut().execute("ui.dialog", json!({"name": "showColumns"})).unwrap();
    w.run_steps(2);
    assert_eq!(testing::dialog(&w), Some("showColumns"));
    // Size from the left goes to the end on the right, then up one.
    press(&mut w, "columnAvailable", Size as u64);
    press(&mut w, "columnsAdd", 0);
    press(&mut w, "columnShown", Size as u64);
    press(&mut w, "columnsUp", 0);
    // From goes back to the left; Subject can't.
    press(&mut w, "columnShown", From as u64);
    press(&mut w, "columnsRemove", 0);
    press(&mut w, "columnShown", Subject as u64);
    press(&mut w, "columnsRemove", 0);
    // Nothing changes before OK.
    assert_eq!(shown(&w), [Importance, Attachments, From, Subject, Date, Flag]);
    w.get_by_label("OK").click();
    w.run_steps(2);
    assert_eq!(testing::dialog(&w), None);
    assert_eq!(shown(&w), [Importance, Attachments, Subject, Date, Size, Flag]);
    assert!(w.state().session.prefs.columns.enabled, "OK shows the columns");
}

/// Show Columns chooses the message list's columns, so its button is only where that list is.
#[test]
fn add_columns_is_on_the_view_tab_only_with_the_message_list() {
    let mut w = testing::window("view.mail");
    let has = |w: &testing::Window| crate::ribbon::describe_tab(w.state(), "View").items().any(|item| item.key == "view.addColumns");
    assert!(has(&w));
    for module in ["view.people", "view.tasks", "view.calendar"] {
        w.state_mut().execute(module, json!({})).unwrap();
        assert!(!has(&w), "{module}");
    }
    w.state_mut().execute("view.mail", json!({})).unwrap();
    assert!(has(&w));
}

#[test]
fn cancel_leaves_the_columns_as_they_were() {
    let mut w = testing::window("view.mail");
    w.state_mut().execute("ui.dismissReminder", json!({"all":true})).unwrap();
    let before = w.state().session.prefs.columns.clone();
    w.state_mut().execute("ui.dialog", json!({"name": "showColumns"})).unwrap();
    w.run_steps(2);
    press(&mut w, "columnAvailable", Column::Size as u64);
    press(&mut w, "columnsAdd", 0);
    w.get_by_label("Cancel").click();
    w.run_steps(2);
    assert_eq!(testing::dialog(&w), None);
    assert_eq!(w.state().session.prefs.columns, before);
}

#[test]
fn a_heading_dragged_along_moves_and_one_dragged_off_goes() {
    use Column::*;
    let mut w = testing::window("view.mail");
    w.state_mut().execute("ui.dismissReminder", json!({"all":true})).unwrap();
    w.state_mut().execute("view.readingPane", json!({"value":"off"})).unwrap();
    w.state_mut().execute("view.columns", json!({"enabled":true})).unwrap();
    w.run_steps(3);
    let sort = (w.state().session.view.sort, w.state().session.view.sort_descending);
    let head = |w: &testing::Window, c: Column| w.state().hit.rect("columnHeader", c as u64).unwrap();
    // From, dropped past Date's middle, goes after Date, though the drag strayed onto the rows.
    let (from, date) = (head(&w, From), head(&w, Date));
    drag(&mut w, from.center(), pos2(date.max.x - 5.0, date.max.y + 30.0));
    assert_eq!(shown(&w), [Importance, Attachments, Subject, Date, From, Flag]);
    // Flag, dragged down off the row, is taken away; Subject is not.
    let flag = head(&w, Flag).center();
    drag(&mut w, flag, flag + vec2(0.0, 120.0));
    assert_eq!(shown(&w), [Importance, Attachments, Subject, Date, From]);
    let subject = head(&w, Subject).center();
    drag(&mut w, subject, subject + vec2(0.0, 120.0));
    assert_eq!(shown(&w), [Importance, Attachments, Subject, Date, From]);
    assert_eq!((w.state().session.view.sort, w.state().session.view.sort_descending), sort, "a drag doesn't sort");
}

#[test]
fn a_slow_drag_resizes_as_far_as_it_went() {
    use egui::{Event, Modifiers};
    let mut w = testing::window("view.mail");
    w.state_mut().execute("ui.dismissReminder", json!({"all":true})).unwrap();
    w.state_mut().execute("view.readingPane", json!({"value":"off"})).unwrap();
    w.state_mut().execute("view.columns", json!({"enabled":true})).unwrap();
    w.run_steps(3);
    let before = w.state().session.prefs.columns.items.iter().find(|c| c.column == Column::From).unwrap().width;
    let start = w.state().hit.rect("columnResize", Column::From as u64).unwrap().center();
    w.input_mut().events.push(Event::PointerMoved(start));
    w.step();
    w.input_mut().events.push(Event::PointerButton { pos: start, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    w.step();
    // Less than half a point a frame, 40 points in all.
    let mut at = start;
    for _ in 0..100 {
        at += vec2(0.4, 0.0);
        w.input_mut().events.push(Event::PointerMoved(at));
        w.step();
    }
    w.input_mut().events.push(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    w.step();
    let after = w.state().session.prefs.columns.items.iter().find(|c| c.column == Column::From).unwrap().width;
    assert!((i32::from(after) - i32::from(before) - 40).abs() <= 1, "{before} -> {after}");
}

#[test]
fn sent_items_name_who_mail_went_to() {
    let mut w = testing::window("view.mail");
    let app = w.state();
    let account = app.session.mailbox.default_account().unwrap().id;
    let sent = app.session.mailbox.folder_of_kind(account, mailcraft_model::FolderKind::Sent).unwrap();
    let m = app.session.mailbox.messages.values().find(|m| m.folder == sent && !m.to.is_empty()).expect("the sample has sent mail").clone();
    assert_eq!(super::super::who(&app.session, &m, false), m.to.iter().map(|a| a.display()).collect::<Vec<_>>().join("; "));
    assert!(!outgoing(app));
    assert_eq!(label(Column::From, outgoing(app)), "From");
    w.state_mut().execute("folder.select", json!({"id": sent})).unwrap();
    assert!(outgoing(w.state()));
    assert_eq!(label(Column::From, true), "To");
}

#[test]
fn quick_actions_stay_in_the_row_beside_the_scroll_bar() {
    let mut w = testing::window("view.mail");
    w.state_mut().overlay_scroll_bars = false;
    w.state_mut().execute("ui.dismissReminder", json!({"all":true})).unwrap();
    w.state_mut().execute("view.columns", json!({"enabled":true})).unwrap();
    w.state_mut().execute("view.readingPane", json!({"value":"off"})).unwrap();
    w.run_steps(4);
    let id = w.state_mut().session.rows().first().unwrap().id;
    let row = w.state().hit.rect("message", id).unwrap();
    // The scroll bar's lane, which the rows end before.
    let edge = w.state().hit.rect("listScroll", 0).unwrap().min.x;
    w.input_mut().events.push(egui::Event::PointerMoved(pos2(row.min.x + 60.0, row.center().y)));
    w.run_steps(3);
    let (flag, delete) = (w.state().hit.rect("messageFlag", id).unwrap(), w.state().hit.rect("messageDelete", id).unwrap());
    assert!(flag.max.x <= edge && delete.min.x > row.min.x, "{flag:?} {delete:?} past {edge}");
}

/// The review of #344: beside the reading pane the default columns ran past the list, and Received
/// and Flag could not be reached. They now give way to the usual rows until they all fit.
#[test]
fn columns_give_way_to_rows_until_they_all_fit() {
    let mut w = testing::window("view.mail");
    w.state_mut().execute("ui.dismissReminder", json!({"all":true})).unwrap();
    w.state_mut().execute("view.columns", json!({"enabled":true})).unwrap();
    w.run_steps(4);
    let headings = |w: &testing::Window| Column::ALL.iter().filter(|c| w.state().hit.rect("columnHeader", **c as u64).is_some()).count();
    let id = w.state_mut().session.rows().first().unwrap().id;
    let in_cells = |w: &testing::Window| w.state().hit.rect("messageColumn", id * 16 + Column::Subject as u64).is_some();
    // Beside the pane: the usual rows, and the choice stays on.
    assert_eq!(headings(&w), 0);
    assert!(!in_cells(&w) && w.state().hit.rect("message", id).is_some());
    assert!(w.state().session.prefs.columns.enabled);
    // The list can still be sorted from its own menu, and the heading has it when it comes back.
    w.state_mut().execute("view.sort", json!({"by":"subject"})).unwrap();
    w.state_mut().execute("view.readingPane", json!({"value":"off"})).unwrap();
    w.run_steps(4);
    let shown = w.state().session.prefs.columns.items.len();
    assert_eq!(headings(&w), shown);
    assert!(in_cells(&w));
    assert_eq!(w.state().session.view.sort, SortBy::Subject);
    // Every heading whole, inside the rows.
    let edge = w.state().hit.rect("message", id).unwrap().max.x;
    for spec in &w.state().session.prefs.columns.items {
        let head = w.state().hit.rect("columnHeader", spec.column as u64).unwrap();
        assert!(head.max.x <= edge, "{:?} at {head:?} past {edge}", spec.column);
    }
}

/// Going past the width they need takes the columns away and coming back returns them, and each
/// side stays as it is from frame to frame.
#[test]
fn a_window_narrowed_and_widened_crosses_between_columns_and_rows() {
    let mut w = testing::window("view.mail");
    w.state_mut().execute("ui.dismissReminder", json!({"all":true})).unwrap();
    w.state_mut().execute("view.columns", json!({"enabled":true})).unwrap();
    w.state_mut().execute("view.readingPane", json!({"value":"off"})).unwrap();
    w.run_steps(4);
    let heading = |w: &testing::Window| w.state().hit.rect("columnHeader", Column::Subject as u64).is_some();
    assert!(heading(&w));
    let need = super::width(&w.state().session.prefs.columns, super::super::lane_width(w.state()));
    // Past the threshold by a point, one way and the other.
    let id = w.state_mut().session.rows().first().unwrap().id;
    let row = w.state().hit.rect("message", id).unwrap().width();
    let beside = 1280.0 - (row + super::super::lane_width(w.state()));
    w.set_size(egui::vec2(beside + need - 1.0, 800.0));
    w.run_steps(4);
    assert!(!heading(&w), "1 pt short of {need}");
    w.run_steps(4);
    assert!(!heading(&w));
    w.set_size(egui::vec2(beside + need, 800.0));
    w.run_steps(4);
    assert!(heading(&w), "exactly {need}");
    w.run_steps(4);
    assert!(heading(&w));
}

/// A column's edge dragged far past the list stops where the columns still fit, so the columns
/// don't give way to rows under the pointer.
#[test]
fn a_column_dragged_wider_stops_at_what_the_list_has_room_for() {
    let mut w = testing::window("view.mail");
    w.state_mut().execute("ui.dismissReminder", json!({"all":true})).unwrap();
    w.state_mut().execute("view.columns", json!({"enabled":true})).unwrap();
    w.state_mut().execute("view.readingPane", json!({"value":"off"})).unwrap();
    w.run_steps(4);
    let handle = w.state().hit.rect("columnResize", Column::Subject as u64).unwrap().center();
    use egui::{Event, Modifiers};
    w.input_mut().events.push(Event::PointerMoved(handle));
    w.step();
    w.input_mut().events.push(Event::PointerButton { pos: handle, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    w.step();
    // A step at a time, as a hand does, and every frame on the way still in columns.
    for step in 1..=8 {
        w.input_mut().events.push(Event::PointerMoved(handle + vec2(step as f32 * 250.0, 0.0)));
        w.step();
        assert!(w.state().hit.rect("columnHeader", Column::Subject as u64).is_some(), "step {step}");
    }
    let end = handle + vec2(2000.0, 0.0);
    w.input_mut().events.push(Event::PointerButton { pos: end, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    w.run_steps(3);
    assert!(w.state().hit.rect("columnHeader", Column::Subject as u64).is_some(), "the columns stayed");
    let id = w.state_mut().session.rows().first().unwrap().id;
    let edge = w.state().hit.rect("message", id).unwrap().max.x;
    for spec in &w.state().session.prefs.columns.items {
        let head = w.state().hit.rect("columnHeader", spec.column as u64).unwrap();
        assert!(head.max.x <= edge, "{:?} at {head:?} past {edge}", spec.column);
    }
    let room = w.state().session.prefs.columns.items.iter().find(|c| c.column == Column::Subject).unwrap().width;
    assert!(room > 280, "it did grow: {room}");
}

#[test]
fn the_sort_arrow_stays_inside_its_heading_or_is_left_out() {
    let cell = egui::Rect::from_min_size(egui::pos2(100.0, 0.0), egui::vec2(60.0, 24.0));
    let x = super::sort_mark_x(cell, 20.0).unwrap();
    assert!(x > cell.min.x + 7.0 + 20.0 && x + 4.0 <= cell.max.x);
    assert_eq!(super::sort_mark_x(cell, 60.0), None);
}

#[test]
fn the_sort_arrow_points_up_while_the_arrangement_starts_where_it_naturally_does() {
    assert!(crate::mail_view::direction_up(SortBy::Date, true), "newest first");
    assert!(!crate::mail_view::direction_up(SortBy::Date, false));
    assert!(crate::mail_view::direction_up(SortBy::Subject, false), "A first");
    assert!(!crate::mail_view::direction_up(SortBy::Subject, true));
}

fn specs(columns: &[Column]) -> Vec<ColumnSpec> {
    columns.iter().map(|c| ColumnSpec::new(*c)).collect()
}

fn order(specs: &[ColumnSpec]) -> Vec<Column> {
    specs.iter().map(|s| s.column).collect()
}

/// Show Columns' OK applies what was changed in the dialog to the columns as they are by then.
#[test]
fn ok_applies_the_dialogs_changes_to_the_columns_as_they_are_now() {
    use Column::*;
    let base = [From, Subject, Date];
    // Only an addition here: a reorder made meanwhile stays, and the new column follows its
    // neighbour in the dialog.
    let shown = specs(&[From, Subject, Size, Date]);
    assert_eq!(order(&merged(&base, &shown, &specs(&[Subject, From, Date]))), [Subject, Size, From, Date]);
    // Moved here: the dialog's order wins.
    let shown = specs(&[Subject, From, Date]);
    assert_eq!(order(&merged(&base, &shown, &specs(&[From, Date, Subject]))), [Subject, From, Date]);
    // Added meanwhile: it stays, after the column before it then; moved here or not.
    let current = specs(&[From, Flag, Subject, Date]);
    assert_eq!(order(&merged(&base, &specs(&[From, Subject, Date, Size]), &current)), [From, Flag, Subject, Date, Size]);
    assert_eq!(order(&merged(&base, &specs(&[Subject, From, Date]), &current)), [Subject, From, Flag, Date]);
    // Removed meanwhile, untouched here: it stays removed, moved here or not.
    let current = specs(&[Subject, Date]);
    assert_eq!(order(&merged(&base, &specs(&[From, Subject, Date, Size]), &current)), [Subject, Date, Size]);
    assert_eq!(order(&merged(&base, &specs(&[Date, From, Subject]), &current)), [Date, Subject]);
    // Added both here and meanwhile: where it was put here, with the width it has now.
    let mut current = specs(&[Size, From, Subject, Date]);
    current[0].width = 99;
    let next = merged(&base, &specs(&[From, Size, Subject, Date]), &current);
    assert_eq!(order(&next), [From, Size, Subject, Date]);
    assert_eq!(next.get(1).map(|s| s.width), Some(99));
    // Removed here: it goes, whatever happened meanwhile.
    assert_eq!(order(&merged(&base, &specs(&[Subject, Date]), &specs(&[Date, From, Subject]))), [Date, Subject]);
    // A width changed meanwhile is kept.
    let mut current = specs(&base);
    current[2].width = 222;
    let next = merged(&base, &specs(&[From, Subject, Date, Size]), &current);
    assert_eq!(next.iter().find(|s| s.column == Date).map(|s| s.width), Some(222));
}

#[test]
fn ok_keeps_what_an_agent_changed_while_show_columns_was_open() {
    use Column::*;
    let mut w = testing::window("view.mail");
    w.state_mut().execute("ui.dismissReminder", json!({"all":true})).unwrap();
    w.state_mut().execute("ui.dialog", json!({"name": "showColumns"})).unwrap();
    w.run_steps(2);
    // Meanwhile an agent adds Size and widens Date.
    let mut items = w.state().session.prefs.columns.items.clone();
    items.iter_mut().filter(|s| s.column == Date).for_each(|s| s.width = 150);
    items.push(ColumnSpec::new(Size));
    w.state_mut().execute("view.columns", json!({"items": items})).unwrap();
    w.run_steps(2);
    // Here Categories is added after From.
    press(&mut w, "columnShown", From as u64);
    press(&mut w, "columnAvailable", Categories as u64);
    press(&mut w, "columnsAdd", 0);
    w.get_by_label("OK").click();
    w.run_steps(2);
    assert_eq!(testing::dialog(&w), None);
    assert_eq!(shown(&w), [Importance, Attachments, From, Categories, Subject, Date, Flag, Size]);
    let date = w.state().session.prefs.columns.items.iter().find(|s| s.column == Date).map(|s| s.width);
    assert_eq!(date, Some(150));
    assert!(w.state().session.prefs.columns.enabled);
}

#[test]
fn ok_with_nothing_changed_only_turns_the_columns_on() {
    let mut w = testing::window("view.mail");
    w.state_mut().execute("ui.dismissReminder", json!({"all":true})).unwrap();
    w.state_mut().execute("ui.dialog", json!({"name": "showColumns"})).unwrap();
    w.run_steps(2);
    let mut items = w.state().session.prefs.columns.items.clone();
    items.retain(|s| s.column != Column::Flag);
    w.state_mut().execute("view.columns", json!({"items": items})).unwrap();
    w.run_steps(2);
    w.get_by_label("OK").click();
    w.run_steps(2);
    assert_eq!(w.state().session.prefs.columns.items, items, "an untouched dialog doesn't put Flag back");
    assert!(w.state().session.prefs.columns.enabled);
}

/// With the reading pane beside it the list has no room for the columns, and Show Columns says so.
#[test]
fn show_columns_says_when_the_list_is_too_narrow_for_them() {
    let mut w = testing::window("view.mail");
    w.state_mut().execute("ui.dismissReminder", json!({"all":true})).unwrap();
    let narrow = |w: &testing::Window| w.state().hit.rect("columnsTooNarrow", 0).is_some();
    w.state_mut().execute("ui.dialog", json!({"name": "showColumns"})).unwrap();
    w.run_steps(2);
    assert!(narrow(&w), "beside the reading pane");
    assert!(w.query_by_label_contains("move the reading pane").is_some());
    w.state_mut().execute("view.readingPane", json!({"value":"off"})).unwrap();
    w.run_steps(2);
    assert!(!narrow(&w), "the whole width");
    press(&mut w, "columnAvailable", Column::Size as u64);
    press(&mut w, "columnsAdd", 0);
    assert!(!narrow(&w), "Size still fits");
    // Meanwhile an agent widens the columns so that they still fit as they are, and the dialog's
    // own as it opened would too, but not with Size beside them: only the merged result is too
    // wide, so the line measures that.
    let (room, lane) = w.state().list_room.unwrap();
    let mut current = w.state().session.prefs.columns.clone();
    let mut extra = (room - width(&current, lane) - f32::from(Column::Size.width()) / 2.0).floor();
    for spec in &mut current.items {
        let more = extra.min(800.0 - f32::from(spec.width)).max(0.0);
        spec.width += more as u16;
        extra -= more;
    }
    assert!(fits(&current, room, lane));
    w.state_mut().execute("view.columns", json!({"items": current.items})).unwrap();
    w.run_steps(2);
    assert!(narrow(&w), "the columns with Size are too wide now");
    assert!(w.query_by_label_contains("move the reading pane").is_none(), "the pane is off");
    // With no message list drawn there is nothing to measure.
    w.state_mut().execute("view.calendar", json!({})).unwrap();
    w.run_steps(2);
    assert!(!narrow(&w), "no list in Calendar");
}

#[test]
fn a_heading_dragged_left_goes_before_the_one_it_is_dropped_on() {
    use Column::*;
    let mut w = testing::window("view.mail");
    w.state_mut().execute("ui.dismissReminder", json!({"all":true})).unwrap();
    w.state_mut().execute("view.readingPane", json!({"value":"off"})).unwrap();
    w.state_mut().execute("view.columns", json!({"enabled":true})).unwrap();
    w.run_steps(3);
    let head = |w: &testing::Window, c: Column| w.state().hit.rect("columnHeader", c as u64).unwrap();
    // Date, dropped short of From's middle, goes before From.
    let (date, from) = (head(&w, Date), head(&w, From));
    drag(&mut w, date.center(), pos2(from.min.x + 5.0, from.center().y));
    assert_eq!(shown(&w), [Importance, Attachments, Date, From, Subject, Flag]);
}

#[test]
fn a_headings_menu_removes_its_column_but_never_subject() {
    use Column::*;
    let mut w = testing::window("view.mail");
    w.state_mut().execute("ui.dismissReminder", json!({"all":true})).unwrap();
    w.state_mut().execute("view.readingPane", json!({"value":"off"})).unwrap();
    w.state_mut().execute("view.columns", json!({"enabled":true})).unwrap();
    w.run_steps(3);
    let flag = w.state().hit.rect("columnHeader", Flag as u64).unwrap().center();
    testing::click(&mut w, flag, PointerButton::Secondary, 1);
    w.run_steps(2);
    w.get_by_label("Remove This Column").click();
    w.run_steps(2);
    assert_eq!(shown(&w), [Importance, Attachments, From, Subject, Date]);
    let subject = w.state().hit.rect("columnHeader", Subject as u64).unwrap().center();
    testing::click(&mut w, subject, PointerButton::Secondary, 1);
    w.run_steps(2);
    assert!(w.query_all_by_label("Remove This Column").next().is_some_and(|n| n.accesskit_node().is_disabled()), "greyed on Subject");
}

/// A heading dragged off the row passes over the rows; they don't light up or offer their quick
/// actions while it does, as they would for the pointer alone.
#[test]
fn rows_stay_quiet_while_a_heading_is_dragged_over_them() {
    use egui::{Event, Modifiers};
    let mut w = testing::window("view.mail");
    w.state_mut().execute("ui.dismissReminder", json!({"all":true})).unwrap();
    w.state_mut().execute("view.readingPane", json!({"value":"off"})).unwrap();
    w.state_mut().execute("view.columns", json!({"enabled":true})).unwrap();
    w.run_steps(45);
    let id = w.state_mut().session.rows().first().unwrap().id;
    let row = w.state().hit.rect("message", id).unwrap();
    let flag = w.state().hit.rect("columnHeader", Column::Flag as u64).unwrap().center();
    let over_row = pos2(flag.x, row.center().y);
    // The pointer alone over the row brings its quick actions.
    w.input_mut().events.push(Event::PointerMoved(over_row));
    w.run_steps(3);
    assert!(w.state().hit.rect("messageDelete", id).is_some(), "hovering the row offers Delete");
    // Flag's heading held and dragged down onto the same row: nothing.
    w.input_mut().events.push(Event::PointerMoved(flag));
    w.step();
    w.input_mut().events.push(Event::PointerButton { pos: flag, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    w.step();
    for k in 1..=6 {
        w.input_mut().events.push(Event::PointerMoved(flag + (over_row - flag) * (k as f32 / 6.0)));
        w.step();
    }
    w.run_steps(2);
    assert!(w.state().hit.rect("messageDelete", id).is_none(), "no quick actions under a dragged heading");
    assert!(w.state().hit.rect("messageFlag", id).is_none(), "no quick actions under a dragged heading");
    w.input_mut().events.push(Event::PointerButton { pos: over_row, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    w.run_steps(2);
}
