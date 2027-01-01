// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The words for what an agent may do: what needs the owner, by kind, and a command's class. Which
//! command is which, and the gate itself, are in `agent.rs`.

use serde_json::Value;

/// What needs the owner, by kind. `--allow <class>` names them, but for [`Class::Leave`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Class {
    /// Writes to anybody (sends mail, answers or forwards meetings, puts mail in the Outbox or on
    /// another account's server) or reaches out to the web for a message (its pictures, a
    /// meeting's link).
    Send,
    /// Deletes for good (or throws away what an agent wrote in a message and didn't save; what
    /// the owner wrote is [`Access::Asked`] about, #494).
    Delete,
    /// Closes the message the owner is writing, or puts another in its place, when the owner has
    /// changes in it that aren't saved; they go to Drafts first (#494). Asked every time: no
    /// `--allow` names it, as the owner leaves their message themselves when they mean to.
    Leave,
    /// Accounts, sign-ins, the application id, what is remembered of them.
    Accounts,
    /// Opens, replaces or saves the mailbox file.
    Mailbox,
    /// Options, signatures, rules, the Safe and Blocked Senders lists, picture download settings.
    Settings,
    /// Raw pointer and keyboard input into the window (anything, including Send). Never asked
    /// about: only `--allow input` lets it through.
    Input,
}

impl Class {
    /// The classes `--allow` names: every one but [`Class::Leave`].
    pub const ALL: [Class; 6] = [Class::Send, Class::Delete, Class::Accounts, Class::Mailbox, Class::Settings, Class::Input];

    pub fn as_str(self) -> &'static str {
        match self {
            Class::Send => "send",
            Class::Delete => "delete",
            Class::Leave => "leave",
            Class::Accounts => "accounts",
            Class::Mailbox => "mailbox",
            Class::Settings => "settings",
            Class::Input => "input",
        }
    }

    pub fn parse(s: &str) -> Option<Class> {
        Class::ALL.into_iter().find(|c| c.as_str().eq_ignore_ascii_case(s.trim()))
    }

    /// What the class is, for a refusal or the docs.
    pub fn what(self) -> &'static str {
        match self {
            Class::Send => "it writes to other people or reaches out to the web",
            Class::Delete => "it deletes for good",
            Class::Leave => "it takes the window off the message the owner is writing",
            Class::Accounts => "it changes an account or a sign-in",
            Class::Mailbox => "it opens, replaces or saves the mailbox file",
            Class::Settings => "it changes options, signatures or rules",
            Class::Input => "it clicks or types in the window",
        }
    }
}

/// A command's class for agents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// Reading, searching, flagging, filing, local edits, ordinary synchronisation.
    Safe,
    /// Only with the owner's yes (bridged: a question in the window; headless: `--allow`).
    Owner(Class),
    /// Only with the owner's yes in the window, every time, whatever `--allow` says (#494): what
    /// the owner is writing or changing and hasn't saved. Headless never: only the window's owner
    /// writes or changes anything.
    Asked(Class),
    /// Not for agents at all (the host's own protocol, file pickers, the clipboard).
    Never,
}

impl Access {
    /// `"safe"`, `"owner"` or `"never"` (`engine.commands` lists it as `agent`, with `needs`).
    pub fn label(self) -> &'static str {
        match self {
            Access::Safe => "safe",
            Access::Owner(_) | Access::Asked(_) => "owner",
            Access::Never => "never",
        }
    }

    /// Add `agent` (`"safe"`, `"owner"`, `"never"`) and, for `"owner"`, `needs` (the `--allow`
    /// class) to a command's description.
    pub(crate) fn describe(self, v: &mut Value) {
        if let Some(o) = v.as_object_mut() {
            o.insert("agent".into(), Value::from(self.label()));
            if let Access::Owner(c) = self {
                o.insert("needs".into(), Value::from(c.as_str()));
            }
        }
    }
}
