// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! In the window: over a row of two lines, the quick flag stays at the end of the sender's line
//! and Delete sits under it, at the end of the time's line; the time keeps clear of that column
//! whether the pointer is over the row or not, so nothing moves when it comes.

use egui::{Event, PointerButton, Rect};
use mailcraft_model::Id;
use serde_json::json;

use crate::people_view::testing;

fn hit(w: &testing::Window, kind: &str, id: Id) -> Option<Rect> {
    w.state().hit.rect(kind, id)
}

fn hover(w: &mut testing::Window, at: egui::Pos2) {
    w.input_mut().events.push(Event::PointerMoved(at));
    w.run_steps(3);
}

fn window(one_line: bool) -> (testing::Window, Id) {
    let mut w = testing::window("view.mail");
    w.state_mut().execute("ui.dismissReminder", json!({"all": true})).unwrap();
    w.state_mut().execute("view.oneLine", json!({"value": one_line})).unwrap();
    w.run_steps(3);
    let id = w.state_mut().session.rows().get(1).map(|r| r.id).unwrap();
    (w, id)
}

#[test]
fn delete_sits_under_the_flag_on_the_times_line() {
    let (mut w, id) = window(false);
    let row = hit(&w, "message", id).unwrap();
    // Away from the row: where its time is.
    hover(&mut w, egui::pos2(row.center().x, row.min.y - 200.0));
    let time = hit(&w, "messageTime", id).unwrap_or_else(|| panic!("no time on {id}"));
    assert!(hit(&w, "messageDelete", id).is_none());

    hover(&mut w, row.center());
    let flag = hit(&w, "messageFlag", id).unwrap();
    let delete = hit(&w, "messageDelete", id).unwrap();
    // The flag at the end of the sender's line, above the time's.
    assert!(flag.max.x <= row.max.x && flag.max.y <= time.center().y, "{flag:?} {time:?}");
    // Delete in the flag's column, on the time's line, below the flag and not over it.
    assert_eq!((delete.min.x, delete.max.x), (flag.min.x, flag.max.x), "{delete:?} {flag:?}");
    assert!(delete.min.y >= flag.max.y, "{delete:?} {flag:?}");
    assert!(delete.min.y < time.center().y && time.center().y < delete.max.y, "{delete:?} {time:?}");
    assert!(delete.max.y <= row.max.y, "inside its row: {delete:?} {row:?}");
    // Still big enough to hit without aiming.
    for b in [flag, delete] {
        assert!(b.width() >= 18.0 && b.height() >= 16.0, "{b:?}");
    }
    // The time ends where the target's does, before Delete's column, and stays there.
    assert!((time.max.x - (row.max.x - super::TIME_RIGHT)).abs() <= 1.0, "{time:?} {row:?}");
    assert!(time.max.x <= delete.min.x, "{time:?} {delete:?}");
    assert_eq!(hit(&w, "messageTime", id), Some(time), "the time doesn't move under the pointer");

    // Delete does what it says.
    testing::click(&mut w, delete.center(), PointerButton::Primary, 1);
    w.run_steps(2);
    assert!(w.state().session.mailbox.message(id).is_none_or(|m| m.folder != w.state().session.view.folder), "deleted");
}

/// In a single line there is no line under the flag: Delete stays beside it.
#[test]
fn in_a_single_line_delete_stays_beside_the_flag() {
    let (mut w, id) = window(true);
    let row = hit(&w, "message", id).unwrap();
    hover(&mut w, row.center());
    let flag = hit(&w, "messageFlag", id).unwrap();
    let delete = hit(&w, "messageDelete", id).unwrap();
    assert_eq!(delete.center().y, flag.center().y);
    assert!(delete.max.x <= flag.min.x, "{delete:?} {flag:?}");
}
