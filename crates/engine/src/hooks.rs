// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What the session asks of the parts of the engine above it, and when: one function for each
//! moment of a command ([`Session::run`]) and of an undo or redo. The registry carries them with
//! the commands, and every one of them has to be given: none may be left out by mistake. The ones
//! MailCraft runs with are put together in `cmd/registry.rs`.
//!
//! A command: [`Hooks::saves_first`]; the command itself; then, unless it failed,
//! [`Hooks::agent_refuses`] (an agent's command), [`Hooks::refuses`] (a step to undo),
//! [`Hooks::done`] and [`Hooks::agent_done`] (an agent's). A refusal puts everything back as it
//! was, and nothing after it is asked. An undo or redo is a command like any other, and while it
//! runs: [`Hooks::after_undo`], then [`Hooks::reveal`].

use mailcraft_model::{Id, Mailbox};
use serde_json::Value;

use crate::permissions::Class;
use crate::undo::Touched;
use crate::{CmdError, Session};

/// See the module's documentation for the order they are called in.
#[derive(Clone, Copy)]
pub(crate) struct Hooks {
    /// Before the command `id`, with its params: the messages being written that it takes the
    /// window off, by their `compose` id, and that are saved to Drafts first (#442).
    pub saves_first: fn(&Session, &str, &Value) -> Vec<u64>,
    /// What an agent's command `id` did, from the mailbox before it to the one after, against what
    /// the owner lets it do: an error puts the mailbox back. There is no session without it.
    pub agent_refuses: fn(&str, &Mailbox, &Mailbox, &[Class]) -> Result<(), CmdError>,
    /// What a command that is a step to undo did, from the mailbox before it: an error when it
    /// can't be (#209), which puts the mailbox back.
    pub refuses: fn(&Session, &Mailbox) -> Result<(), CmdError>,
    /// The command went through.
    pub done: fn(&mut Session),
    /// An agent's command went through: what it made, from the mailbox before it, is marked as
    /// the agent's (#891).
    pub agent_done: fn(&Mailbox, &mut Mailbox),
    /// An undo or redo has put its mailbox in place of the one given, and what it selects not yet:
    /// what the servers are to be told of it, by what the step did.
    pub after_undo: fn(&mut Session, &Mailbox, &Touched),
    /// The undo or redo has this contact selected again: shown in People's list (#631).
    pub reveal: fn(&mut Session, Id),
}

#[cfg(test)]
impl Hooks {
    /// For a test of the session alone: nothing is asked of the parts above it, and an agent's
    /// commands are all refused.
    pub(crate) fn none() -> Self {
        Hooks {
            saves_first: |_, _, _| Vec::new(),
            agent_refuses: |id, _, _, _| Err(CmdError::Failed(format!("`{id}`: nothing here says what an agent may do; nothing was changed"))),
            refuses: |_, _| Ok(()),
            done: |_| {},
            agent_done: |_, _| {},
            after_undo: |_, _, _| {},
            reveal: |_, _| {},
        }
    }
}

#[cfg(test)]
#[path = "hooks_tests.rs"]
mod tests;
