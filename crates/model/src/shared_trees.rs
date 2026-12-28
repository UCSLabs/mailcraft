// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The mailboxes shared with an IMAP account as a person sees them (#1496): each on its own, with
//! a name, its Inbox and its other standard folders first. To the server, and in the mailbox file,
//! they are folders under one of the account's own, such as `Shared Folders/team@example.org`:
//! nothing of that is changed here, only read.
//!
//! Whose a folder is comes from the server alone ([`crate::SharedPlace`]). A folder everyone
//! shares, which has no owner, is in none of them.

use std::collections::{HashMap, HashSet};

use crate::mailbox::MAX_DEPTH;
use crate::{Folder, FolderKind, Id, Mailbox, sort_as_listed};

/// The longest name of a shared mailbox, and domain, that is shown, in characters.
const MAX_SHOWN: usize = 120;

/// A mailbox shared with an account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedTree {
    /// Its folder on the server, or the first of them where the server gives no one level for it:
    /// what the mailbox is known by here.
    pub id: Id,
    /// The account it is opened through.
    pub account: Id,
    /// Whose it is, as the server spells it: an address, on a server that names mailboxes so.
    pub owner: String,
    /// Its folders at the top, in the order they are shown: Inbox, Drafts, Sent Items, Deleted
    /// Items, Junk Email and Outbox, then the others as [`sort_as_listed`] has them.
    pub first: Vec<Id>,
}

impl SharedTree {
    /// The name it is shown by, and the domain it is at: `Team` and `example.org`.
    pub fn name(&self) -> (String, String) {
        shared_name(&self.owner)
    }
}

/// The mailboxes shared with the accounts of a mailbox, and which folder is in which.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SharedTrees {
    /// In the order they are shown in, those of one account by their folders' places there.
    pub mailboxes: Vec<SharedTree>,
    of: HashMap<Id, usize>,
    /// The levels that are the mailboxes themselves: what lies in one is at the mailbox's top.
    tops: HashSet<Id>,
    /// The levels above them that hold nothing else.
    above: HashSet<Id>,
    /// The folders that stay before the others in their mailbox.
    leading: HashSet<Id>,
}

impl SharedTrees {
    /// Which of [`SharedTrees::mailboxes`] `folder` is in, by its number there.
    pub fn index_of(&self, folder: Id) -> Option<usize> {
        self.of.get(&folder).copied()
    }

    /// The mailbox `folder` is in.
    pub fn of(&self, folder: Id) -> Option<&SharedTree> {
        self.mailboxes.get(self.index_of(folder)?)
    }

    /// The mailboxes shared with `account`, each with its number.
    pub fn with(&self, account: Id) -> impl Iterator<Item = (usize, &SharedTree)> {
        self.mailboxes.iter().enumerate().filter(move |(_, m)| m.account == account)
    }

    /// Whether `folder` isn't shown among the account's own: it is in a shared mailbox, or a level
    /// that holds nothing but them.
    pub fn is_apart(&self, folder: Id) -> bool {
        self.of.contains_key(&folder) || self.above.contains(&folder)
    }

    /// Whether `below`, a folder under `folder`, is listed under it: both are in one shared mailbox,
    /// or both are the account's own.
    pub fn same_mailbox(&self, folder: Id, below: Id) -> bool {
        self.index_of(folder) == self.index_of(below) && !self.above.contains(&below)
    }

    /// Whether `folder` is the level of a shared mailbox itself, whose folders are shown beside it
    /// rather than under it.
    pub fn is_top(&self, folder: Id) -> bool {
        self.tops.contains(&folder)
    }

    /// Whether `folder` keeps its place before the others of its mailbox, as Inbox does.
    pub fn leads(&self, folder: Id) -> bool {
        self.leading.contains(&folder)
    }
}

