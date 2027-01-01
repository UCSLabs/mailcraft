// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Of the import of a folder of mailbox files, and what every import of mail uses.

use std::sync::atomic::{AtomicBool, AtomicUsize};

use mailcraft_model::Message;

/// How far a scan or an import has come, and whether its owner has had enough. Shared between the
/// thread that does the work and the window that shows it: counts only go up, and `cancel` is
/// looked at between files and between messages.
#[derive(Default)]
pub struct Progress {
    /// Folders looked into.
    pub folders: AtomicUsize,
    /// Mailbox files found.
    pub files: AtomicUsize,
    /// Messages found so far.
    pub messages: AtomicUsize,
    pub(crate) cancelled: AtomicBool,
}

/// A whole tree read and parsed: what [`crate::import_tree::load_path`] and [`crate::import_tree::load_entries`] hand to the window, and
/// [`crate::import_tree::finish`] puts into the mailbox in one go.
pub struct Parsed {
    pub(crate) top: String,
    pub(crate) files: Vec<ParsedFile>,
    pub(crate) skipped: Vec<(String, &'static str)>,
    pub(crate) notes: Vec<String>,
    pub(crate) stopped: bool,
    pub(crate) count_only: bool,
    /// The mailbox file the messages' content was written beside, if it was.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) keep_at: Option<std::path::PathBuf>,
    /// (After the messages, which name it: let go of last.)
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) written: Option<crate::store::Written>,
    pub(crate) in_part: Vec<InPart>,
}

/// A mailbox file read and parsed, off the window's thread, waiting to be put into the mailbox.
pub struct ParsedFile {
    pub(crate) dirs: Vec<String>,
    pub(crate) name: String,
    /// Its messages. Past `HELD` bytes of them their content is on disk (or, for a preview, let
    /// go of), and these hold their headers.
    pub(crate) messages: Vec<std::sync::Arc<Message>>,
    /// What each of them needs the bytes it came as for.
    pub(crate) sealed: Vec<Sealed>,
}

/// A file that came in, but not all of it.
pub(crate) struct InPart {
    pub(crate) path: String,
    /// Messages that came in ([`crate::import_tree::finish`] counts them), when there were more than are read.
    pub(crate) stopped_after: Option<usize>,
    /// Messages larger than one may be.
    pub(crate) too_large: usize,
    /// Encrypted messages there was no room for.
    pub(crate) no_room: usize,
}

/// What a message read from a file loses with the bytes it came as, when there is no room to keep
/// them (`mailcraft_model::MAX_ORIGINAL`, `MAX_ORIGINALS`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sealed {
    /// Nothing: it is neither signed nor Encrypted.
    No,
    /// The check of its signature.
    Signed,
    /// All it says: an Encrypted message is only ever opened from those bytes, and no server has
    /// them again.
    Encrypted,
}

/// What makes a message the same mail as another: its Message-ID, and a digest of the rest of its
/// [`mailcraft_model::MailIdentity`] (a quick look-up; a hit is compared whole, [`crate::cmd::imported_dupes::Twins`]).
pub type Key = (String, u64);
