// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Of the import of a `.pst` file.

use std::collections::HashMap;

use mailcraft_model::Id;

/// An import under way: where it puts what it reads, and what it has put in, so that the whole
/// import is one step to undo, a batch that fails is taken out again, and the names of the
/// folders it makes are looked up in an index of its own rather than by reading every folder.
pub struct Running {
    pub(crate) identity: String,
    pub(crate) account: Id,
    pub(crate) place: Place,
    /// The folder the mail goes into: found or made when mail first lands (a file of contacts
    /// alone makes none).
    pub(crate) top: Option<Id>,
    pub(crate) paths: HashMap<Vec<String>, Id>,
    /// The names under each folder of the account (lowercase), with the folder when mail may go
    /// into it (a folder of its own kind, an Outbox or a server's isn't the one).
    pub(crate) names: HashMap<Option<Id>, HashMap<String, Option<Id>>>,
    /// The next number to try for a name taken by a folder mail may not go into.
    pub(crate) next: HashMap<(Id, String), u32>,
    pub(crate) made: Vec<Id>,
    pub(crate) added: Vec<Id>,
    /// The contacts it put in.
    pub(crate) contacts: Vec<Id>,
    /// The events and to-dos it put in, and the calendar it made.
    pub(crate) plans: crate::session::ImportedPlans,
    /// The calendar a new event goes into, once found or made.
    pub(crate) calendar: Option<Id>,
    /// Bytes this import has added to memory (`MEMORY_BUDGET`).
    pub(crate) resident: u64,
    /// The contacts' pictures it has kept and left out.
    pub(crate) pictures: Pictures,
    /// The attachments held in memory, by content, so that a file carried by many messages is one
    /// copy (#815).
    pub(crate) shared: HashMap<[u8; 32], std::sync::Arc<Vec<u8>>>,
}

/// Where the mail goes: a new folder named after the file (the default), or under a folder on
/// this computer the owner picked. Never an account on a server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    New(String),
    Under(Id),
}

/// The contacts' pictures of one import, counted against `PICTURE_BUDGET` apart from the
/// messages' memory: they are held in memory whether or not there is a mailbox file.
#[derive(Default)]
pub(crate) struct Pictures {
    /// Bytes of those kept.
    pub(crate) kept: u64,
    /// The contacts that came in without theirs because there was no room left for it, as the
    /// report names them (at most `MAX_PICTURES_LEFT_OUT`), and how many more.
    pub(crate) left_out: Vec<String>,
    pub(crate) more: usize,
}
