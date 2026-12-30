// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The log's line about what held the window ([`crate::holds`]).

use std::time::Duration;

use mailcraft_engine::Session;

use crate::holds::{Holds, LONG};
use crate::{MailApp, Services};

#[test]
fn a_line_only_for_what_took_long_and_not_one_for_each() {
    let mut holds = Holds::default();
    assert_eq!(holds.line("drawing", LONG), None);
    assert_eq!(holds.line("mail.list", Duration::from_millis(2_300)).as_deref(), Some("the window stood still for 2.3 s: mail.list"));
    // More of them at once: counted, and told with the next line.
    for _ in 0..3 {
        assert_eq!(holds.line("drawing", Duration::from_secs(5)), None);
    }
    holds.forget_when();
    let line = holds.line("taking in a synchronisation", Duration::from_secs(5)).unwrap();
    assert_eq!(line, "the window stood still for 5.0 s: taking in a synchronisation (3 more since the last such line)");
}

/// A command is named by its id; what isn't one of MailCraft's could say anything.
#[test]
fn a_command_is_named_by_its_id_and_nothing_else_is() {
    let app = MailApp::new(Session::empty(), Services::default());
    assert_eq!(app.command_name("mail.list"), "mail.list");
    assert_eq!(app.command_name("ui.sync"), "ui.sync");
    assert_eq!(app.command_name("ada@example.org"), "an unknown command");
}

/// What a thing did inside another is its own, and the other's is what is left.
#[test]
fn time_is_counted_once() {
    let mut app = MailApp::new(Session::empty(), Services::default());
    app.held("drawing", |app| {
        app.held("mail.list", |_| std::thread::sleep(Duration::from_millis(20)));
        assert!(app.holds.inside() >= Duration::from_millis(20));
    });
    let all = app.holds.inside();
    app.held("drawing", |app| assert_eq!(app.holds.inside(), Duration::ZERO));
    assert!(app.holds.inside() >= all);
}
