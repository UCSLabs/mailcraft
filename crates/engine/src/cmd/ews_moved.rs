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

use mailcraft_model::messages::Messages;
use mailcraft_model::sync::{MAX_MESSAGE_CHANGES, MessageChange, MessageChangeDone, MessageOutcome, ServerMessage, Shown, merge_categories};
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
    /// The messages with the `Message-ID` of one that came, each with the last run that brought it, or
    /// read its folder and had it there still.
    stayed: HashMap<Id, u32>,
    /// The messages that went from here with their folder.
    with_folder: Vec<WithFolder>,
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

/// A message that went from here with its folder. One that came with its `Message-ID` may be in its
/// place, whether it had a change or not.
#[derive(Debug)]
struct WithFolder {
    message: Id,
    /// Its `Message-ID`, as a [`Shown::key`].
    key: u64,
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

/// Whether the change of a message of `account` waits for the read of its folders ([`wait`]).
pub(super) fn waits(s: &Session, account: Id) -> bool {
    s.ews_moved.get(&account).is_some_and(|moved| !moved.waiting.is_empty())
}

/// What was changed of `m` since the server had it as `server`. (Not when it was flagged or marked
/// complete, which [`put_onto`] leaves to what then goes up of the message that came.)
fn change_of(m: &Message, server: &ServerMessage) -> Option<MessageChange> {
    graph_up::update_of(m, server, 0, 0)
}

/// Notes the messages the pages of `account` brought that weren't here, the `filled` among them by the
/// first read of a folder.
pub(super) fn note_came(s: &mut Session, account: Id, came: &mut Vec<Id>, filled: &[Id]) {
    if !came.is_empty() {
        let archive = s.mailbox.account(account).is_some_and(mailcraft_model::Account::is_archive);
        let moved = s.ews_moved.entry(account).or_default();
        // (Of two that came in one run, neither is in place of the other.)
        moved.stayed.extend(came.iter().map(|id| (*id, moved.runs)));
        // (An online archive's folder is first read when it is opened. What was moved there can't be
        // told from what always was, so none of it is in place of another.)
        if archive && !filled.is_empty() {
            let filled: HashSet<Id> = filled.iter().copied().collect();
            came.retain(|id| !filled.contains(id));
        }
        moved.came.extend(came.drain(..).map(|id| (id, moved.runs)));
    }
}

/// Folders of `account` went, and the messages that were in them, as they were `before`: what was
/// changed of each waits as it was by then, or is noted in `refusals` when no more can wait. (One the
/// server has in a folder that stayed hasn't gone from there.)
pub(super) fn gone_with_folders(s: &mut Session, account: Id, before: &Messages, refusals: &mut Refusals) {
    let folders = s.mailbox.folders.iter().filter(|f| f.account == account).filter_map(|f| f.server.as_ref());
    let folders: HashSet<&str> = folders.map(|f| f.id.as_str()).collect();
    let went = |m: &&Message| {
        let there = m.server.as_ref().is_some_and(|server| !server.id.is_empty() && !folders.contains(server.folder.as_str()));
        m.account == account && there && !m.message_id.is_empty() && s.mailbox.message(m.id).is_none()
    };
    let went: HashMap<Id, &Message> = before.values().map(|m| &**m).filter(went).map(|m| (m.id, m)).collect();
    if went.is_empty() {
        return;
    }
    let moved = s.ews_moved.entry(account).or_default();
    let mut in_part: HashMap<Id, u8> = HashMap::new();
    moved.waiting.retain(|w| {
        let gone = message_of(&w.change).filter(|id| went.contains_key(id));
        in_part.extend(gone.map(|id| (id, w.in_part)));
        gone.is_none()
    });
    for (id, m) in went {
        moved.with_folder.push(WithFolder { message: id, key: Shown::key(&m.message_id), in_part: 0 });
        let change = m.server.as_ref().filter(|_| !m.draft).and_then(|server| change_of(m, server));
        let Some(change) = change else { continue };
        if moved.waiting.len() >= MAX_MESSAGE_CHANGES {
            refusals.note(graph_up::kind_of(&change), graph_up::Why::Gone, &m.subject, None);
            continue;
        }
        let in_part = in_part.get(&id).copied().unwrap_or_default();
        moved.waiting.push(Waiting { change, message_id: m.message_id.clone(), subject: m.subject.clone(), in_part });
    }
}

/// A run of `account` that `read` so much, `folders` to their end, is over: each change that waits
/// goes onto the message that came in place of its own. When none did and the folders were read, it
/// is put back and noted in `refusals`; so is what was changed of a message about to be let go of
/// that the server was never asked (made while the run was under way, or before a restart). How many
/// messages were changed.
pub(super) fn settle(s: &mut Session, account: Id, read: Read, folders: &HashSet<String>, refusals: &mut Refusals) -> usize {
    let mut moved = s.ews_moved.remove(&account).unwrap_or_default();
    let waiting = std::mem::take(&mut moved.waiting);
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
                Some((m, server)) => change_of(m, server),
                // Gone here with its folder ([`gone_with_folders`]).
                None => Some(w.change),
            };
            asked.extend(now.map(|change| Waiting { change, in_part: w.in_part.saturating_add(1), ..w }));
        }
        if matches!(read, Read::Every | Read::Archive) {
            let known: HashSet<Id> = asked.iter().filter_map(|w| message_of(&w.change)).collect();
            let only = (read == Read::Archive).then_some(folders);
            asked.extend(let_go_of(mb, account, only).filter(|w| message_of(&w.change).is_none_or(|id| !known.contains(&id))));
        }
        let found = in_their_place(mb, account, &asked, &moved);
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
    }
    // (What came in one run of an online archive isn't kept for the next, which reads other folders:
    // whether the one it may be in place of was still there then isn't known.)
    if matches!(read, Read::Every | Read::Archive) {
        return changed;
    }
    moved.waiting = keep;
    if read == Read::InPart {
        moved.with_folder.iter_mut().for_each(|w| w.in_part = w.in_part.saturating_add(1));
        moved.with_folder.retain(|w| w.in_part < MOST_IN_PART);
    }
    only_in_place(mb, account, &mut moved, folders);
    if !(moved.waiting.is_empty() && moved.came.is_empty() && moved.with_folder.is_empty()) {
        moved.runs = moved.runs.saturating_add(1);
        s.ews_moved.insert(account, moved);
    }
    changed
}

