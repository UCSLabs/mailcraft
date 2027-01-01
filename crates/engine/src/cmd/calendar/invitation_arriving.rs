// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Invitations that arrive (#1166): the meeting is on the calendar, tentative and not answered,
//! before the owner answers, as in Outlook. Only for an account whose calendar is kept on this
//! computer: a server that keeps one puts its meetings there itself. Nothing is sent for it.
//!
//! Anybody can write such a message, so it is taken only from new mail in the Inbox, from the
//! address of the organizer it names, when the receiving server's checks of the sender didn't
//! fail; and it changes or takes away only a meeting the owner hasn't answered.

use std::collections::HashSet;

use mailcraft_model::{Response, ShowAs, auth_results};

use super::*;

/// How many of the account's newest messages with a calendar part are looked at for a meeting's invitation,
/// and how many new ones of the Inbox, and so how many meetings a run puts on the calendar at most.
pub(super) const MAX_LOOKED_AT: usize = 200;

/// Take the invitations, updates and cancellations among the new messages `ids` a whole run brought
/// `account` into the calendar. (A piece of a run brings the newest first: taken in by itself, a
/// cancellation would come before the invitation it calls off.)
pub(crate) fn take_in_arriving(s: &mut Session, account: Id, ids: &[Id]) {
    if !s.prefs.preview_invitations {
        return;
    }
    let Some(owner) = s.mailbox.account(account).filter(|a| !a.is_shared() && a.dav.is_none()).cloned() else { return };
    // (Also one whose calendar hasn't come down yet: the server's own meeting would stand beside it.)
    let by_server = s.mailbox.account_row(account).is_some_and(|row| row.can_sync_calendar());
    if by_server || s.mailbox.calendars.iter().any(|calendar| calendar.origin.account == account) {
        return;
    }
    if !ids.iter().filter_map(|id| s.mailbox.message(*id)).any(|m| m.attachments.iter().any(Attachment::is_calendar)) {
        return;
    }
    // Each is read once, with what else the account has of the kind, wherever it was filed: a run
    // may bring an invitation that was changed or called off by a message that came before it.
    let inbox = s.mailbox.folder_of_kind(account, FolderKind::Inbox);
    let genuine = |m: &Message| read(s, &json!({"message": m.id})).ok().filter(|invitation| is_genuine(s, invitation, &invitation.event));
    let in_inbox = |id: &Id| s.mailbox.message(*id).is_some_and(|m| Some(m.folder) == inbox);
    let new: HashSet<Id> = ids.iter().copied().filter(in_inbox).collect();
    // (As many of the new ones for themselves: the run may have filled another folder after them.)
    let arrived = carrying(s, account).filter(|m| new.contains(&m.id)).take(MAX_LOOKED_AT);
    let others = carrying(s, account).filter(|m| !new.contains(&m.id)).take(MAX_LOOKED_AT);
    let mut known: Vec<(Timestamp, Invitation)> = arrived.chain(others).filter_map(|m| genuine(m).map(|invitation| (m.date, invitation))).collect();
    known.sort_by_key(|(sent, invitation)| (*sent, invitation.message));
    let later = |(at, other): &(Timestamp, Invitation), (sent, than): &(Timestamp, Invitation)| (other.sequence, *at) > (than.sequence, *sent);
    let latest = |one: &&(Timestamp, Invitation)| !known.iter().any(|other| later(other, one) && overrides(&other.1, &one.1));
    // What the owner said no to, by the last answer given: an update of it waits in the mail.
    let answer = |invitation: &Invitation| noted_answer(s, s.mailbox.message(invitation.message)?);
    let answers: Vec<(&Invitation, Response, Timestamp)> =
        known.iter().filter_map(|(_, invitation)| answer(invitation).map(|(response, at)| (invitation, response, at))).collect();
    let last = |no: &&(&Invitation, Response, Timestamp)| !answers.iter().any(|other| other.2 > no.2 && is_of(other.0, no.0));
    let declined: Vec<&Invitation> = answers.iter().filter(|(_, response, _)| *response == Response::Declined).filter(last).map(|no| no.0).collect();
    let mut changed = false;
    let mut take = |invitation: &Invitation| {
        let did = take_in(s, &owner, invitation).unwrap_or_else(|e| {
            log::debug!("message {}: its meeting isn't put on the calendar ({e})", invitation.message);
            false
        });
        changed |= did;
        did
    };
    for one in known.iter().filter(|(_, invitation)| new.contains(&invitation.message)).filter(latest) {
        if one.1.method == "REQUEST" && declined.iter().any(|no| is_of(no, &one.1)) {
            continue;
        }
        if !take(&one.1) || one.1.method != "REQUEST" || one.1.instance.is_some() {
            continue;
        }
        // A day of the series may have been called off by a message that came before it.
        let day_off = |other: &&(Timestamp, Invitation)| {
            let of_it = same_uid(&other.1.event.uid, &one.1.event.uid) && same_organizer(&other.1.event, &one.1.event);
            other.1.method == "CANCEL" && other.1.instance.is_some() && of_it && later(other, one)
        };
        for (_, cancelled) in known.iter().filter(day_off).filter(latest) {
            take(cancelled);
        }
    }
    if changed {
        s.mailbox_changed();
    }
}

