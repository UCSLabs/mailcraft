// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The words a command says its rules for agents in ([`crate::CommandSpec::safe`] and the methods
//! beside it). They stand under every command file, and [`crate::agent`], which goes by them, stands
//! above: here so that no command file needs anything of it (#2688).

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

/// How a command uses a param that names a file on disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileUse {
    /// Read; the command takes the bytes as `data` instead, with the file's name in `name_key`.
    Reads { name_key: &'static str },
    /// Written; without the param the command answers the bytes as `data`. `ext`: the extension
    /// the file must have ("" for any but programs and scripts).
    Writes { ext: &'static str },
    /// The mailbox file itself (and its content folder): never named by an agent.
    Refused,
    /// A folder that files are written into; without the param the command answers each file
    /// as `data`, which is what an agent gets.
    Folder,
}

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
