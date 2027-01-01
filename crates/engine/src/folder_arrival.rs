// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Why a folder with no mail here has none: it is being downloaded, waits for its turn in the
//! run, hasn't been downloaded yet, was refused by the server, or is really empty.
//!
//! Told by what the pieces of a run say anyway (how many messages the server counts in a folder,
//! which folder the run is at, a folder the server wouldn't open); nothing is asked of a server for
//! it. Kept in the session, in memory only: what a server said of a folder is asked again by the
//! next run.

use std::collections::HashMap;

use mailcraft_model::sync::{EwsMailResult, GraphFolder, GraphProgress, MAX_LISTED_FOLDERS, SyncPhase, SyncResult};
use mailcraft_model::{AccountKind, Folder, FolderKind, Id};

use crate::Session;
use crate::cmd::sync_progress::{AccountRun, RunState, shown};

/// Why a folder shows no mail ([`Session::folder_arrival`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderArrival {
    /// Nothing is on its way: the folder has mail here, or is empty (on this computer only, or
    /// on the server too).
    Settled,
    /// The run is at it: `done` of `total` messages came (0 of 0 when the run doesn't say).
    Receiving { done: u32, total: u32, on_server: u32 },
    /// A run is under way that hasn't come to it.
    Waiting { on_server: u32 },
    /// It hasn't been downloaded, and no run that would is under way.
    NotYet { on_server: u32 },
    /// The server wouldn't open it, for want of the right to read it or for another reason.
    Refused { no_right: bool },
}

/// What a server said of one folder since the program was started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Heard {
    /// How many messages it has, as the server last counted.
    count: Option<u32>,
    /// The run under way is still to read it, whether or not it was read before.
    due: bool,
    /// It was read to its end since the program was started.
    read: bool,
    /// The server wouldn't open it the last time it was asked: whether for want of a right.
    refused: Option<bool>,
}

/// What the servers said of their folders since the program was started, each by its path (IMAP)
/// or its server id. In memory only.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FolderNews {
    heard: HashMap<Id, HashMap<String, Heard>>,
    /// The folder the run of an account is at, when it says so by path or id.
    at: HashMap<Id, String>,
}

/// The ids of those of `folders` whose server gave a count of 0, not none: asked of a listing as it
/// came, for one held to its sizes no longer tells the two apart. Of a folder listed more than once
/// the last count goes, as it does for the folder itself.
pub(crate) fn said_empty<'a>(folders: impl IntoIterator<Item = &'a GraphFolder>) -> Vec<String> {
    let last: HashMap<&str, bool> = folders.into_iter().filter(|f| f.counted || f.total > 0).map(|f| (f.id.as_str(), f.total == 0)).collect();
    last.into_iter().filter(|(_, none)| *none).map(|(id, _)| id.to_owned()).collect()
}

impl FolderNews {
    /// What is known of the folder `key` of `account`, to be changed; `None` once more folders
    /// are known of than a server may list (or for a folder without a name).
    fn of(&mut self, account: Id, key: &str) -> Option<&mut Heard> {
        let folders = self.heard.entry(account).or_default();
        if key.is_empty() || (folders.len() >= MAX_LISTED_FOLDERS && !folders.contains_key(key)) {
            return None;
        }
        Some(folders.entry(key.to_owned()).or_default())
    }

    fn at(&mut self, account: Id, key: &str, last: bool) {
        if last {
            self.at.remove(&account);
        } else if !key.is_empty() {
            self.at.insert(account, key.to_owned());
        }
    }

    /// A piece of an IMAP run.
    pub(crate) fn take_imap(&mut self, result: &SyncResult) {
        let account = result.account;
        for (remote, count) in &result.counted {
            if let Some(heard) = self.of(account, remote) {
                (heard.count, heard.due) = (Some(*count), *count > 0);
                // (The folder the run is at, counted, is one the server just opened.)
                if *remote == result.at {
                    heard.refused = None;
                }
            }
        }
        for delta in &result.folders {
            if let Some(heard) = self.of(account, &delta.remote) {
                heard.refused = None;
                heard.due &= !delta.complete;
            }
        }
        for one in &result.unopened {
            if let Some(heard) = self.of(account, &one.remote) {
                (heard.refused, heard.due) = (Some(one.no_right), false);
            }
        }
        self.at(account, &result.at, !result.partial);
    }

    /// A piece of an Exchange server's run, but for its pages ([`FolderNews::read`]): only one that
    /// is taken in was read.
    pub(crate) fn take_ews(&mut self, result: &EwsMailResult) {
        let account = result.account;
        self.listed(account, result.folders.iter().flat_map(|f| &f.changed));
        for (ids, no_right) in [(&result.denied, true), (&result.unopened, false)] {
            for id in ids {
                if let Some(heard) = self.of(account, id) {
                    heard.refused = Some(no_right);
                }
            }
        }
        self.progress(account, result.progress.as_ref(), !result.partial);
    }