/// The name a mailbox of `owner` is shown by, and its domain (empty for an owner that isn't an
/// address): the part before the `@` with a capital first letter, both cleaned as any name is.
pub fn shared_name(owner: &str) -> (String, String) {
    let owner = mailcraft_names::shown(owner, 2 * MAX_SHOWN);
    let (local, domain) = match owner.rsplit_once('@') {
        Some((local, domain)) if !local.trim().is_empty() => (local, domain),
        _ => (owner.as_str(), ""),
    };
    let mut letters = local.trim().chars();
    let name: String = letters.next().into_iter().flat_map(char::to_uppercase).chain(letters).collect();
    (mailcraft_names::shown(&name, MAX_SHOWN), mailcraft_names::shown(domain, MAX_SHOWN))
}

/// Whether the last level of `path` is `level`, whatever the server parts levels with.
fn ends_in(path: &str, level: &str) -> bool {
    !level.is_empty() && path.strip_suffix(level).is_some_and(|above| above.chars().next_back().is_none_or(|c| !c.is_alphanumeric()))
}

impl Folder {
    /// Whether it is the Inbox of a mailbox shared with its account: the folder called INBOX
    /// (whatever the letter case, RFC 3501) right in that mailbox.
    pub fn is_shared_inbox(&self) -> bool {
        const INBOX: &str = "INBOX";
        let Some(owner) = self.owner().filter(|_| self.kind == FolderKind::Custom && self.name.trim().eq_ignore_ascii_case(INBOX)) else {
            return false;
        };
        let path = self.remote.trim_end();
        let Some((above, _)) =
            path.len().checked_sub(INBOX.len()).and_then(|at| path.split_at_checked(at)).filter(|(_, l)| l.eq_ignore_ascii_case(INBOX))
        else {
            return false;
        };
        let mut above = above.chars();
        above.next_back().is_some_and(|c| !c.is_alphanumeric()) && ends_in(above.as_str(), owner)
    }

    /// Whether it is the level of a shared mailbox itself (`Shared Folders/team@example.org`).
    pub fn is_shared_level(&self) -> bool {
        self.owner().is_some_and(|owner| ends_in(self.remote.trim_end(), owner))
    }

    /// Where it comes among the first folders of the shared mailbox it is in; 0 for that mailbox's
    /// own level, and past the last for a folder that doesn't lead.
    fn shared_rank(&self, top: bool) -> usize {
        const LAST: usize = 7;
        if top {
            return 0;
        }
        if self.is_shared_inbox() {
            return 1;
        }
        match self.shared_place.as_ref().map(|p| p.job) {
            Some(FolderKind::Drafts) => 2,
            Some(FolderKind::Sent) => 3,
            Some(FolderKind::Deleted) => 4,
            Some(FolderKind::Junk) => 5,
            // (No server flags an Outbox, RFC 6154.)
            _ if self.name.trim().eq_ignore_ascii_case(FolderKind::Outbox.default_name()) => 6,
            _ => LAST,
        }
    }
}