/// Notes which messages with the `Message-ID` of one that came are still where they were, after a run
/// that read `folders`. Of those that came, what stays is what may be in place of another: of one
/// whose change waits, that went, or that wasn't seen in its folder since.
fn only_in_place(mb: &Mailbox, account: Id, moved: &mut Moved, folders: &HashSet<String>) {
    // (Not after a run that only told the server something: the messages aren't walked for that.)
    if folders.is_empty() {
        return;
    }
    let Moved { waiting, came, stayed, with_folder, runs } = moved;
    let id_of = |id: Id| mb.message(id).map(|m| m.message_id.as_str()).filter(|message_id| !message_id.is_empty());
    let those: HashSet<&str> = came.iter().filter_map(|(id, _)| id_of(*id)).collect();
    // Those with each `Message-ID`, the one not seen for longest first.
    let mut alike: HashMap<&str, BTreeSet<(Option<u32>, Id)>> = HashMap::new();
    if !those.is_empty() {
        for m in mb.messages.values().filter(|m| m.account == account && those.contains(m.message_id.as_str())) {
            let Some(server) = m.server.as_ref().filter(|s| !s.id.is_empty()) else { continue };
            if !server.gone && folders.contains(&server.folder) {
                stayed.insert(m.id, *runs);
            }
            alike.entry(&m.message_id).or_default().insert((stayed.get(&m.id).copied(), m.id));
        }
    }
    let went: HashSet<u64> = with_folder.iter().map(|w| w.key).collect();
    let waits: HashSet<&str> = waiting.iter().map(|w| w.message_id.as_str()).collect();
    came.retain(|(id, run)| {
        let Some(message_id) = id_of(*id) else { return false };
        let another = || alike.get(message_id).is_some_and(|all| all.iter().take(2).any(|(last, one)| one != id && *last < Some(*run)));
        waits.contains(message_id) || went.contains(&Shown::key(message_id)) || another()
    });
    let still: HashSet<&str> = came.iter().filter_map(|(id, _)| id_of(*id)).collect();
    // (One that went with its folder is told by its id alone.)
    let went: HashSet<Id> = with_folder.iter().map(|w| w.message).chain(waiting.iter().filter_map(|w| message_of(&w.change))).collect();
    stayed.retain(|id, _| went.contains(id) || id_of(*id).is_some_and(|message_id| still.contains(message_id)));
}

