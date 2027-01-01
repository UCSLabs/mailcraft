// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What the session remembers for the parts of the engine above it: plain data. What is done with it
//! is in the file of what it is about, which names the type as its own (`cmd::followup::FollowUpPlan`).

use std::collections::HashSet;

use mailcraft_model::Id;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod import_mbox;
pub(crate) mod import_pst;
pub(crate) mod import_tree;
pub(crate) mod mail;
pub(crate) mod pim;
pub(crate) mod servers;

/// What of a folder's content the owner's yes reaches, when something came into it since the
/// question was asked ([`crate::Session::only_shown`]): the messages and the folders shown that are still
/// there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Only {
    pub messages: HashSet<Id>,
    pub folders: HashSet<Id>,
}