impl Mailbox {
    /// The mailboxes shared with the IMAP accounts here, each with the folders in it: those the
    /// server says are its owner's, and what was made under them since.
    pub fn shared_trees(&self) -> SharedTrees {
        let mut out = SharedTrees::default();
        if self.folders.iter().all(|f| f.owner().is_none()) {
            return out;
        }
        let by_id: HashMap<Id, &Folder> = self.folders.iter().map(|f| (f.id, f)).collect();
        let above = |f: &Folder| f.parent.and_then(|p| by_id.get(&p).copied()).filter(|p| p.account == f.account);
        // Each folder with whose it is: its own owner, or that of the nearest folder above it.
        let mut numbers: HashMap<(Id, String), usize> = HashMap::new();
        for f in &self.folders {
            let mut at = Some(f);
            for _ in 0..=MAX_DEPTH {
                let Some(here) = at else { break };
                if let Some(owner) = here.owner() {
                    let next = numbers.len();
                    out.of.insert(f.id, *numbers.entry((f.account, owner.to_lowercase())).or_insert(next));
                    break;
                }
                at = above(here);
            }
        }
        // The highest folders of each, by their places.
        let mut highest: Vec<&Folder> =
            self.folders.iter().filter(|f| out.of.contains_key(&f.id) && above(f).is_none_or(|p| out.of.get(&p.id) != out.of.get(&f.id))).collect();
        sort_as_listed(&mut highest, false);
        out.tops = highest.iter().filter(|f| f.is_shared_level()).map(|f| f.id).collect();
        let mut children: HashMap<Id, Vec<&Folder>> = HashMap::new();
        for f in &self.folders {
            if let Some(top) = above(f).filter(|p| out.tops.contains(&p.id)) {
                children.entry(top.id).or_default().push(f);
            }
        }
        let mut mailboxes: Vec<Option<SharedTree>> = vec![None; numbers.len()];
        let mut order: Vec<usize> = Vec::new();
        let mut first: Vec<Vec<&Folder>> = vec![Vec::new(); numbers.len()];
        for f in &highest {
            let Some(n) = out.of.get(&f.id).copied() else { continue };
            let top = out.tops.contains(&f.id);
            let (Some(slot), Some(rows)) = (mailboxes.get_mut(n), first.get_mut(n)) else { continue };
            match slot {
                Some(m) if top && !out.tops.contains(&m.id) => m.id = f.id,
                Some(_) => {}
                None => {
                    let owner = f.owner().unwrap_or_default().to_string();
                    *slot = Some(SharedTree { id: f.id, account: f.account, owner, first: Vec::new() });
                    order.push(n);
                }
            }
            // (One that can hold mail itself, as some servers have the Inbox, is a row of its own.)
            if !top || !f.holds_only {
                rows.push(f);
            }
            if top {
                rows.extend(children.remove(&f.id).unwrap_or_default().into_iter().filter(|c| out.of.get(&c.id) == Some(&n)));
            }
        }
        for (slot, rows) in mailboxes.iter_mut().zip(&mut first) {
            let Some(m) = slot else { continue };
            sort_as_listed(rows, false);
            rows.sort_by_key(|f| f.shared_rank(out.tops.contains(&f.id)));
            out.leading.extend(rows.iter().filter(|f| f.shared_rank(out.tops.contains(&f.id)) < 7).map(|f| f.id));
            m.first = rows.iter().map(|f| f.id).collect();
        }
        // In the order they are shown in, and each folder by its mailbox's number there.
        let numbered: HashMap<usize, usize> = order.iter().enumerate().map(|(at, n)| (*n, at)).collect();
        out.of = out.of.iter().filter_map(|(f, n)| Some((*f, *numbered.get(n)?))).collect();
        out.mailboxes = order.into_iter().filter_map(|n| mailboxes.get_mut(n).and_then(Option::take)).collect();
        // The levels above them: not those that hold anything else.
        let up = |f: &Folder| {
            let mut found = Vec::new();
            let mut at = above(f);
            while let Some(p) = at.filter(|_| found.len() <= MAX_DEPTH) {
                found.push(p);
                at = above(p);
            }
            found
        };
        for f in &highest {
            let levels = up(f).into_iter().filter(|p| p.holds_only && p.kind == FolderKind::Custom && !out.of.contains_key(&p.id));
            out.above.extend(levels.map(|p| p.id));
        }
        let stays: Vec<Id> = self
            .folders
            .iter()
            .filter(|f| !out.of.contains_key(&f.id) && !out.above.contains(&f.id))
            .flat_map(|f| up(f).into_iter().map(|p| p.id))
            .collect();
        for id in stays {
            out.above.remove(&id);
        }
        out
    }

    /// What the shared mailbox `folder` is in is called where its folders are listed away from it:
    /// its name, or its whole address where another one here has that name. `None` for a folder of
    /// the account's own, and one everyone shares.
    pub fn shared_mailbox_label(&self, folder: &Folder) -> Option<String> {
        let owner = folder.owner()?;
        let (name, _) = shared_name(owner);
        let twin =
            self.folders.iter().filter_map(Folder::owner).any(|o| !o.eq_ignore_ascii_case(owner) && shared_name(o).0.eq_ignore_ascii_case(&name));
        Some(if twin { mailcraft_names::shown(owner, 2 * MAX_SHOWN) } else { name })
    }
}

#[cfg(test)]
#[path = "shared_trees_tests.rs"]
mod shared_trees_tests;
