// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Of what each account's server last said, and of where its messages are.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, Weak};

use mailcraft_model::auto_replies::{AutoReplyStatus, ExternalAudience};
use mailcraft_model::contact_sync::FolderOwner;
use mailcraft_model::messages::Chunk;
use mailcraft_model::sync::{EwsFolderState, GraphMessage, JmapContactPlace};
use mailcraft_model::{AccountKind, FolderKind, Id};
use mailcraft_time::{Date, Timestamp, Weekday};

use crate::Scope;

/// What is known of an account's automatic replies, as its server last said.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Known {
    pub status: AutoReplyStatus,
    /// From and up to, for replies sent between a start and an end; `None` when the server named
    /// none, or one that isn't a time.
    pub start: Option<Timestamp>,
    pub end: Option<Timestamp>,
    /// The replies inside the organisation and outside it, as plain text.
    pub internal: String,
    pub external: String,
    pub audience: ExternalAudience,
}

/// Which requests an account's address books were last taken in from ([`mailcraft_model::sync::EwsDirectoryRequest::turn`]).
#[derive(Default)]
pub(crate) struct BooksRead {
    /// Of each book, by whose it is and its id.
    pub(crate) read: HashMap<(FolderOwner, String), u64>,
    /// Of each book, the newest request number already given out when something was last taken
    /// in for it: a read asked for before that number knows nothing of what that taking in
    /// brought, and may not sweep it away (CodeRabbit on #3093).
    pub(crate) said: HashMap<(FolderOwner, String), u64>,
    /// Of the list of them, and that list.
    pub(crate) listed: (u64, Vec<JmapContactPlace>),
}

/// Where an Exchange server was when it was last asked about the calendars and the contacts
/// folders of an account at `email` ([`mailcraft_model::sync::EwsDirectoryRequest::calendar_places`]): only so that it
/// isn't made to go through a folder from the start again. It says nothing of what is here, so
/// it holds through an undo or another opening, and for a folder that is to be read anyway.
#[derive(Default)]
pub(crate) struct Places {
    pub(crate) email: String,
    /// (An empty state: the server wouldn't answer from where it was, nor is it asked again from
    /// the position the mailbox keeps of a contacts folder.)
    pub(crate) calendars: Vec<EwsFolderState>,
    pub(crate) contacts: Vec<EwsFolderState>,
}

/// Where each message a server knows is, by its server id: kept between pages, as finding one
/// otherwise means a walk through every message of the mailbox.
#[derive(Debug, Default)]
pub struct ServerIndex {
    /// By account and server id: each mailbox names its messages by itself, so two mailboxes
    /// (an account and a shared mailbox opened through it) may use the same id for two messages.
    pub(crate) ids: HashMap<(Id, String), Id>,
    /// How many messages the mailbox had when this was last right: anything else that added or
    /// removed one makes it walk again.
    pub(crate) count: usize,
    /// The messages being moved out of a server's mailbox, for each page to ask of.
    pub(crate) moving: MovingOut,
}

/// The messages with a [`mailcraft_model::Message::moving_out`], by the chunk of the map of messages they are in: a
/// page looks again only into the chunks changed since the one before it, as
/// [`crate::rules_due`] does (each chunk is held weakly there for the same reason).
#[derive(Debug, Default)]
pub(crate) struct MovingOut {
    pub(crate) chunks: BTreeMap<Id, (Weak<Chunk>, Vec<(Id, String)>)>,
}

/// What the walks over each account's messages found, chunk by chunk, under what
/// ([`crate::cmd::graph_up::message_changes`]). In memory only; asked through `&Session`, hence the lock.
#[derive(Debug, Default)]
pub(crate) struct WalkMemo {
    pub(crate) kept: Mutex<HashMap<Id, (WalkContext, BTreeMap<Id, (Weak<Chunk>, Found)>)>>,
}

/// What the walk reads besides the messages of a chunk: the account's kind and its folders, as
/// `destination` and the check for a draft Exchange files itself read them. Another one, and every
/// chunk is walked again.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct WalkContext {
    pub(crate) kind: Option<AccountKind>,
    /// Each folder of the account: its id, the one it lies in (a special folder is one that lies in
    /// none), kind, server id, whether it waits for the server's
    /// listing, and whether the server is to make it (`made_on_server`).
    pub(crate) folders: Vec<(Id, Option<Id>, FolderKind, Option<String>, bool, bool)>,
}

/// What a walk found in one chunk of messages for an account ([`WalkMemo`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Found {
    /// Changes of its messages waiting to go (marks and moves).
    pub(crate) changes: usize,
    /// One of its messages is being moved out of the account.
    pub(crate) moving_out: bool,
    /// Drafts of the account in it whose change waits to go.
    pub(crate) drafts: usize,
}

/// The search on the server under way for the search in view. Never saved.
#[derive(Clone, Debug, Default)]
pub struct ServerSearch {
    /// Counts the searches: a request carries it, and an answer for another is not taken in.
    pub ticket: u64,
    /// The search these are for: the query, the scope, and the folder in view.
    pub(crate) key: Option<(String, Scope, Id, Option<(Date, Weekday)>, Option<String>)>,
    /// The received-date bounds captured with this ticket.
    pub(crate) received: Option<(Option<Timestamp>, Option<Timestamp>)>,
    pub mailboxes: Vec<Searched>,
    /// Newest first.
    pub results: Vec<ServerResult>,
    /// What went wrong, each said once.
    pub errors: Vec<String>,
    /// Some of the search was checked on this computer: terms Graph's search doesn't understand.
    pub checked_here: bool,
    /// The last try couldn't reach the server.
    pub offline: bool,
}

/// One mailbox a search on the server goes to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Searched {
    pub account: Id,
    /// The folder's server id, for Current Folder; empty for the whole mailbox.
    pub folder: String,
    /// Where its next page is, as its server named it; empty before the first.
    pub next: String,
    /// It was asked at least once.
    pub asked: bool,
    /// Its server has no more to give (or won't give any).
    pub done: bool,
    /// A page of it is being asked for now.
    pub waiting: bool,
}

/// A message the server found that is not on this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerResult {
    pub account: Id,
    /// The folder of this mailbox it is in.
    pub folder: Id,
    /// What the server said of it: what its row shows.
    pub found: GraphMessage,
    /// Once opened, the message it became here.
    pub opened: Option<Id>,
}
