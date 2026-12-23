// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The standard folders of other people's mailboxes (#1660): a mailbox shared with an account
//! over IMAP is shown as ordinary folders of that account ([`crate::Folder::theirs`]), and its
//! own Sent Items is where the copy of what is sent as its address goes.
//!
//! Whose a folder is comes from the server's NAMESPACE answer (RFC 2342) alone, worked out where
//! the list is read ([`SharedPlace`]), never from how a folder is called here.

use serde::{Deserialize, Serialize};

use crate::{Folder, FolderKind, Id, Mailbox, Message, Queued};

/// Where a folder that isn't the account's own belongs, as the server's last list said.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SharedPlace {
    /// Whose mailbox it is in, as the server spells it (an address, on a server that names
    /// mailboxes by address): the level below the namespace of other users. Empty for a folder
    /// everyone shares, and where the server doesn't say.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub owner: String,
    /// What it is for in that mailbox: the one the server flags for it (RFC 6154), or else the
    /// first with a well-known name. [`FolderKind::Custom`] for any other.
    #[serde(skip_serializing_if = "is_custom")]
    pub job: FolderKind,
}

fn is_custom(kind: &FolderKind) -> bool {
    *kind == FolderKind::Custom
}

impl Folder {
    /// Whose mailbox the folder is in, when it is another person's.
    pub fn owner(&self) -> Option<&str> {
        self.shared_place.as_ref().map(|p| p.owner.trim()).filter(|owner| !owner.is_empty())
    }

    /// Whether it is the folder for `job` of the mailbox of `owner`: matched whole, whatever the
    /// letter case, and one the server still has.
    fn is_theirs_for(&self, owner: &str, job: FolderKind) -> bool {
        self.kind == FolderKind::Custom
            && !self.holds_only
            && !self.unlisted
            && !self.remote.is_empty()
            && self.shared_place.as_ref().is_some_and(|p| p.job == job)
            && self.owner().is_some_and(|o| o.eq_ignore_ascii_case(owner.trim()))
    }
}

impl Mailbox {
    /// The folder for `job` in the mailbox of `owner` that is shared with `account`, when the
    /// account has it in its list.
    pub fn shared_folder(&self, account: Id, owner: &str, job: FolderKind) -> Option<Id> {
        if owner.trim().is_empty() || job == FolderKind::Custom {
            return None;
        }
        self.folders.iter().find(|f| f.account == account && f.is_theirs_for(owner, job)).map(|f| f.id)
    }

    /// Where the copy of `m`, sent from its account, goes when that isn't the account's own Sent
    /// Items: the Sent Items of the mailbox of the address it is from, one the owner may send as
    /// (never an alias, which is the owner's own).
    pub fn shared_sent_items(&self, m: &Message) -> Option<Id> {
        let sender = self.account(m.account)?.sender_address(&m.from.email).filter(|s| !s.kind.is_alias())?;
        self.shared_folder(m.account, &sender.email, FolderKind::Sent)
    }

    /// Whether mail its account sends is filed in the folder: Sent Items, or that of a mailbox
    /// whose address the account may send as.
    pub fn files_sent_mail(&self, folder: &Folder) -> bool {
        folder.kind == FolderKind::Sent
            || (folder.shared_place.as_ref().is_some_and(|p| p.job == FolderKind::Sent)
                && folder.owner().is_some_and(|o| self.account(folder.account).and_then(|a| a.sender_address(o)).is_some_and(|s| !s.kind.is_alias())))
    }

    /// The marker the copy of the sent message `m` carries while it waits to go up, or was given
    /// up on ([`Message::placed`]).
    fn sent_copy_of<'a>(&'a self, m: &'a Message) -> Option<&'a str> {
        let waits = self.queued.iter().find_map(|q| match q {
            Queued::PlaceMessage { account, message, marker, .. } if *account == m.account && *message == m.id => Some(marker.as_str()),
            _ => None,
        });
        waits.or(Some(m.placed.as_str())).filter(|marker| crate::sync::is_sent_copy(marker))
    }

    /// The folder the copy of the sent message `m` that carries `marker` goes into: the account's
    /// own Sent Items, or that of the shared mailbox it was sent as. (By the address it is from
    /// alone: that it could be sent as that address was settled when it went.)
    pub fn sent_copy_folder(&self, m: &Message, marker: &str) -> Option<Id> {
        if crate::sync::is_shared_sent_copy(marker) {
            self.shared_folder(m.account, &m.from.email, FolderKind::Sent)
        } else {
            self.folder_of_kind(m.account, FolderKind::Sent)
        }
    }

    /// The server's path of the folder the copy of the sent message `m` goes into, while one
    /// waits to go up or was given up on.
    pub(crate) fn sent_copy_remote(&self, m: &Message) -> Option<String> {
        let marker = self.sent_copy_of(m)?;
        self.sent_copy_folder(m, marker).and_then(|f| self.folder(f)).map(|f| f.remote.clone()).filter(|r| !r.is_empty())
    }
}

#[cfg(test)]
#[path = "shared_folders_tests.rs"]
mod shared_folders_tests;
