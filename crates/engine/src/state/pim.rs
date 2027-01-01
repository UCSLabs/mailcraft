// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Of the calendar, and of the calendar and contacts servers.

use std::collections::{HashMap, HashSet};

use mailcraft_model::{Event, Id};
use mailcraft_time::Weekday;
use serde::{Deserialize, Serialize};

use crate::Session;

/// The working hours an account's mailbox has (Microsoft 365 keeps them with the mailbox's
/// settings), as a host brought them. Kept with the preferences, not in the mailbox file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MailboxHours {
    /// The address of the account whose mailbox they are.
    pub email: String,
    pub days: Vec<Weekday>,
    /// From and up to, in minutes of the day, by the clock of the zone the mailbox has them in.
    pub start: u16,
    pub end: u16,
    /// What the mailbox calls that zone.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub zone: String,
    /// That zone's offset from UTC (minutes east) when the hours were brought, when a host could
    /// tell; without it the times are taken as this computer's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset: Option<i32>,
}

/// Let go of the working hours kept for an account the mailbox no longer has: they were its
/// mailbox's, and go with it (#325).
pub(crate) fn forget_gone_hours(s: &mut Session) {
    let gone = s
        .prefs
        .mailbox_hours
        .as_ref()
        .is_some_and(|hours| !s.mailbox.accounts.iter().any(|a| a.email.trim().eq_ignore_ascii_case(hours.email.trim())));
    if gone {
        s.prefs.mailbox_hours = None;
    }
}

/// A resource read in that no event here names by its ETag ([`Session::dav_seen`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    /// The collection it is in.
    pub collection: String,
    /// The ETag it came with (empty: none).
    pub etag: String,
    /// When it was read (Unix seconds).
    pub at: i64,
    /// It gave no event here (a to-do, or a document that isn't a calendar).
    pub bare: bool,
}

/// What the session remembers of each account's contacts server ([`Session::dav_contacts`]).
#[derive(Clone, Debug, Default)]
pub struct Memory {
    /// When its address books were last listed (Unix seconds).
    pub(crate) listed: HashMap<Id, i64>,
    /// When it was last asked; none when its last read left something to go on with.
    pub(crate) asked: HashMap<Id, i64>,
    /// Its place in the order the accounts were asked in (the one asked longest ago is next, also
    /// when another has something left to go on with every time), and how many times it was, so
    /// that each address book has its turn at being read first.
    pub(crate) turns: HashMap<Id, (u64, usize)>,
    /// Cards read in that no contact here tells the state of: `bare` (it gave no contact: not read
    /// again until it changes), without an ETag, or not kept as it came (both read again after a
    /// day).
    pub(crate) seen: HashMap<Id, HashMap<String, Seen>>,
    /// The cards of contacts that went from the server ([`crate::cmd::dav_contacts_up`]).
    pub(crate) old: OldCards,
    /// What the owner is yet to hear of changes that couldn't be sent.
    pub(crate) say: Vec<String>,
}

/// The cards of contacts that went from the server, by the contact's id here, so that one made
/// again is made from its own card.
// lean: for the session only, as Undo is; after a restart one that went meanwhile is made again
// from what is shown here of it (no photo), and that is said. Keep them beside the mailbox if it shows.
#[derive(Clone, Debug, Default)]
pub struct OldCards {
    pub(crate) cards: HashMap<Id, String>,
    pub(crate) bytes: usize,
}

/// What the command under way put aside of the calendar and contacts servers, and what it is to
/// let go of ([`Session::dav_aside`]). Each command has its own; one run inside another hands it on
/// when it has gone through, as the outer one may still fail.
#[derive(Default)]
pub(crate) struct Aside {
    /// As it was before the command first forgot any of it.
    pub(crate) remembered: Option<Box<Remembered>>,
    pub(crate) let_go: Vec<LetGo>,
}

/// Documents kept beside the mailbox that a command is done with.
pub(crate) enum LetGo {
    /// Everything kept for the account beside the mailbox file at this place
    /// ([`crate::dav_raw::drop_all`]).
    #[cfg(not(target_arch = "wasm32"))]
    All(std::path::PathBuf, Id),
    /// The account's documents that no event names any more.
    Events(Id),
    /// The account's cards that no contact names any more.
    Cards(Id),
}

/// What the session remembers of the calendar and contacts servers: see its fields of these names
/// (`dav_…`).
pub(crate) struct Remembered {
    pub(crate) listed: HashMap<Id, i64>,
    pub(crate) asked: HashMap<Id, (i64, usize)>,
    pub(crate) seen: HashMap<Id, HashMap<String, Seen>>,
    pub(crate) contacts: Memory,
    pub(crate) wanted: HashMap<(Id, String), u8>,
    pub(crate) generation: HashMap<Id, u64>,
    pub(crate) sent: HashMap<Id, Event>,
    pub(crate) again: HashSet<Id>,
    pub(crate) own_asked: HashMap<Id, i64>,
    pub(crate) asked_from: HashMap<Id, HashMap<String, (String, String)>>,
}
