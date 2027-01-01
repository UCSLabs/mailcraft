// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What an undo or redo has the calendar and contacts servers told: what went up before it is told
//! again, the other way.

use mailcraft_model::{Id, Mailbox};

use super::{contacts_remote, dav_sync, remote};
use crate::Session;
use crate::session::offset_of;
use crate::undo::Touched;

/// An undo or redo has put its mailbox in place of `now`; `touched`: what the step did. What
/// couldn't be told is said in [`Session::undo_said`].
pub(crate) fn after_undo(s: &mut Session, now: &Mailbox, touched: &Touched) {
    tell_events_again(s, now, touched);
    let gone = dav_sync::after_undo(&mut s.mailbox, now);
    if gone > 0 {
        let line = s.interface_language.tn(
            gone as u64,
            "The deletion of {n} event had been sent to its calendar server before it was undone: if the server took it, the event is gone.",
            "The deletions of {n} events had been sent to their calendar server before they were undone: those it took are gone.",
        );
        s.undo_said.push(mailcraft_i18n::fmt(line, &[("n", &gone.to_string())]));
    }
    // (A read that is out was asked before this: what it brings is taken in, and asked again.)
    for (token, _) in s.dav_asked_from.values_mut().flat_map(|from| from.values_mut()) {
        token.push('\n');
    }
    // The contacts it puts back go to their servers as such (#1917): undone after a change
    // went up, the server is told the opposite.
    let (no_room, read_only) = contacts_remote::after_undo(&mut s.mailbox, now, touched);
    if no_room > 0 {
        let line = s.interface_language.tn(
            no_room as u64,
            "{n} contact isn't undone: too many changes are waiting to be sent to its server.",
            "{n} contacts aren't undone: too many changes are waiting to be sent to their servers.",
        );
        s.undo_said.push(mailcraft_i18n::fmt(line, &[("n", &no_room.to_string())]));
    }
    if read_only > 0 {
        let line = s.interface_language.tn(
            read_only as u64,
            "{n} contact isn't undone: its contacts folder can only be read now.",
            "{n} contacts aren't undone: their contacts folders can only be read now.",
        );
        s.undo_said.push(mailcraft_i18n::fmt(line, &[("n", &read_only.to_string())]));
    }
}

/// The events whose categories the step undone (or redone) changed and whose servers were
/// to be told of it are told again, the other way (#661): mail and to-dos need nothing of the
/// kind, as what differs from the server's copy goes by itself, but an event's change goes
/// only when it is noted. One changed since (by its server, say) is left alone. One whose
/// change went has a change that waited before the step dropped: it went with it, and the
/// server has what the step left, which the change noted again starts from. One whose change
/// is still waiting, or on its way with its answer to come or lost, may be on its server as
/// the step left it or not, so it is told either way, and the name the step gave isn't
/// deleted there while the event there may have it: a change of it that waited before the
/// step, which the undo puts back, sends the categories again, and without one a change is
/// noted again. (That sends the server what it has when the step's change never went, and
/// the answer to the step's change is taken in against it; should the server refuse the
/// step's change, the event keeps the categories put back here.) Only the categories go, which
/// writes to nobody, and only to a calendar that may be changed by what its server last said
/// (the calendars put back are as they were). A change is this event's by its id here and its
/// server's id for it both: another account's server may use the same id.
fn tell_events_again(s: &mut Session, now: &Mailbox, touched: &Touched) {
    use mailcraft_model::remote::{EventChange, EventChangeKind};
    let offset_at = offset_of(s);
    let mut no_room = 0u64;
    let waiting =
        |c: &EventChange, id: Id, remote: &str| c.kind == EventChangeKind::Update && c.event == id && !c.remote.is_empty() && c.remote == remote;
    for (id, left) in touched.event_categories() {
        let (Some(was), Some(is)) = (now.events.get(id), s.mailbox.events.get(id).cloned()) else { continue };
        if was.categories != *left || is.categories == was.categories || !touched.told_event(*id) || remote::writable(now, was.calendar).is_err() {
            continue;
        }
        if now.event_changes.iter().any(|c| waiting(c, *id, &was.origin.id))
            && let Some(put_back) = s.mailbox.event_changes.iter_mut().find(|c| waiting(c, *id, &is.origin.id))
        {
            if let Some(base) = put_back.base.as_deref_mut() {
                base.categories.clone_from(&was.categories);
            }
            continue;
        }
        s.mailbox.event_changes.retain(|c| !waiting(c, *id, &is.origin.id));
        let mut there = (*is).clone();
        there.categories.clone_from(&was.categories);
        if remote::note_changed(&mut s.mailbox, &there, &offset_at).is_err() {
            no_room = no_room.saturating_add(1);
        }
    }
    if no_room > 0 {
        let lang = s.interface_language;
        let line = lang.tn(
            no_room,
            "{n} event keeps its categories as they were on its server: too many changes are waiting to be sent.",
            "{n} events keep their categories as they were on their servers: too many changes are waiting to be sent.",
        );
        s.undo_said.push(mailcraft_i18n::fmt(line, &[("n", &no_room.to_string())]));
    }
}
