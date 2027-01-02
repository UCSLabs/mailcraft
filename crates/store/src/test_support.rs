// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Small limits for tests of how a mailbox file is opened (the `test-support` feature, which only
//! the tests of the store and the engine and the fuzz targets turn on): what a file may cost in memory, and
//! whether a file is read as a stream whatever its size. Set on a thread, for what that thread
//! opens.

use std::cell::Cell;

/// What a test opens mailbox files with on this thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Bytes of parsed values a file may cost (`load_limit`), in place of the machine's share.
    pub element_bytes: u64,
    /// A one-file mailbox is read as a stream however small it is.
    pub stream: bool,
}

thread_local! {
    static SMALL_COPIES: Cell<bool> = const { Cell::new(false) };
    static LIMITS: Cell<Option<Limits>> = const { Cell::new(None) };
}

/// Open mailboxes on this thread with `limits` while `f` runs.
pub fn with_limits<T>(limits: Limits, f: impl FnOnce() -> T) -> T {
    struct Restore(Option<Limits>);
    impl Drop for Restore {
        fn drop(&mut self) {
            LIMITS.with(|l| l.set(self.0));
        }
    }
    let _restore = Restore(LIMITS.with(|l| l.replace(Some(limits))));
    f()
}

/// Write mailboxes as one file on this thread with the small limits this crate's own tests have (16 MB
/// for the file, 4 MB for a message) while `f` runs.
pub fn with_small_copies<T>(f: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            SMALL_COPIES.with(|s| s.set(self.0));
        }
    }
    let _restore = Restore(SMALL_COPIES.with(|s| s.replace(true)));
    f()
}

/// Whether [`with_small_copies`] is on for this thread.
pub(crate) fn small_copies() -> bool {
    SMALL_COPIES.with(Cell::get)
}

/// The limits a test set on this thread.
pub(crate) fn limits() -> Option<Limits> {
    LIMITS.with(Cell::get)
}
