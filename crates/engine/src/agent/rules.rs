// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What each command says of itself for agents, looked up by its id: an engine command where it
//! is defined ([`crate::CommandSpec::safe`] and the methods beside it), the window's in
//! [`super::window_commands`].

use std::collections::BTreeMap;
use std::sync::LazyLock;

use super::window_commands::WINDOW_COMMANDS;
use super::{Access, FileUse};

/// Whether an agent names the messages a command acts on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Names {
    /// It may leave them to the selection, or the command acts on none.
    Any,
    /// `ids` (or `id`) is needed ([`crate::CommandSpec::names_messages`]).
    Messages,
    /// The same, for one message ([`crate::CommandSpec::names_one_message`]).
    OneMessage,
}

/// One command's rules: the fields of [`crate::CommandSpec`] of the same names.
#[derive(Clone, Copy, Debug)]
pub(super) struct Rules {
    /// `None`: not decided, and so refused.
    pub access: Option<Access>,
    pub names: Names,
    pub file: Option<(&'static str, FileUse)>,
    pub says: &'static [&'static str],
}

/// Every command's, built once. (Nothing that makes the registry asks for a command's rules. Each
/// id is stated once: `rules_tests.rs`.)
static RULES: LazyLock<BTreeMap<&'static str, Rules>> = LazyLock::new(|| {
    let registry = crate::cmd::registry();
    let engine = registry.all().iter().map(|c| (c.id, Rules { access: c.agent, names: c.names, file: c.file, says: c.says }));
    engine.chain(WINDOW_COMMANDS.iter().map(|c| (c.id, c.rules))).collect()
});

/// The rules of the command `id`, if there is one.
pub(super) fn of(id: &str) -> Option<&'static Rules> {
    RULES.get(id)
}

/// Every command's, by id.
pub(super) fn all() -> impl Iterator<Item = (&'static str, &'static Rules)> {
    RULES.iter().map(|(id, rules)| (*id, rules))
}
