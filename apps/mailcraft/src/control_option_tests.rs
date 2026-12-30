// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `--control` and its variable: a port is taken, and one that is missing or no number is said.

use super::*;

/// What `args` after `--control` come to, and what is left of them.
fn option(args: &[&str]) -> (Control, Vec<String>) {
    let mut rest = args.iter().map(|a| a.to_string()).peekable();
    let read = Control::from_option(&mut rest);
    (read, rest.collect())
}

const NO_PORT: Control = Control { port: None, unread: Some(OPTION) };

#[test]
fn a_port_is_taken_from_the_option_and_from_the_variable() {
    let asked = Control { port: Some(7991), unread: None };
    assert_eq!(option(&["7991", "--sample"]), (asked, vec!["--sample".to_string()]));
    assert_eq!(Control::from_variable(Some("7991")), asked);
    assert_eq!(Control::from_variable(None), Control::default());
    assert_eq!(Control::from_variable(Some("")), Control::default(), "emptied is not set");
}

#[test]
fn an_option_without_a_port_is_said_and_takes_nothing_from_the_next() {
    assert_eq!(option(&[]), (NO_PORT, vec![]));
    let (read, left) = option(&["--control-agents-only", "a.mailcraft"]);
    assert_eq!(read, NO_PORT);
    assert_eq!(left, ["--control-agents-only", "a.mailcraft"], "the next option still counts");
}

#[test]
fn what_is_no_port_number_is_said() {
    for wrong in ["on", "70000", "-1", "127.0.0.1:7991"] {
        assert_eq!(option(&[wrong]), (NO_PORT, vec![]), "{wrong}");
        assert_eq!(Control::from_variable(Some(wrong)), Control { port: None, unread: Some(VARIABLE) }, "{wrong}");
    }
}