/// A run of `account` ended without its last piece: what comes next comes in another. What was still
/// there in the folders it read was there in this one, and the next hasn't read them.
pub(crate) fn run_unfinished(s: &mut Session, account: Id) {
    let folders = s.ews_run_read.remove(&account).unwrap_or_default();
    if let Some(moved) = s.ews_moved.get_mut(&account) {
        only_in_place(&s.mailbox, account, moved, &folders);
        moved.runs = moved.runs.saturating_add(1);
    }
}

/// The changes of the messages of `account` that the sweep of a whole run takes, or that of an online
/// archive's, of the folders it read (`only`). (Not of those it keeps: a draft, what is in the
/// Outbox, one put back after a refused copy, #451, and one sent that Sent Items may be yet to list,
/// #1175.)
fn let_go_of<'a>(mb: &'a Mailbox, account: Id, only: Option<&'a HashSet<String>>) -> impl Iterator<Item = Waiting> + 'a {
    let outbox = mb.folder_of_kind(account, FolderKind::Outbox);
    let goes = move |m: &&Message| {
        m.account == account && !m.draft && Some(m.folder) != outbox && m.returned == 0 && !m.message_id.is_empty() && !awaited(m)
    };
    mb.messages.values().map(|m| &**m).filter(goes).filter_map(move |m| {
        let server = m.server.as_ref().filter(|s| s.gone && only.is_none_or(|only| only.contains(&s.folder)))?;
        let change = change_of(m, server)?;
        Some(Waiting { change, message_id: m.message_id.clone(), subject: m.subject.clone(), in_part: 0 })
    })
}

fn awaited(m: &Message) -> bool {
    m.server.as_ref().and_then(|s| s.filing.as_ref()).is_some_and(|filing| filing.left.is_some())
}

/// The message that came in place of each of those `asked`, by `Message-ID`: the one that came, when
/// one alone went: of two copies of a message, which went where can't be told. It came in a later run
/// than the one that went, and than the last that had that one still there, or both were there at
/// once. Not one in Sent Items, which is the copy of
/// what was sent, as of a message to oneself.
fn in_their_place(mb: &Mailbox, account: Id, asked: &[Waiting], moved: &Moved) -> HashMap<String, Id> {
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
    let mut also: HashMap<u64, Vec<Id>> = HashMap::new();
    for w in &moved.with_folder {
        also.entry(w.key).or_default().push(w.message);
    }
    for (message_id, (went, _)) in &mut places {
        went.extend(also.get(&Shown::key(message_id)).into_iter().flatten());
    }
    let sent = mb.folder_of_kind(account, FolderKind::Sent);
    let listed = |m: &&Message| m.account == account && !m.draft && Some(m.folder) != sent && m.server.as_ref().is_some_and(|s| !s.gone);
    for (m, run) in moved.came.iter().filter_map(|(id, run)| Some((mb.message(*id).filter(listed)?, run))) {
        if let Some((went, came)) = places.get_mut(m.message_id.as_str())
            && went.iter().all(|went| moved.stayed.get(went) < Some(run))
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
/// it came stays, and what was added to and taken from the categories goes onto the server's (S17),
/// what was here since after it.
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
        let with_these = merge_categories(&up.synced, &up.here, &there.categories);
        m.categories = merge_categories(&there.categories, &m.categories, &with_these);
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
