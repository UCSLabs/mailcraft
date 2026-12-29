// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What was changed here of a message of an Exchange server account that another program moved
//! meanwhile (#3544).
//!
//! Exchange gives a moved message an id of its own in its new folder. A change of its marks (read,
//! flag, categories, importance) is asked for under the id it had, and the server has no such item.
//! Whether it was moved or deleted, only the read of the folders tells, which may be a later run's
//! (one that only goes up reads nothing). Until then the message stays here as it was changed, and
//! the change waits. Once the folders were read, it goes onto the one message that came meanwhile
//! with the same `Message-ID`, and from there to the server with the next run. When none came, what
//! couldn't be changed is said, as it is at once for the accounts whose ids stay.

use std::collections::{BTreeSet, HashMap, HashSet};

use mailcraft_model::sync::{MAX_MESSAGE_CHANGES, MessageChange, MessageChangeDone, MessageOutcome, merge_categories};
use mailcraft_model::{FlagStatus, FolderKind, Id, Mailbox, Message};

use super::graph_up::{self, Refusals};
use crate::Session;

/// How many runs that couldn't read everything a change waits for, at most: a folder that can never
/// be read would leave it unsaid for good.
const MOST_IN_PART: u8 = 3;

/// What an account's runs have met since its folders were last read to the end.
#[derive(Debug, Default)]
pub(crate) struct Moved {
    /// The changes of messages the server no longer had under their id.
    waiting: Vec<Waiting>,
    /// The messages its server listed that weren't here, each with the run it came in.
    came: Vec<(Id, u32)>,
    /// How many runs have ended since.
    runs: u32,
}

#[derive(Debug)]
struct Waiting {
    change: MessageChange,
    message_id: String,
    /// For the line that says the change couldn't be made, should the message be gone here by then.
    subject: String,
    /// The runs since that couldn't read everything.
    in_part: u8,
}

/// How far a run that is over read its account's folders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Read {
    /// None of them or a few, as it was to, or until it was stopped or the connection was lost.
    Few,
    /// All but what couldn't be read.
    InPart,
    /// Those that a run of an online archive reads.
    Archive,
    /// Every one to its end: what is marked gone is about to be let go of.
    Every,
}

/// Keeps the change of `done` for the read of the folders, when its message may only have been
/// moved. Whether it waits.
pub(super) fn wait(s: &mut Session, account: Id, done: &MessageChangeDone) -> bool {
    let (MessageChange::Update { message, id, .. }, MessageOutcome::Gone) = (&done.change, &done.outcome) else { return false };
    let waiting = &mut s.ews_moved.entry(account).or_default().waiting;
    waiting.retain(|w| message_of(&w.change) != Some(*message));
    if waiting.len() >= MAX_MESSAGE_CHANGES {
        return false;
    }
    // (A draft's copy that was sent has its `Message-ID` too, and isn't the draft.)
    let Some(m) = graph_up::mine(&mut s.mailbox, account, *message, id).filter(|m| !m.draft && !m.message_id.is_empty()) else { return false };
    waiting.push(Waiting { change: done.change.clone(), message_id: m.message_id.clone(), subject: m.subject.clone(), in_part: 0 });
    if let Some(server) = m.server.as_mut() {
        server.gone = true;
    }
    true
}

/// Notes the messages a page of `account` brought that weren't here.
pub(super) fn note_came(s: &mut Session, account: Id, came: &mut Vec<Id>) {
    if !came.is_empty() {
        let moved = s.ews_moved.entry(account).or_default();
        moved.came.extend(came.drain(..).map(|id| (id, moved.runs)));
    }
}

/// A run of `account` that `read` so much is over: each change that waits goes onto the message that
/// came in place of its own. When none did and the folders were read, it is put back and noted in
/// `refusals`; so is what was changed of a message about to be let go of that the server was never
/// asked (made while the run was under way, or before a restart). How many messages were changed.
pub(super) fn settle(s: &mut Session, account: Id, read: Read, refusals: &mut Refusals) -> usize {
    let Moved { waiting, mut came, runs } = s.ews_moved.remove(&account).unwrap_or_default();
    let mb = &mut s.mailbox;
    let mut keep: Vec<Waiting> = Vec::new();
    let mut changed = 0usize;
    if read == Read::Few {
        keep = waiting;
    } else {
        // What is asked of each message now.
        let mut asked: Vec<Waiting> = Vec::new();
        for w in waiting {
            let here = message_of(&w.change).and_then(|id| mb.message(id)).and_then(|m| Some((m, m.server.as_ref()?)));
            let now = match here {
                // Listed under its id after all: the change goes up again.
                Some((_, server)) if !server.gone => None,
                // Kept on this computer as it is (#451).
                Some((m, _)) if m.returned > 0 && read == Read::Every => None,
                // As it is here by now.
                Some((m, server)) => graph_up::update_of(m, server, 0, 0),
                // Gone here with its folder.
                None => Some(w.change),
            };
            asked.extend(now.map(|change| Waiting { change, in_part: w.in_part.saturating_add(1), ..w }));
        }
        if read == Read::Every {
            let known: HashSet<Id> = asked.iter().filter_map(|w| message_of(&w.change)).collect();
            asked.extend(let_go_of(mb, account).filter(|w| message_of(&w.change).is_none_or(|id| !known.contains(&id))));
        }
        let found = in_their_place(mb, account, &asked, &came);
        for w in asked {
            let carried = found.get(w.message_id.as_str()).and_then(|id| mb.message_mut(*id).ok()).map(|m| put_onto(m, &w.change)).is_some();
            if !carried && read == Read::InPart && w.in_part < MOST_IN_PART {
                keep.push(w);
                continue;
            }
            changed = changed.saturating_add(1);
            let mut unsaid = Refusals::default();
            let told = if carried { &mut unsaid } else { &mut *refusals };
            let done = MessageChangeDone { change: w.change, outcome: MessageOutcome::Gone, there: None };
            if !graph_up::message_done(mb, account, &done, told) {
                told.note(graph_up::kind_of(&done.change), graph_up::Why::Gone, &w.subject, None);
            }
        }
        if read != Read::InPart {
            came.clear();
        } else if !came.is_empty() {
            // Only what may be in place of one that went: that is still shown, and can be changed yet.
            let gone = mb.messages.values().filter(|m| m.account == account && m.server.as_ref().is_some_and(|s| s.gone));
            let went: HashSet<&str> = gone.map(|m| m.message_id.as_str()).chain(keep.iter().map(|w| w.message_id.as_str())).collect();
            came.retain(|(id, _)| mb.message(*id).is_some_and(|m| went.contains(m.message_id.as_str())));
        }
    }
    if !(keep.is_empty() && came.is_empty()) {
        s.ews_moved.insert(account, Moved { waiting: keep, came, runs: runs.saturating_add(1) });
    }
    changed
}

