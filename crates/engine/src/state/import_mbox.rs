// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Of the import of an `.mbox` file.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64};

use mailcraft_model::{Id, Message};

use super::import_tree::{Key, Sealed};

/// How far the reading of a file has come, and whether its owner has had enough: shared between
/// the thread that reads and the window that shows it.
#[derive(Default)]
pub struct Progress {
    pub(crate) read: AtomicU64,
    pub(crate) total: AtomicU64,
    pub(crate) messages: AtomicU64,
    pub(crate) cancelled: AtomicBool,
}

/// An mbox file read, waiting to be put into the mailbox ([`crate::cmd::import::import_read`]).
pub struct Read {
    pub(crate) name: String,
    pub(crate) folder: Id,
    pub(crate) keep_at: Option<PathBuf>,
    pub(crate) messages: Vec<Arc<Message>>,
    /// What each of them needs the bytes it came as for.
    pub(crate) sealed: Vec<Sealed>,
    /// Left out as they are in the folder already, or twice in the file.
    pub(crate) already: usize,
    /// What those are: one gone from the folder since must not be said to be there.
    pub(crate) left_out: HashSet<Key>,
    /// Passed over: larger than one message may be.
    pub(crate) too_large: usize,
    /// Not looked at, after the most one import takes.
    pub(crate) not_read: usize,
    /// (After the messages, which name it: let go of last.)
    pub(crate) written: Option<crate::store::Written>,
}
