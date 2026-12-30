// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The line that says `--control` came without a port number.

use egui_kittest::kittest::Queryable as _;

use crate::people_view::testing;

#[test]
fn the_line_names_what_was_given_and_goes_when_put_away() {
    let mut w = testing::window("view.mail");
    assert!(w.query_by_label_contains("port number").is_none(), "nothing is said when nothing is wrong");
    w.state_mut().control_unread = Some("--control");
    w.run_steps(3);
    assert!(w.query_by_label_contains("--control needs a port number").is_some());
    let ok = w.state().hit.rect("controlNoticeOk", 0).unwrap().center();
    w.hover_at(ok);
    w.drag_at(ok);
    w.drop_at(ok);
    w.run_steps(3);
    assert!(w.query_by_label_contains("port number").is_none());
}
