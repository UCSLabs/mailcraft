// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The mailbox on disk ([`mailcraft_store::store`], all of it under the same names), and what a session
//! adds to its opening: what came with a file this installation didn't write last is held
//! ([`crate::cmd::from_file`]).

use std::path::Path;

pub use mailcraft_store::store::*;

use crate::cmd::from_file::{self, Came, Known};
use crate::io::OpenProgress;

/// Holding what came with a mailbox file ([`from_file::hold`]).
pub trait Hold {
    /// Holds what the file opened at `path` has waiting, unless it is as this installation left it.
    fn hold(&mut self, path: &Path) -> Came;
}

impl Hold for Opened {
    fn hold(&mut self, path: &Path) -> Came {
        if self.word == own::Word::Own {
            return Came::default();
        }
        let known = own::known(path, &self.word, &self.mailbox);
        from_file::hold(&mut self.mailbox, known)
    }
}

/// [`open_for_window`], for the mailbox a window starts with: what a file this installation didn't
/// write last has waiting is held ([`Hold::hold`]) before anything is written; and the file is
/// written at once, so that its owner is asked about it once. `updated`: it is the installation's
/// own, which a version that noted nothing wrote last ([`own::first_start`]).
pub fn open_first(path: &Path, progress: &OpenProgress, updated: bool) -> Result<Opened, String> {
    open_held(path, progress, |opened| {
        // (Also an earlier state of it is, where a note says so.)
        if updated && opened.word == own::Word::Other {
            from_file::hold(&mut opened.mailbox, Known::UPDATED);
        } else {
            opened.hold(path);
        }
    })
}
