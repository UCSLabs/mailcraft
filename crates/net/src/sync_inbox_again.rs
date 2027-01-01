// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The Inbox looked at again while a run is long over the other folders (#1119): between two of
//! them, on the run's own connection, once a while has gone by. New mail in it comes down then,
//! instead of waiting until every folder has been read.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use mailcraft_i18n::said;
use mailcraft_model::FolderKind;
use mailcraft_model::sync::{FolderDelta, FolderState, SyncStage, SyncStep};
use mailcraft_proto::ProtoError;
use mailcraft_proto::imap::{Imap, Mailbox};

use super::{FolderSync, Host, Run, Stream, label, transport};

/// How long after the Inbox was read, or looked at, a run that is still busy looks at it again.
pub(super) const LOOK_AGAIN: Duration = Duration::from_secs(60);

/// The Inbox of a run under way: what the mailbox has of it once the pieces handed over so far
/// have been taken in, which is what another reading of it goes on from.
pub(super) struct Followed {
    mailbox: Mailbox,
    state: FolderState,
    /// It was read to its end by the last reading, and all of that has been handed over.
    whole: bool,
    /// When it was read or looked at last.
    looked: Instant,
    /// The next UID the server named when it was looked at last.
    next: u32,
}

impl Followed {
    /// The Inbox is about to be read, from `state` and with what a move of this run put there.
    pub(super) fn new(mailbox: &Mailbox, remote: &str, state: Option<&FolderState>, arrived: &[(u32, u32)], now: Instant) -> Followed {
        let mut state = state.cloned().unwrap_or_default();
        state.remote = remote.to_string();
        // (Read anew once a run is enough.)
        state.again.clear();
        let validity = state.uid_validity;
        state.known_uids.extend(arrived.iter().filter(|(of, uid)| *of == validity && *uid != 0).map(|(_, uid)| *uid));
        Followed { mailbox: mailbox.clone(), state, whole: false, looked: now, next: 0 }
    }

    /// What `delta` says is handed over: it is in the mailbox by the time what comes after it is.
    pub(super) fn handed_over(&mut self, delta: &FolderDelta) {
        let state = &mut self.state;
        if delta.remote != state.remote {
            return;
        }
        if state.uid_validity != 0 && state.uid_validity != delta.uid_validity {
            // Numbered anew: what was known of it means nothing any more.
            *state = FolderState { id: state.id, remote: std::mem::take(&mut state.remote), kind: state.kind, ..Default::default() };
        } else if !delta.removed.is_empty() {
            let removed: HashSet<u32> = delta.removed.iter().copied().collect();
            state.known_uids.retain(|uid| !removed.contains(uid));
        }
        state.uid_validity = delta.uid_validity;
        state.known_uids.extend(delta.new.iter().map(|m| m.uid));
        state.uid_seen = state.uid_seen.max(delta.uid_seen);
        if delta.uid_from != 0 {
            state.uid_from = delta.uid_from;
        }
        if let Some(gaps) = &delta.uid_gaps {
            state.uid_gaps.clone_from(gaps);
        }
        // (Sorted whole once in this run is enough: looked at again, only what is new is.)
        if let Some(all) = delta.gmail_sorted {
            state.gmail_sorted = all;
        }
        self.whole |= delta.complete;
    }

    #[cfg(test)]
    pub(super) fn sorted(&self) -> bool {
        self.state.gmail_sorted
    }
}

/// Look at the Inbox again if it is time to, and read it when it has new mail; `place` is the
/// folder whose turn is next. Never on a device with limits, whose room is shared out by turns.
/// A server that won't say or won't open it now is not asked again in this run, and nothing is
/// said of it: the next run reads it as ever. Returns whether the connection is still good.
pub(super) fn look<'r>(imap: &mut Imap<Stream<'r>>, run: &mut Run<'r>, host: Host, place: (usize, usize)) -> bool {
    let now = (run.limits.clock)();
    if run.room.is_some() {
        return true;
    }
    let Some(inbox) = run.inbox.as_mut() else { return true };
    if !inbox.whole || now.saturating_duration_since(inbox.looked) < run.limits.inbox_again {
        return true;
    }
    inbox.looked = now;
    let status = match imap.status(&inbox.mailbox.raw) {
        Ok(status) => status,
        Err(ProtoError::Rejected(_)) => None,
        Err(ProtoError::Io(why)) if why.to_string() == transport::STOPPED => {
            run.stopped = true;
            return false;
        }
        Err(e) => {
            let name = label(&inbox.state.remote);
            return run.failed(said!("Couldn't read \"{name}\"", name), &e.into());
        }
    };
    let Some(status) = status.filter(|status| status.uid_validity == inbox.state.uid_validity) else {
        log::debug!("the server doesn't say what the Inbox has now: left to the next run");
        run.inbox = None;
        return true;
    };
    if status.uid_next <= inbox.next.max(inbox.state.uid_seen.saturating_add(1)) {
        return true;
    }
    inbox.next = status.uid_next;
    inbox.whole = false;
    let (mailbox, state) = (inbox.mailbox.clone(), inbox.state.clone());
    log::debug!("new mail in the Inbox during a long run: read before the next folder");
    let folder = FolderSync {
        mailbox: &mailbox,
        remote: state.remote.clone(),
        kind: FolderKind::Inbox,
        state: Some(&state),
        max_new: run.request.max_per_folder as usize,
        arrived: &[],
        place,
        gmail: host.gmail,
        labels: host.gmail,
        status: None,
        again: true,
    };
    if !folder.run(imap, run) {
        return false;
    }
    // Its mail goes to the window now, not with the first piece of the next folder.
    run.hand_over_in(imap, SyncStep::new(SyncStage::Checking, &label(&state.remote), place.0, place.1));
    if let Some(inbox) = run.inbox.as_mut() {
        inbox.looked = (run.limits.clock)();
    }
    true
}
