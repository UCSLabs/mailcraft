// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Sets of keyboard shortcuts (#2833). A command's own keys are Outlook's
//! ([`CommandSpec::shortcut`]); a set is what it changes of them. Whatever shows a key or acts on
//! one asks the set in force ([`crate::Session::key_set`]), never the command itself, so that a
//! key is the same in a tooltip, in the menu bar, in the window and for an agent. Which set that
//! is the owner chooses ([`KeyChoice`]).

use serde::{Deserialize, Deserializer, Serialize};

use crate::CommandSpec;

/// The keys that delete in the Mac's set.
const DELETE: &str = "Delete / Backspace / Mod+D";

/// A set of keys: the commands that have other keys than their own, and those keys, written as
/// [`CommandSpec::shortcut`] writes them (none: the command has no key in this set).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeySet {
    changes: &'static [(&'static str, &'static str)],
}

impl KeySet {
    /// Every command's own keys: Outlook's.
    pub const OUTLOOK: KeySet = KeySet::new(&[]);

    /// The Mac's: the everyday keys of the mail program that comes with macOS, where Outlook's do
    /// something else or nothing there. The rest stay Outlook's. (Of alternatives the menu bar and
    /// the tooltips show the first they can.)
    pub const MAC: KeySet = KeySet::new(&[
        ("compose.send", "Mod+Shift+D / Mod+Enter"),
        // (While a message is written; otherwise it is New Appointment's, as in Outlook.)
        ("compose.attach", "Mod+Shift+A"),
        ("mail.forward", "Mod+Shift+F"),
        // (While a message is written it is Find's.)
        ("view.search", "Mod+F / Mod+E / F3"),
        // (Mark as Read and Mark as Unread keep theirs.)
        ("mail.toggleRead", "Mod+Shift+U"),
        ("mail.junk", "Mod+Shift+J"),
        ("sync.request", "Mod+Shift+N / F9"),
        // A Mac's delete key is Backspace: it deletes, so archiving has a key of its own.
        ("mail.delete", DELETE),
        ("calendar.delete", DELETE),
        ("people.delete", DELETE),
        ("tasks.delete", DELETE),
        ("mail.archive", "Mod+Ctrl+A"),
    ]);

    /// Every set there is: a new one is listed here, and the tests of the sets then check it (no
    /// key twice, every key one a press can make).
    pub const ALL: &'static [KeySet] = &[KeySet::OUTLOOK, KeySet::MAC];

    /// The commands' own keys, but for `changes`: a command's id and its keys instead.
    pub const fn new(changes: &'static [(&'static str, &'static str)]) -> Self {
        KeySet { changes }
    }

    /// The commands whose keys the set changes, with their keys.
    pub fn changes(self) -> &'static [(&'static str, &'static str)] {
        self.changes
    }

    /// The keys of `command`, alternatives with ` / ` between them; empty when it has none.
    pub fn of(self, command: &CommandSpec) -> &'static str {
        self.changes.iter().find(|(id, _)| *id == command.id).map_or(command.shortcut, |(_, keys)| keys)
    }

    /// Each key of `command`.
    pub fn each(self, command: &CommandSpec) -> impl Iterator<Item = &'static str> {
        self.of(command).split(" / ").filter(|k| !k.is_empty())
    }

    /// Whether `key` is one of `command`'s.
    pub fn has(self, command: &CommandSpec, key: &str) -> bool {
        self.each(command).any(|k| k.eq_ignore_ascii_case(key))
    }
}

impl Default for KeySet {
    fn default() -> Self {
        KeySet::OUTLOOK
    }
}

/// The set the owner chose (File › Options › General, `file.options`), kept with the other options.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum KeyChoice {
    #[default]
    Outlook,
    /// On a Mac alone: its keys are for that keyboard.
    Mac,
}

impl KeyChoice {
    /// In the order they are offered.
    pub const ALL: [KeyChoice; 2] = [KeyChoice::Outlook, KeyChoice::Mac];

    /// As it is saved, and as `file.options` takes it.
    pub fn code(self) -> &'static str {
        match self {
            KeyChoice::Outlook => "outlook",
            KeyChoice::Mac => "mac",
        }
    }

    pub fn from_code(code: &str) -> Option<KeyChoice> {
        KeyChoice::ALL.into_iter().find(|c| c.code() == code)
    }

    /// Whether it can be chosen on this computer. That goes by what the program was built for,
    /// not by the system it runs on: in a browser on a Mac some of the Mac's keys are the
    /// browser's own and never reach the page (⇧⌘N opens a private window), so the browser build
    /// offers the default alone.
    pub fn offered(self) -> bool {
        self == KeyChoice::Outlook || cfg!(target_os = "macos")
    }

    pub fn set(self) -> KeySet {
        match self {
            KeyChoice::Outlook => KeySet::OUTLOOK,
            KeyChoice::Mac => KeySet::MAC,
        }
    }
}

/// One this version doesn't know (a later one's) reads as Outlook's, rather than losing every
/// other option with it.
impl<'de> Deserialize<'de> for KeyChoice {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let saved = serde_json::Value::deserialize(d)?;
        Ok(saved.as_str().and_then(KeyChoice::from_code).unwrap_or_default())
    }
}
