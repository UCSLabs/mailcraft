// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The standard folders of other people's mailboxes (#1660): a mailbox shared with an account
//! over IMAP is shown as ordinary folders of that account ([`crate::Folder::theirs`]), and its
//! own Sent Items is where the copy of what is sent as its address goes, and its own Deleted
//! Items where what is deleted in it goes.
//!
//! Whose a folder is comes from the server's NAMESPACE answer (RFC 2342) alone, worked out where
//! the list is read ([`SharedPlace`]), never from how a folder is called here.

use serde::{Deserialize, Serialize};

use crate::mailbox::MAX_DEPTH;
use crate::{Folder, FolderKind, Id, Mailbox, Message, ModelError, Queued};

/// Why mail of a mailbox shared with the account isn't deleted: it would go into the owner's own
/// Deleted Items, where the others who share the mailbox never find it, or be gone for good.
pub const NO_SHARED_DELETED_ITEMS: &str = "this shared mailbox has no Deleted Items folder you can open, so its mail stays where it is";

/// Why mail isn't deleted from another person's folder that nothing says whose it is: a mailbox
/// file from an earlier version doesn't (the server's next list does), nor may the server.
pub const WHOSE_FOLDER_UNKNOWN: &str = "MailCraft can't tell whose shared mailbox this mail is in, so it stays where it is";

/// Where a folder that isn't the account's own belongs, as the server's last list said.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SharedPlace {
    /// Whose mailbox it is in, as the server spells it (an address, on a server that names
    /// mailboxes by address): the level below the namespace of other users. Empty for a folder
    /// everyone shares: for one that is somebody's, whose can't be told, there is no place at all.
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

impl Folder {
    /// Whether there is an owner who isn't said: a file from an earlier version doesn't, nor may
    /// the server, but one that names mailboxes by address shows by the path that there is one.
    fn owner_unsaid(&self) -> bool {
        self.shared_place.is_none() && self.theirs == Some(true) && self.kind == FolderKind::Custom && self.remote.contains('@')
    }

    /// Whether what is deleted goes into it: Deleted Items, or a shared mailbox's.
    pub fn is_bin(&self) -> bool {
        self.kind == FolderKind::Deleted || (self.owner().is_some() && self.shared_place.as_ref().is_some_and(|p| p.job == FolderKind::Deleted))
    }
}

impl Mailbox {
    /// The Deleted Items that what is deleted in the folder `folder` of `account` goes into: the
    /// account's own, or, from a mailbox shared with it, that mailbox's (#1660). `None` when the
    /// account has none. An error when it is another person's and can't be told or isn't here:
    /// what is deleted there never goes into the owner's own instead, nor for good.
    pub fn bin_for(&self, account: Id, folder: Id) -> Result<Option<Id>, ModelError> {
        if let Some(f) = self.folder(folder) {
            if let Some(owner) = f.owner() {
                let bin = self.shared_folder(f.account, owner, FolderKind::Deleted);
                return bin.map(Some).ok_or_else(|| ModelError::Invalid(NO_SHARED_DELETED_ITEMS.into()));
            }
            if f.owner_unsaid() {
                return Err(ModelError::Invalid(WHOSE_FOLDER_UNKNOWN.into()));
            }
        }
        Ok(self.folder_of_kind(account, FolderKind::Deleted))
    }

    /// Whether deleting the message removes it for good: it is in the Deleted Items it would go
    /// into, or under them, or its account has none. Not one that isn't deleted at all
    /// ([`Mailbox::bin_for`]).
    pub fn goes_for_good(&self, m: &Message) -> bool {
        self.bin_for(m.account, m.folder).is_ok_and(|bin| bin.is_none_or(|bin| self.lies_in(m.folder, bin)))
    }

    /// Whether `folder` is `root` or lies under it: looked for up from the folder, so that asking
    /// it of many messages doesn't walk every folder under `root` for each.
    pub(crate) fn lies_in(&self, folder: Id, root: Id) -> bool {
        let mut at = Some(folder);
        for _ in 0..=MAX_DEPTH {
            let Some(f) = at.and_then(|id| self.folder(id)) else { return false };
            if f.id == root {
                return true;
            }
            at = f.parent;
        }
        false
    }

    /// Where the message goes when the owner, or a rule, moves it into `folder`: there, but into
    /// the shared mailbox's own Deleted Items when it is mail of one, put into the account's. That
    /// is deleting it.
    pub(crate) fn moved_into(&self, id: Id, folder: Id) -> Result<Id, ModelError> {
        let deleting = self.folder(folder).filter(|f| f.kind == FolderKind::Deleted);
        let Some((m, _)) = self.message(id).zip(deleting).filter(|(m, f)| m.account == f.account) else { return Ok(folder) };
        let Some(bin) = self.bin_for(m.account, m.folder)?.filter(|bin| *bin != folder) else { return Ok(folder) };
        Ok(if self.lies_in(m.folder, bin) { m.folder } else { bin })
    }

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
    /// own Sent Items, or that of the shared mailbox it was sent as: the folder that was that when
    /// it went, whatever it is for now, while it is there and in that mailbox (an earlier run may
    /// have put the copy there), else the one that is now. (By the address it is from alone: that
    /// it could be sent as that address was settled when it went.)
    pub fn sent_copy_folder(&self, m: &Message, marker: &str) -> Option<Id> {
        if crate::sync::is_shared_sent_copy(marker) {
            let was = crate::sync::shared_copy_folder(marker).and_then(|f| self.folder(f)).filter(|f| f.account == m.account);
            let was = was.filter(|f| f.shared_place.as_ref().is_some_and(|p| f.is_theirs_for(&m.from.email, p.job)));
            was.map(|f| f.id).or_else(|| self.shared_folder(m.account, &m.from.email, FolderKind::Sent))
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
