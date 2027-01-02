// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Each command says once what an agent may do with it.

use std::collections::BTreeSet;

use super::window_commands::WINDOW_COMMANDS;
use super::*;

#[test]
fn every_command_states_its_rules_once() {
    let registry = crate::cmd::registry();
    let mut seen = BTreeSet::new();
    for id in registry.all().iter().map(|c| c.id).chain(WINDOW_COMMANDS.iter().map(|c| c.id)) {
        assert!(seen.insert(id), "{id} is stated twice: which of its classes counts isn't said");
    }
    assert_eq!(seen.len(), rules::all().count());
    // Nor may one command say two: the last would count, whichever it is.
    let twice = |c: &crate::CommandSpec| c.agent_twice;
    assert!(!registry.all().iter().any(twice));
    let said = crate::CommandSpec::new("test.twice", "Twice", "", |_, _| Ok(Value::Null)).asks(Class::Send);
    assert!(!twice(&said) && twice(&said.safe()));
    // The window's are the window's, and the engine has none of them.
    assert!(registry.all().iter().all(|c| !c.id.starts_with("ui.")));
    assert!(WINDOW_COMMANDS.iter().all(|c| c.id.starts_with("ui.")));
}

#[test]
fn a_command_that_says_nothing_is_refused() {
    let silent = crate::CommandSpec::new("test.silent", "Silent", "", |_, _| Ok(Value::Null));
    assert_eq!(silent.agent, None);
    assert_eq!(access("test.silent"), None);
    assert!(runnable().all(|id| matches!(access(id), Some(Access::Safe | Access::Owner(_)))));
    assert!(matches!(check(&Session::empty(), "test.silent", &json!({}), &Class::ALL), Verdict::Refuse(_)));
}