/// A run of `account` ended without its last piece: what comes next comes in another.
pub(crate) fn run_unfinished(s: &mut Session, account: Id) {
    if let Some(moved) = s.ews_moved.get_mut(&account) {
        moved.runs = moved.runs.saturating_add(1);
    }
}

/// The changes of the messages of `account` that the sweep of a whole run takes. (Not of those it
/// keeps: a draft, what is in the Outbox, one put back after a refused copy, #451, and one sent that
/// Sent Items may be yet to list, #1175.)
fn let_go_of(mb: &Mailbox, account: Id) -> impl Iterator<Item = Waiting> + '_ {
    let outbox = mb.folder_of_kind(account, FolderKind::Outbox);
    let goes = move |m: &&Message| {
        m.account == account && !m.draft && Some(m.folder) != outbox && m.returned == 0 && !m.message_id.is_empty() && !awaited(m)
    };
    mb.messages.values().map(|m| &**m).filter(goes).filter_map(|m| {
        let change = graph_up::update_of(m, m.server.as_ref().filter(|s| s.gone)?, 0, 0)?;
        Some(Waiting { change, message_id: m.message_id.clone(), subject: m.subject.clone(), in_part: 0 })
    })
}

fn awaited(m: &Message) -> bool {
    m.server.as_ref().and_then(|s| s.filing.as_ref()).is_some_and(|filing| filing.left.is_some())
}

/// The message that came in place of each of those `asked`, by `Message-ID`: the one that came, when
/// one alone went: of two copies of a message, which went where can't be told. It came in a later run
/// than the one that went, or both were there at once. Not one in Sent Items, which is the copy of
/// what was sent, as of a message to oneself.
fn in_their_place(mb: &Mailbox, account: Id, asked: &[Waiting], came: &[(Id, u32)]) -> HashMap<String, Id> {
    if asked.is_empty() {
        return HashMap::new();
    }
    let mut places: HashMap<&str, (BTreeSet<Id>, BTreeSet<Id>)> = HashMap::new();
    for w in asked {
        places.entry(&w.message_id).or_default().0.extend(message_of(&w.change));
    }
    let gone = mb.messages.values().filter(|m| m.account == account && m.server.as_ref().is_some_and(|s| s.gone));
    for m in gone {
        if let Some((went, _)) = places.get_mut(m.message_id.as_str()) {
            went.insert(m.id);
        }
    }
    let run_of: HashMap<Id, u32> = came.iter().copied().collect();
    let sent = mb.folder_of_kind(account, FolderKind::Sent);
    let listed = |m: &&Message| m.account == account && !m.draft && Some(m.folder) != sent && m.server.as_ref().is_some_and(|s| !s.gone);
    for m in came.iter().filter_map(|(id, _)| mb.message(*id)).filter(listed) {
        if let Some((went, came)) = places.get_mut(m.message_id.as_str())
            && went.iter().all(|went| run_of.get(went).is_none_or(|run| Some(run) < run_of.get(&m.id)))
        {
            came.insert(m.id);
        }
    }
    let alone = |(id, (went, came)): (&str, (BTreeSet<Id>, BTreeSet<Id>))| match (went.len(), came.len(), came.first()) {
        (1, 1, Some(came)) => Some((id.to_owned(), *came)),
        _ => None,
    };
    places.into_iter().filter_map(alone).collect()
}

/// Puts the marks of `change` on `m`, as the server lists it now: what was changed of it here since
/// it came stays, and what was added to and taken from the categories goes onto the server's (S17).
fn put_onto(m: &mut Message, change: &MessageChange) {
    let MessageChange::Update { read, flag, categories, importance, .. } = change else { return };
    let Some(there) = m.server.clone() else { return };
    if let Some(read) = read.filter(|_| m.read == there.read.unwrap_or(false)) {
        m.read = read;
    }
    if let Some(flag) = flag.as_ref().filter(|_| (m.flag, m.flag_due) == (there.flag, there.flag_due)) {
        m.flag = flag.status;
        // Marked complete, the flag keeps its dates.
        if flag.status != FlagStatus::Complete {
            m.flag_due = flag.due;
        }
    }
    if let Some(up) = categories {
        m.categories = merge_categories(&up.synced, &up.here, &m.categories);
    }
    if let Some(importance) = importance.filter(|_| m.importance == there.importance) {
        m.importance = importance;
    }
}

/// The message of this mailbox that `change`, an update, is of.
fn message_of(change: &MessageChange) -> Option<Id> {
    match change {
        MessageChange::Update { message, .. } => Some(*message),
        _ => None,
    }
}

#[cfg(test)]
#[path = "ews_moved_tests.rs"]
mod tests;