/// The messages of `account` with a calendar part, the newest first, but for its junk.
fn carrying(s: &Session, account: Id) -> impl Iterator<Item = &Arc<Message>> {
    let of_it = move |m: &&Arc<Message>| m.account == account && m.attachments.iter().any(Attachment::is_calendar);
    s.mailbox.messages.values().rev().filter(of_it).filter(|m| !s.mailbox.in_junk(m.folder))
}

/// Whether two `UID`s are the same, as everywhere ([`matches_uid`]): in capitals or not.
fn same_uid(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// Whether a later message leaves nothing of what an earlier one says: it is about the same
/// meeting, or the same day of it, or calls the whole of it off.
fn overrides(later: &Invitation, earlier: &Invitation) -> bool {
    let whole = later.method == "CANCEL" && later.instance.is_none() && same_uid(&later.event.uid, &earlier.event.uid);
    let says = matches!(later.method.as_str(), "REQUEST" | "CANCEL");
    // (One day may be named by its instant in one message and by a clock in the other.)
    let same_day = same_uid(&later.event.uid, &earlier.event.uid)
        && later.instance.is_some()
        && earlier.instance.is_some()
        && later.event.origin.original.is_some()
        && later.event.origin.original == earlier.event.origin.original;
    says && (whole || same_day || same_uid(&later.own_uid(), &earlier.own_uid())) && same_organizer(&later.event, &earlier.event)
}

/// Whether `one` is about the meeting of `invitation`, or the same day of it, or a day of the
/// series it is about.
fn is_of(invitation: &Invitation, one: &Invitation) -> bool {
    let whole = invitation.instance.is_none() && same_uid(&invitation.event.uid, &one.event.uid);
    (whole || same_uid(&invitation.own_uid(), &one.own_uid())) && same_organizer(&invitation.event, &one.event)
}

/// Take one message into the calendar; whether that changed it.
fn take_in(s: &mut Session, owner: &Account, invitation: &Invitation) -> Result<bool, CmdError> {
    // (Answered while the run that brought it still went on.)
    if s.mailbox.message(invitation.message).is_none_or(|m| noted_answer(s, m).is_some()) {
        return Ok(false);
    }
    let about = about(s, invitation);
    let have = about.event().and_then(|id| s.mailbox.event(id)).cloned();
    if have.as_ref().is_some_and(|have| !waits(s, have) || !same_organizer(have, &invitation.event)) {
        return Ok(false);
    }
    match (invitation.method.as_str(), &have) {
        ("CANCEL", Some(have)) if may_call_off(s, invitation, have) => {
            take_off(s, about, have)?;
        }
        // (Days of the series that were moved may have come without it.)
        ("CANCEL", None) if invitation.instance.is_none() => {
            if !drop_moved_days(s, &invitation.event) {
                return Ok(false);
            }
        }
        ("REQUEST", have) if blocked(s, invitation, about, &invitation.event).is_none() => {
            let id = put(s, invitation, about, owner, Response::None)?;
            let event = s.mailbox.event_mut(id)?;
            event.show_as = ShowAs::Tentative;
            // (No reminder of a meeting nobody said yes to, but for one the owner set.)
            event.reminder_minutes = have.as_ref().and_then(|have| have.reminder_minutes);
        }
        _ => return Ok(false),
    }
    if have.is_some() || invitation.method == "CANCEL" {
        // (An undo of a step before would bring back the meeting as it was: no server corrects it.)
        s.forget_history();
    }
    Ok(true)
}

/// Whether a message about a meeting is its organizer's, as far as the receiving server can tell.
fn is_genuine(s: &Session, invitation: &Invitation, meeting: &Event) -> bool {
    let checked = |m: &Message| auth_results::failed_check(s.mailbox.receiver(m.account), m).is_none();
    from_its_organizer(s, invitation, meeting) && s.mailbox.message(invitation.message).is_some_and(checked)
}

/// Whether `event`, one kept on this computer, was made of one day of the series with this `uid`.
pub(super) fn is_day_of(s: &Session, event: &Event, uid: &str) -> bool {
    let day_of_it = |(of, day): (&str, &str)| !of.is_empty() && same_uid(of, uid) && instance_day(day, &|_| 0).is_some();
    event.uid.rsplit_once('#').is_some_and(day_of_it) && remote::keeper(&s.mailbox, &event.origin).is_none()
}

/// The days of `series` that came before it as events of their own: the series leaves them out.
pub(super) fn leave_out_moved_days(s: &Session, series: &mut Event) {
    let here = remote::offset_of(s);
    let mine = |event: &&Arc<Event>| is_day_of(s, event, &series.uid) && same_organizer(event, series);
    let day = |at: Timestamp| match series.all_day {
        true => Some(DateTime::from_timestamp(at, 0).date),
        false => Some(series.occurrence_day(at, &here)).filter(|day| series.occurrence_instant(*day, &here) == at),
    };
    let days: Vec<Date> = s.mailbox.events.values().filter(mine).filter_map(|event| event.origin.original.and_then(day)).collect();
    series.exceptions.extend(days);
    series.exceptions.sort_unstable();
    series.exceptions.dedup();
    series.exceptions.truncate(5_000);
}

/// Take off the days of `series` that were moved, events of their own, as far as they wait for an
/// answer: with the series called off, declined or at another time they no longer stand. Whether
/// there were any.
pub(super) fn drop_moved_days(s: &mut Session, series: &Event) -> bool {
    let moved = |event: &&Arc<Event>| is_day_of(s, event, &series.uid) && same_organizer(event, series) && waits(s, event);
    let moved: Vec<Id> = s.mailbox.events.values().filter(moved).map(|event| event.id).collect();
    let any = !moved.is_empty();
    for id in moved {
        let _ = s.mailbox.remove_event(id);
        if s.sel.event == Some(id) {
            (s.sel.event, s.sel.event_day) = (None, None);
        }
    }
    any
}

/// Whether a meeting on a calendar of this computer waits for the owner's answer: none was given
/// for any of the owner's addresses that are invited.
fn waits(s: &Session, event: &Event) -> bool {
    let mut mine = event.attendees.iter().filter(|who| is_mine(s, &who.address)).peekable();
    let asked = mine.peek().is_some() && mine.all(|who| who.response == Response::None);
    asked && remote::keeper(&s.mailbox, &event.origin).is_none() && is_theirs(s, event)
}

/// The invitation in the mail that a meeting on this computer's calendar waits to be answered
/// by, the latest of its organizer's: answered through it, the organizer can be told, which an
/// answer in the calendar alone doesn't do.
pub fn invitation_to_answer(s: &Session, event: Id) -> Option<Id> {
    let meeting = s.mailbox.event(event).filter(|event| waits(s, event))?;
    // (Also one that was filed: an older one left in the Inbox would bring back the time before.)
    // (As many of the Inbox for themselves, as when they arrived.)
    let all = s.mailbox.account_rows().into_iter().flat_map(|row| {
        let inbox = s.mailbox.folder_of_kind(row.id, FolderKind::Inbox);
        let of = move |here: bool| carrying(s, row.id).filter(move |m| (Some(m.folder) == inbox) == here).take(MAX_LOOKED_AT);
        of(true).chain(of(false))
    });
    let latest = all.filter_map(|m| {
        let invitation = read(s, &json!({"message": m.id})).ok()?;
        let named = same_uid(&invitation.own_uid(), &meeting.uid) || moved_day(s, &invitation) == Some(event);
        let of_it = invitation.method == "REQUEST" && named && is_genuine(s, &invitation, meeting);
        let about = of_it.then(|| about(s, &invitation)).filter(|about| *about == About::Event(event))?;
        blocked(s, &invitation, about, &invitation.event).is_none().then_some((invitation.sequence, m.date, m.id))
    });
    latest.max().map(|(_, _, id)| id)
}

/// `calendar.previewInvitations`: whether an invitation that arrives is put on the calendar.
pub(super) fn preview(s: &mut Session, v: &Value) -> CmdResult {
    let on = p::bool(v, "value").unwrap_or(!s.prefs.preview_invitations);
    s.prefs.preview_invitations = on;
    Ok(json!({"value": on}))
}