    /// The folders a server listed by id, with how many messages it counts in each.
    pub(crate) fn listed<'a>(&mut self, account: Id, folders: impl IntoIterator<Item = &'a GraphFolder>) {
        // (A count of 0 may only be one the server didn't give.)
        for folder in folders.into_iter().filter(|f| f.counted || f.total > 0) {
            if let Some(heard) = self.of(account, &folder.id) {
                // (More than there was when it was read, or counted last: that is still to come.)
                heard.due = folder.total > 0 && (heard.due || heard.count.map_or(heard.read, |before| folder.total > before));
                heard.count = Some(folder.total);
            }
        }
    }

    /// The folders, by server id, that a server said have no message at all ([`said_empty`]).
    pub(crate) fn emptied(&mut self, account: Id, folders: &[String]) {
        for folder in folders {
            if let Some(heard) = self.of(account, folder) {
                (heard.count, heard.due) = (Some(0), false);
            }
        }
    }

    /// The folders, by server id, that pages of mail came of, and whether each was the last.
    pub(crate) fn read<'a>(&mut self, account: Id, pages: impl IntoIterator<Item = (&'a str, bool)>) {
        for (folder, last) in pages {
            if let Some(heard) = self.of(account, folder) {
                heard.refused = None;
                heard.read |= last;
                heard.due &= !last;
            }
        }
    }

    /// The changes of every folder of `account` were read to their end, for a server that gives them
    /// together.
    pub(crate) fn read_changes(&mut self, account: Id) {
        for heard in self.heard.get_mut(&account).into_iter().flat_map(HashMap::values_mut) {
            heard.due = false;
        }
    }

    /// Where a run that names its folders by server id is.
    pub(crate) fn progress(&mut self, account: Id, progress: Option<&GraphProgress>, last: bool) {
        self.at(account, progress.map_or("", |p| p.folder.as_str()), last);
    }
}

/// Whether the folder was read whole once, as the mailbox file has it.
fn read_before(folder: &Folder, kind: AccountKind) -> bool {
    match kind {
        AccountKind::Imap => folder.read_whole(),
        AccountKind::Microsoft | AccountKind::Exchange => folder.server.as_ref().is_some_and(|s| s.caught_up || s.round_ended),
        // (Nothing in the file says so of the others: what this session heard does.)
        _ => false,
    }
}

/// Whether the run of the folder's account is at the folder.
fn is_at(run: &AccountRun, at: Option<&String>, folder: &Folder, key: &str) -> bool {
    match at {
        Some(at) => at == key,
        // A host that names the folder for a person only.
        None if run.phase == Some(SyncPhase::Inbox) && run.folder.is_empty() => folder.kind == FolderKind::Inbox,
        None if run.folder.is_empty() => false,
        None => run.folder == shown(&folder.name) || run.folder == shown(key) || (key == "INBOX" && run.folder == "Inbox"),
    }
}

impl Session {
    /// Why `folder` shows no mail: what a list with nothing in it says. By what the runs since
    /// the program was started brought; no server is asked.
    pub fn folder_arrival(&mut self, folder: Id) -> FolderArrival {
        let settled = FolderArrival::Settled;
        let has_mail = self.folder_counts().total(folder) > 0;
        let Some(f) = self.mailbox.folder(folder) else { return settled };
        let Some(kind) = self.mailbox.account(f.account).map(|a| a.kind) else { return settled };
        let key = match kind {
            AccountKind::Imap => f.remote.as_str(),
            kind if kind.has_server() => f.server.as_ref().map_or("", |s| s.id.as_str()),
            _ => "",
        };
        // (A folder that only holds others has no mail to read, and one the server no longer lists
        // isn't read.)
        if key.is_empty() || f.holds_only || f.unlisted || has_mail {
            return settled;
        }
        let heard = self.folder_news.heard.get(&f.account).and_then(|folders| folders.get(key)).copied().unwrap_or_default();
        if let Some(no_right) = heard.refused {
            return FolderArrival::Refused { no_right };
        }
        let on_server = heard.count.unwrap_or(0);
        let run = self.sync_progress.accounts.iter().find(|r| r.account == f.account);
        let reading = |r: &&AccountRun| r.state == RunState::Running && matches!(r.phase, Some(SyncPhase::NewMail | SyncPhase::Inbox));
        let known = heard.read || read_before(f, kind);
        // (More than when it was last read whole, in whichever session: a run reads it again.)
        let before = f.server.as_ref().and_then(|s| s.counts).map(|c| c.total);
        let due = heard.due || before.is_some_and(|before| on_server > before);
        if (!known || due)
            && let Some(run) = run.filter(reading).filter(|r| is_at(r, self.folder_news.at.get(&f.account), f, key))
        {
            return FolderArrival::Receiving { done: run.done, total: run.total, on_server };
        }
        // The server says it has none, or it was read to its end and nothing more is to come.
        if !due && (known || heard.count == Some(0)) {
            return settled;
        }
        // (After its mail, a run may go on with the calendar and contacts.)
        let to_come = |r: &AccountRun| match r.state {
            RunState::Waiting => true,
            RunState::Running => !matches!(r.phase, Some(SyncPhase::CalendarAndContacts | SyncPhase::Renaming)),
            _ => false,
        };
        // Whether it was read in an earlier session isn't kept for these: only what the server
        // counted in this one tells an empty folder from one that isn't here.
        if matches!(kind, AccountKind::Jmap | AccountKind::Zimbra) && on_server == 0 {
            return settled;
        }
        if run.is_some_and(to_come) { FolderArrival::Waiting { on_server } } else { FolderArrival::NotYet { on_server } }
    }
}
