// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Keeping the owner's record ([`mailcraft_model::own_record`]: their autocorrect list and custom
//! dictionary) on their mail server in step with this computer's: read, merge, and write back only
//! what differs, over exactly the version that was read.
//!
//! Where it is kept is a [`Shelf`]'s to know. There is one so far, a file in the server's file
//! storage (`dav_files.rs`). Another only has to read the record with its version and to write over
//! that version.

use mailcraft_dav::http::HttpExchange;
use mailcraft_model::own_record::{MAX_BYTES, OwnRecord, OwnRecordAsk, OwnRecordDone, OwnRecordProblem as Problem};

use crate::dav::files::{FileShelf, SETTINGS};
use crate::dav::{Passwords, Wire};

/// How often another computer may write in between before this one leaves it for later.
const TRIES: usize = 5;

/// What is on the shelf.
pub(crate) struct Found {
    pub(crate) body: Vec<u8>,
    /// What says that it is this one still, for [`Shelf::write`].
    pub(crate) version: String,
}

/// What a write came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Written {
    Done,
    /// Nothing was written: it isn't the version that was read any more, or there is one now.
    Changed,
}

/// A place on a server that holds one record for the account that signs in, and nobody else's.
pub(crate) trait Shelf {
    /// What is there, of at most [`MAX_BYTES`].
    fn read(&mut self) -> Result<Option<Found>, Problem>;
    /// Put `body` there: over the version `over`, or only where there is nothing yet. A shelf that
    /// can't hold itself to that answers [`Problem::NoStorage`] and writes nothing.
    fn write(&mut self, body: &[u8], over: Option<&str>) -> Result<Written, Problem>;
}

/// Have `shelf` and `mine` say the same. `now` is this computer's clock, in milliseconds.
pub(crate) fn bring_together(shelf: &mut dyn Shelf, mine: &OwnRecord, now: u64) -> (Option<OwnRecord>, Problem) {
    for _ in 0..TRIES {
        let found = match shelf.read() {
            Ok(found) => found,
            Err(problem) => return (None, problem),
        };
        let theirs = match found.as_ref().map(|found| OwnRecord::from_file(&found.body)) {
            Some(Ok(theirs)) => Some(theirs),
            Some(Err(_)) => return (None, Problem::Unreadable),
            None => None,
        };
        // (Where nothing is there, what a newer version wrote on the last server goes along.)
        let both = theirs.as_ref().map_or_else(|| mine.clone(), |theirs| mine.merge(theirs)).pruned(now);
        if !both.fits() {
            return (None, Problem::TooLarge);
        }
        if theirs.map_or_else(|| both.is_empty(), |theirs| theirs.pruned(now) == both) {
            return (Some(both), Problem::None);
        }
        let Some(body) = both.to_file().filter(|body| body.len() <= MAX_BYTES) else { return (None, Problem::TooLarge) };
        match shelf.write(&body, found.as_ref().map(|found| found.version.as_str())) {
            Ok(Written::Done) => return (Some(both), Problem::None),
            Ok(Written::Changed) => {}
            // (What was read is good all the same.)
            Err(problem) => return (Some(both), problem),
        }
    }
    (None, Problem::NotNow)
}

/// Keep the record `ask` has in step with the one on the account's server: the job a host runs on a
/// thread of its own.
pub fn keep(ask: &OwnRecordAsk, passwords: Passwords<'_>) -> OwnRecordDone {
    keep_through(ask, passwords, &Wire::new(&ask.trusted))
}

fn keep_through(ask: &OwnRecordAsk, passwords: Passwords<'_>, x: &dyn HttpExchange) -> OwnRecordDone {
    let mut shelf = match FileShelf::find(SETTINGS, ask, passwords, x) {
        Ok(shelf) => shelf,
        Err(done) => return done,
    };
    let (record, problem) = bring_together(&mut shelf, &ask.record, ask.now);
    // (Only what kind of trouble: nothing of the server, the account or a word.)
    log::info!("the owner's lists on the server: {problem:?}");
    OwnRecordDone { record, problem, wait: shelf.wait() }
}

#[cfg(test)]
#[path = "own_record_tests.rs"]
mod tests;
