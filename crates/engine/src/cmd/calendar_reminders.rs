// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Dismiss and Snooze of an event's reminder, told to the server that keeps the event (#2860).
//!
//! The reminders window keeps what was dismissed and put off on this computer. A Microsoft 365
//! account's server keeps a reminder's state with its event, and Outlook on every device shows
//! the reminders the server says are due: one dismissed here only comes up again there.
//! `calendar.dismissReminder` and `calendar.snoozeReminder` note the owner's action for the
//! server ([`Mailbox::reminder_actions`]); the calendar's next job carries it up with the
//! calendar's changes ([`upload`]), and what the server made of it is taken in with theirs
//! ([`take_in`]).
//!
//! Nothing of the event changes, here or there, and it is no step of the history: a reminder
//! dismissed here stays dismissed here whatever the server says, and an action the server won't
//! take is given up without a word (the window has already done what the owner asked).
//!
//! The other way round, a reminder dismissed or snoozed in Outlook rests here too: the calendar's
//! job asks the server when the events whose reminders are due here ([`to_ask`]) remind next, and
//! [`take_in_states`] reads from the answer what was done with them ([MS-OXORMDR] 3.1.4.6 and
//! 3.1.4.7). What rests is kept in [`Mailbox::reminders_settled`], with what the owner dismissed
//! or snoozed here, so that a Snooze outlasts a restart. An event that happens once and was
//! dismissed in Outlook has no reminder any more, which comes with the event itself. Whatever the
//! server doesn't say, or says of something else than is here, leaves the reminder as it was: one
//! too many is better than one lost.
//!
//! A server has one such time for a whole series, and the window here often shows two of it:
//! yesterday's, until a day after its end, beside today's. Told that yesterday's was dismissed, a
//! server goes on to the next one still to come, past today's, which nobody has answered. So it
//! isn't told until the others that are due are answered too ([`sendable`]), and the time it has
//! while one of them was answered here says nothing of the rest ([`take_in_states`]).
//!
//! Only the owner does either: an agent never dismisses or snoozes a reminder for the owner, as
//! for a message's follow-up reminder (#948).
//!
//! [`Mailbox::reminder_actions`]: mailcraft_model::Mailbox::reminder_actions
//! [`Mailbox::reminders_settled`]: mailcraft_model::Mailbox::reminders_settled

use mailcraft_model::remote::{EventResult, OPENED_PREFIX, at_address, clean_key};
use mailcraft_model::remote_reminders::{
    MAX_REMINDER_ACTIONS, MAX_REMINDER_ASKS, MAX_REMINDER_OPS, MAX_REMINDERS_SETTLED, ReminderAction, ReminderDo, ReminderOutcome, ReminderState,
};
use mailcraft_model::{Account, Event, Id, Occurrence, zoned};
use mailcraft_time::{Date, DateTime, Timestamp, Zone};
use serde_json::{Value, json};

use super::{bad, remote, view};
use crate::{CmdError, CmdResult, CommandSpec, Session, p};

/// Most reminders one command names (as many as the window shows).
pub const MAX_NAMED: usize = 100;
/// How long before the next reminder of a series comes up nothing more is said of the ones before
/// it (minutes): what goes up now gets to the server a little later.
const SOON: i64 = 5;
/// How long a reminder that was put off shows when its new time has come (seconds): a day, as one
/// that nobody answered does after its event.
const DAY: i64 = 86_400;
/// How far off the next occurrence of a series is looked for (days): one that reminds next later
/// than that was dismissed, for nobody puts a reminder off for so long.
const LOOKED_AHEAD: i64 = 30;
/// The longest a reminder is put off (minutes): a week, as the window offers.
pub const MAX_SNOOZE_MINUTES: u64 = 10_080;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("calendar.dismissReminder", "Dismiss Reminder on the Server", "Reminders", dismiss)
            .params(r#"{"event": number, "occurrence"?: "YYYY-MM-DDTHH:MM" (when the occurrence starts, on this computer's clock; required for a series)} or {"reminders": [{"event": number, "occurrence"?: "YYYY-MM-DDTHH:MM"}]} (100 at most) — tells the server that keeps the event that the owner dismissed its reminder (#2860), so that Outlook on the owner's other devices doesn't raise it again: for the events of a Microsoft account's own calendars. The reminders window runs it with its own Dismiss, which hides the reminder on this computer. Noted at once, kept in the mailbox file until it is sent, and sent with the calendar's next changes (an occurrence's only once every other one of its series that is due is answered too: the server has one time for all of them); nothing of the event changes, and it isn't an undo step. An event that no such server keeps (one kept on this computer only, or not sent yet, a shared or an opened calendar's, an Exchange server account's) is refused when named alone and left out of a list. Answers {"noted": number, "skipped": number, "waiting": number (actions of every account that wait for their server)}. The owner's alone: never an agent's."#)
            .pure(),
        CommandSpec::new("calendar.snoozeReminder", "Snooze Reminder on the Server", "Reminders", snooze)
            .params(r#"{"minutes": number (1 to 10080), "event": number, "occurrence"?: "YYYY-MM-DDTHH:MM"} or {"minutes", "reminders": [{"event", "occurrence"?}]} — tells the server that keeps the event that the owner put its reminder off for `minutes` (#2860), so that Outlook on the owner's other devices raises it again then and not before; as `calendar.dismissReminder` in everything else. A Snooze that couldn't be sent before its time came is given up. Answers {"noted", "skipped", "waiting"}. The owner's alone: never an agent's."#)
            .pure(),
    ]
}

fn dismiss(s: &mut Session, v: &Value) -> CmdResult {
    p::only(v, &["event", "occurrence", "reminders"])?;
    note_all(s, v, ReminderDo::Dismiss, 0)
}

fn snooze(s: &mut Session, v: &Value) -> CmdResult {
    p::only(v, &["event", "occurrence", "reminders", "minutes"])?;
    let minutes = match v.get("minutes").and_then(Value::as_u64) {
        Some(minutes) if (1..=MAX_SNOOZE_MINUTES).contains(&minutes) => minutes,
        _ => return Err(bad("`minutes` is 1 to 10080")),
    };
    note_all(s, v, ReminderDo::Snooze, minutes)
}

/// The reminders the params name: their events and the occurrences' starts, and whether one was
/// named alone (`event`) rather than in a list (`reminders`).
fn named(v: &Value) -> Result<(bool, Vec<(Id, Option<DateTime>)>), CmdError> {
    let one = |v: &Value| -> Result<(Id, Option<DateTime>), CmdError> { Ok((p::req_id(v, "event")?, p::datetime(v, "occurrence")?)) };
    match v.get("reminders") {
        None | Some(Value::Null) => Ok((true, vec![one(v)?])),
        Some(_) if v.get("event").is_some() => Err(bad("name one reminder (`event`) or a list of them (`reminders`), not both")),
        Some(Value::Array(list)) if list.len() <= MAX_NAMED => Ok((false, list.iter().map(one).collect::<Result<_, _>>()?)),
        Some(Value::Array(_)) => Err(bad("`reminders` lists 100 at most")),
        Some(_) => Err(bad("`reminders` is a list of {\"event\": number, \"occurrence\"?: \"YYYY-MM-DDTHH:MM\"}")),
    }
}

/// Note `what` for each reminder the params name.
fn note_all(s: &mut Session, v: &Value, what: ReminderDo, minutes: u64) -> CmdResult {
    let (alone, named) = named(v)?;
    let now = s.now();
    let until = match what {
        ReminderDo::Dismiss => 0,
        ReminderDo::Snooze => now.saturating_add(i64::try_from(minutes.min(MAX_SNOOZE_MINUTES)).unwrap_or(0).saturating_mul(60)),
    };
    let mut actions: Vec<ReminderAction> = Vec::new();
    let mut skipped = 0usize;
    for (event, start) in named {
        match action_for(s, event, start) {
            Ok(mut action) => {
                (action.action, action.until) = (what, until);
                action.tidy();
                if !action.names_one() {
                    skipped += 1;
                    continue;
                }
                // The same reminder twice in one list: once.
                actions.retain(|other| !other.same_reminder(&action));
                actions.push(action);
            }
            Err(e) if alone => return Err(e),
            Err(_) => skipped += 1,
        }
    }
    let noted = actions.len();
    if noted > 0 {
        note(s, actions);
    }
    Ok(json!({"noted": noted, "skipped": skipped, "waiting": s.mailbox.reminder_actions.len()}))
}

/// Whether the server that keeps `event` is told of its reminder's Dismiss and Snooze: an event
/// of a Microsoft account's own calendar that the server has. For the window, to know which
/// reminders to name.
pub fn told_to_server(s: &Session, event: Id) -> bool {
    let Some(e) = s.mailbox.event(event) else { return false };
    let Some(account) = s.mailbox.account(e.origin.account).filter(|a| a.reminders_in_graph()) else { return false };
    // (Not a calendar server's, #209, whose events an account that signs in with Microsoft may
    // have too: Microsoft's server doesn't keep them.)
    let own = s.mailbox.calendar(e.calendar).is_some_and(|calendar| {
        calendar.origin.account == account.id
            && !calendar.origin.id.starts_with(OPENED_PREFIX)
            && !remote::from_dav(&s.mailbox, calendar)
            && remote::is_own_calendar(&s.mailbox, calendar)
    });
    own && !clean_key(&e.origin.id).is_empty() && !at_address(&e.origin.id)
}

/// What the server is to be told of the reminder of `event`'s occurrence that starts at `start`
/// on this computer's clock (any for an event that happens once); `Err` with why it isn't told.
fn action_for(s: &Session, event: Id, start: Option<DateTime>) -> Result<ReminderAction, CmdError> {
    let e = s.mailbox.event(event).ok_or_else(|| failed!("no event with id {event}", event))?;
    if !told_to_server(s, event) {
        return Err(failed!("The reminders of this event are kept on this computer only: its server isn't told when one is dismissed or snoozed."));
    }
    let (account, id, now) = (e.origin.account, clean_key(&e.origin.id), s.now());
    if e.recurrence.is_none() {
        // An event that happens once, or an occurrence the server named for itself.
        if start.is_some_and(|start| start != e.start) {
            return Err(failed!("The event doesn't start then."));
        }
        // (That occurrence is known by its series too: a snooze of it that still waits from before
        // it had a name gives way to what is done with it now.)
        let here = remote::offset_of(s);
        let begins = if e.all_day { remote::occurrence_instant(e, e.start.date, &here) } else { e.instants(&here).0 };
        let master = s.mailbox.events.values().find(|m| m.origin.account == account && m.origin.id == e.origin.series && m.recurrence.is_some());
        let (series, occurrence) = match (master, e.origin.occurrence) {
            (Some(master), Some(day)) => (clean_key(&master.origin.id), remote::occurrence_instant(master, day, &here)),
            // The series isn't kept here as one any more (its rule can't be said here): the
            // occurrence that something still waits for, when that is at this very time. (One
            // that was moved is at another: no two of a series are ever at the same.)
            _ => {
                let series = clean_key(&e.origin.series);
                let waits = |old: &&ReminderAction| old.account == account && old.of_occurrence() && old.series == series && old.occurrence == begins;
                s.mailbox.reminder_actions.iter().find(waits).map(|old| (old.series.clone(), old.occurrence)).unwrap_or_default()
            }
        };
        return Ok(ReminderAction { account, remote: id, series, occurrence, start: begins, at: now, ..Default::default() });
    }
    // One occurrence of a series: named by the series and when the series has it.
    let start = start.ok_or_else(|| bad("say which occurrence of the series (`occurrence`)"))?;
    let here = remote::offset_of(s);
    let occurrence = e
        .occurrences_in(start.date.add_days(-1), start.date.add_days(2), &here)
        .into_iter()
        .find(|o| o.start == start)
        .ok_or_else(|| failed!("The series has no occurrence that starts then."))?;
    let begins = remote::occurrence_instant(e, occurrence.day, &here);
    Ok(ReminderAction { account, series: id, occurrence: begins, start: begins, at: now, ..Default::default() })
}

/// Note `actions`: each takes the place of what was noted before about the same reminder, and
/// the oldest give way past [`MAX_REMINDER_ACTIONS`].
fn note(s: &mut Session, actions: Vec<ReminderAction>) {
    let now = s.now();
    for action in &actions {
        settle(s, action.clone());
    }
    let list = &mut s.mailbox.reminder_actions;
    list.retain(|old| !old.stale(now) && !actions.iter().any(|new| new.same_reminder(old)));
    list.extend(actions);
    let extra = list.len().saturating_sub(MAX_REMINDER_ACTIONS);
    list.drain(..extra);
    s.mailbox_changed();
}

/// Whether `action` of `account` is one to send at all (now or later).
fn to_send(account: &Account, action: &ReminderAction, now: Timestamp) -> bool {
    // (Never an address: that is a calendar server's event, which no file should have put here.)
    action.account == account.id && action.names_one() && !action.stale(now) && !at_address(&action.remote) && !at_address(&action.series)
}

/// What the server calls the series that `action` is about an occurrence of (or its event).
fn series_of(s: &Session, action: &ReminderAction) -> String {
    if !action.series.is_empty() {
        return action.series.clone();
    }
    let named = |e: &&Event| e.origin.account == action.account && e.origin.id == action.remote;
    s.mailbox.events.values().map(|e| e.as_ref()).find(named).map_or_else(|| action.remote.clone(), asked_as)
}

/// The reminder actions of `account` that may go up, oldest first; not those the server had better
/// not be told of yet. It has one time for a whole series, and moves it past every occurrence that
/// has come up, whichever was dismissed ([MS-OXORMDR] 3.1.4.6.2); snoozed, it is the same time for
/// all of them (3.1.4.7.2). While another one that is due wasn't dismissed, that would silence it
/// in Outlook, and on the owner's other computers. (Unless both are snoozed and it comes back no
/// sooner than this one does.) It goes when the last of them is answered.
fn sendable<'a>(s: &'a Session, account: &Account) -> Vec<&'a ReminderAction> {
    let now = s.now();
    let waits = s.mailbox.reminder_actions.iter().filter(|action| to_send(account, action, now));
    let list: Vec<(&ReminderAction, String)> = waits.map(|action| (action, series_of(s, action))).collect();
    if list.is_empty() {
        return Vec::new();
    }
    // (This is asked at every frame, and an answer may be held for a day: only the series that
    // wait are looked at, not everything that is due.)
    let of_them = |e: &Event| e.origin.account == account.id && list.iter().any(|(_, series)| *series == e.origin.id || *series == e.origin.series);
    // Those due now or soon that weren't dismissed: what each is, its series, and until when it rests.
    let mut open: Vec<(ReminderAction, String, Timestamp)> = Vec::new();
    for r in view::due_of(s, s.local_now().add_minutes(SOON), &of_them) {
        let Some(e) = s.mailbox.event(r.event) else { continue };
        let Ok(one) = action_for(s, r.event, Some(r.start)) else { continue };
        let kept = settled(s, r.event, r.start);
        if !kept.is_some_and(|kept| kept.action == ReminderDo::Dismiss) {
            open.push((one, asked_as(e), kept.map_or(0, |kept| kept.until)));
        }
    }
    let goes = |action: &ReminderAction, series: &str| {
        let silenced = |until: Timestamp| action.action == ReminderDo::Dismiss || until < action.until;
        !open.iter().any(|(one, of, until)| of == series && !one.same_reminder(action) && silenced(*until))
    };
    list.iter().filter(|(action, series)| goes(action, series)).map(|(action, _)| *action).collect()
}

/// How many reminder actions of `account` wait, how many may go now, and when the next of those
/// held back after a failure may (Unix seconds).
pub(crate) fn waiting(s: &Session, account: Id) -> (usize, usize, Option<Timestamp>) {
    let Some(owner) = s.mailbox.account(account).filter(|a| a.reminders_in_graph()) else { return (0, 0, None) };
    let now = s.now();
    let (mut total, mut due, mut next) = (0usize, 0usize, None::<Timestamp>);
    for action in sendable(s, owner) {
        total += 1;
        if action.retry_at <= now {
            due += 1;
        } else {
            next = Some(next.map_or(action.retry_at, |next| next.min(action.retry_at)));
        }
    }
    (total, due, next)
}

/// The reminder actions of `account` that go up now, oldest first, [`MAX_REMINDER_OPS`] at most.
pub(crate) fn upload(s: &Session, account: Id) -> Vec<ReminderAction> {
    let Some(owner) = s.mailbox.account(account).filter(|a| a.reminders_in_graph()) else { return Vec::new() };
    let now = s.now();
    sendable(s, owner).into_iter().filter(|action| action.retry_at <= now).take(MAX_REMINDER_OPS).cloned().collect()
}

/// What became of the reminder actions an upload carried ([`take_in`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemindersTaken {
    /// Told: the server took it, or no longer has the event, or not at that time (nothing to tell).
    pub told: usize,
    /// Given up: the server won't take it, or it was tried too often, or has nothing left to say.
    pub given_up: usize,
    /// To be tried again.
    pub failed: usize,
}

impl RemindersTaken {
    pub fn json(&self) -> Value {
        json!({"told": self.told, "givenUp": self.given_up, "failed": self.failed})
    }
}

/// Take in what `account`'s server made of the reminder actions an upload carried. An answer about
/// an action that isn't noted any more (the owner did something else with that reminder since)
/// changes nothing: what was noted since goes next. Whether anything changed is for the caller to
/// see in the mailbox.
pub(crate) fn take_in(s: &mut Session, account: Id, outcomes: &[ReminderOutcome]) -> RemindersTaken {
    let now = s.now();
    let mut taken = RemindersTaken::default();
    let list = &mut s.mailbox.reminder_actions;
    for outcome in outcomes.iter().take(MAX_REMINDER_OPS) {
        let mut outcome = outcome.clone();
        outcome.tidy();
        let Some(at) = list.iter().position(|action| action.account == account && action.same_action(&outcome.action)) else { continue };
        match outcome.result {
            EventResult::Done | EventResult::Gone => {
                list.remove(at);
                taken.told += 1;
            }
            EventResult::Refused | EventResult::Denied => {
                list.remove(at);
                taken.given_up += 1;
                log::info!("calendar: a reminder's {:?} wasn't taken by the server ({}), and is given up", outcome.action.action, outcome.error);
            }
            EventResult::Failed => {
                let Some(action) = list.get_mut(at) else { continue };
                action.failures = action.failures.saturating_add(1);
                action.retry_at = now.saturating_add(remote::wait_after(action.failures, outcome.retry_after));
                action.error.clone_from(&outcome.error);
                // (Tried too often, it goes below, and isn't one to be tried again.)
                taken.failed += usize::from(!action.stale(now));
            }
        }
    }
    // What has nothing left to say goes: a Snooze whose time came, what was tried too often.
    let before = list.len();
    list.retain(|action| !(action.account == account && action.stale(now)));
    taken.given_up = taken.given_up.saturating_add(before.saturating_sub(list.len()));
    taken
}

/// Keep that a reminder was dismissed or snoozed, in the place of what was kept of it before.
fn settle(s: &mut Session, settled: ReminderAction) {
    let list = &mut s.mailbox.reminders_settled;
    list.retain(|old| !old.same_reminder(&settled));
    list.push(settled);
    let extra = list.len().saturating_sub(MAX_REMINDERS_SETTLED);
    list.drain(..extra);
}

/// What is kept of the reminder of `event`'s occurrence that starts at `start` on this computer's
/// clock, when it was dismissed or snoozed where its server knows of it. Nothing for one at
/// another start: moved since, it has another reminder.
pub fn settled(s: &Session, event: Id, start: DateTime) -> Option<&ReminderAction> {
    let list = &s.mailbox.reminders_settled;
    let e = s.mailbox.event(event).filter(|e| list.iter().any(|kept| kept.account == e.origin.account))?;
    let begins = if e.all_day { DateTime::at_midnight(start.date).to_timestamp(0) } else { zoned::instant_at(start, &remote::offset_of(s)) };
    // (By about its start first: which reminder it is takes a look through the calendar, and so does
    // which of two instants the start is in the hour that the clocks show twice.)
    list.iter().find(|kept| {
        kept.account == e.origin.account
            && kept.start.abs_diff(begins) <= 7_200
            && action_for(s, event, Some(start)).is_ok_and(|asked| asked.start == kept.start && asked.same_reminder(kept))
    })
}

/// Whether that reminder rests now: it was dismissed, or its new time hasn't come.
pub fn rests(s: &Session, event: Id, start: DateTime) -> bool {
    settled(s, event, start).is_some_and(|kept| kept.action == ReminderDo::Dismiss || kept.until > s.now())
}

/// The occurrences that were put off, whose new time is still to come or came less than a day ago.
/// That may be long after their end, when nothing else looks at them any more. Of the events that
/// `of` says.
pub(super) fn put_off(s: &Session, of: &dyn Fn(&Event) -> bool) -> Vec<Occurrence> {
    let now = s.now();
    let coming = |kept: &ReminderAction| {
        kept.action == ReminderDo::Snooze && kept.until > now.saturating_sub(DAY) && kept.until < now.saturating_add(LOOKED_AHEAD * DAY)
    };
    occurrences_kept(s, coming, of)
}

/// The occurrences here of what is kept as dismissed or snoozed, where `which` says so of it and `of`
/// of its event.
fn occurrences_kept(s: &Session, which: impl Fn(&ReminderAction) -> bool, of: &dyn Fn(&Event) -> bool) -> Vec<Occurrence> {
    let here = remote::offset_of(s);
    let mut found: Vec<Occurrence> = Vec::new();
    let list: Vec<&ReminderAction> = s.mailbox.reminders_settled.iter().filter(|kept| which(kept)).collect();
    if list.is_empty() {
        return found;
    }
    for e in s.mailbox.events.values().filter(|e| of(e)) {
        let named = |kept: &ReminderAction, id: &str| !id.is_empty() && (id == kept.remote || id == kept.series);
        for kept in list.iter().filter(|kept| e.origin.account == kept.account && (named(kept, &e.origin.id) || named(kept, &e.origin.series))) {
            let day = if e.all_day { DateTime::from_timestamp(kept.start, 0).date } else { s.local(kept.start).date };
            found.extend(e.occurrences_in(day, day, &here).into_iter().filter(|o| settled(s, e.id, o.start) == Some(*kept)));
        }
    }
    found
}

/// What the server is asked by for when `e` reminds next: an occurrence that was changed on its own
/// is asked about as its series, which has the time for all of them ([MS-OXORMDR] 3.1.4.5.3).
fn asked_as(e: &Event) -> String {
    let series = clean_key(&e.origin.series);
    if e.recurrence.is_none() && !series.is_empty() { series } else { clean_key(&e.origin.id) }
}

/// The events and series of `account` whose reminders are due here and weren't dismissed here, each
/// with its calendar here and what the server calls it: the server is asked when each reminds next.
/// (Those put off too: they may have been dismissed in Outlook since. And those dismissed in
/// Outlook: what a server said, it may take back.)
pub(crate) fn to_ask(s: &Session, account: Id) -> Vec<(Id, String)> {
    let mut asked: Vec<(Id, String)> = Vec::new();
    if !s.mailbox.account(account).is_some_and(Account::reminders_in_graph) {
        return asked;
    }
    for r in view::all_due(s, s.local_now()) {
        let Some(e) = s.mailbox.event(r.event).filter(|e| e.origin.account == account) else { continue };
        let id = asked_as(e);
        let dismissed = || settled(s, r.event, r.start).is_some_and(|kept| kept.action == ReminderDo::Dismiss && !kept.heard);
        if asked.iter().any(|(_, have)| *have == id) || !told_to_server(s, r.event) || dismissed() {
            continue;
        }
        asked.push((e.calendar, id));
        if asked.len() >= MAX_REMINDER_ASKS {
            break;
        }
    }
    asked
}

/// When the reminder of `e`'s occurrence on `date`, which begins at `begins`, comes up if nothing is
/// done with it, as its server counts it: a whole day begins at midnight in the `zone` it was made
/// in. `None` without a reminder, or for a whole day of a zone nobody knows.
fn comes_up(e: &Event, date: Date, begins: Timestamp, zone: Option<Zone>) -> Option<Timestamp> {
    let begins = if e.all_day { zone?.instant(DateTime::at_midnight(date)) } else { begins };
    Some(begins.saturating_sub(i64::from(e.reminder_minutes?).saturating_mul(60)))
}

/// Take in when events of `account` remind next, as its server says. A server moves that time on
/// when a reminder is snoozed (to its new time) or, for a series, dismissed (to the next
/// occurrence's); so a reminder that is due here and came up before that time was dealt with:
/// - with the time at or past a later occurrence's own reminder, or further off than those are
///   looked for, it was dismissed;
/// - else it waits until that time.
///
/// Left as they are: what the owner dismissed here; what was done here since the server was asked,
/// or that it is yet to be told; one whose series had another occurrence answered here since it
/// came up, or put off to that very time, which may be what moved it; and an event with a change
/// that waits, or that went up since the server was asked, which the server's time isn't about. A
/// server that takes back what it said itself (the reminder was set
/// anew there), a Snooze or a dismissal, has it come up again. Nothing of any event changes.
/// Answers whether anything here did.
pub(crate) fn take_in_states(s: &mut Session, account: Id, states: &[ReminderState]) -> bool {
    if states.is_empty() || !s.mailbox.account(account).is_some_and(Account::reminders_in_graph) {
        return false;
    }
    let minute = |at: Timestamp| at.div_euclid(60);
    let (here, now) = (remote::offset_of(s), s.now());
    // Those that are due, and those that rest by the server's word: set to a later time there, such
    // a one may not be due yet and rests no more.
    let mut looked: Vec<(Id, DateTime, bool)> = view::all_due(s, s.local_now()).into_iter().map(|r| (r.event, r.start, true)).collect();
    for o in occurrences_kept(s, |kept| kept.account == account && kept.heard, &|_| true) {
        if !looked.iter().any(|(event, start, _)| (*event, *start) == (o.event, o.start)) {
            looked.push((o.event, o.start, false));
        }
    }
    // What is to be kept of each reminder, and whether it rests at all.
    let mut found: Vec<(ReminderAction, bool)> = Vec::new();
    for state in states.iter().take(MAX_REMINDER_ASKS).filter(|state| state.read_at > 0 && state.signal > 0) {
        let id = clean_key(&state.event);
        let zone = Zone::named(&state.zone);
        // The event, or the series with the occurrences of it that are events of their own here.
        let named = |e: &&Event| !id.is_empty() && (e.origin.id == id || e.origin.series == id) && asked_as(e) == id;
        let of_it: Vec<&Event> = s
            .mailbox
            .events
            .values()
            .map(|e| e.as_ref())
            .filter(|e| e.origin.account == account && !e.cancelled && named(e) && told_to_server(s, e.id))
            .collect();
        let about =
            |of: Id, remote: &str, series: &str, event: Id| of == account && (remote == id || series == id || of_it.iter().any(|e| e.id == event));
        let changing = s.mailbox.event_changes.iter().any(|change| about(change.account, &change.remote, &change.series, change.event))
            || s.mailbox
                .event_checks
                .iter()
                .any(|check| check.made >= state.read_at && about(check.account, &check.remote, &check.series, check.event));
        if changing {
            continue;
        }
        let repeats = of_it.iter().any(|e| e.recurrence.is_some() || !e.origin.series.is_empty());
        // What the owner did here with any of a series, and when.
        let done = s.mailbox.reminders_settled.iter().filter(|kept| repeats && kept.account == account && !kept.heard);
        let mine: Vec<&ReminderAction> = done.filter(|kept| series_of(s, kept) == id).collect();
        for (event, start, due) in &looked {
            let Some(e) = of_it.iter().find(|e| e.id == *event) else { continue };
            let Ok(mut action) = action_for(s, *event, Some(*start)) else { continue };
            let Some(came) = comes_up(e, start.date, action.start, zone) else { continue };
            let kept = s.mailbox.reminders_settled.iter().find(|kept| kept.same_reminder(&action) && kept.start == action.start);
            let own = kept.filter(|kept| !kept.heard);
            if own.is_some_and(|own| own.action == ReminderDo::Dismiss)
                || kept.is_some_and(|kept| kept.at >= state.read_at)
                || s.mailbox.reminder_actions.iter().any(|waits| waits.same_reminder(&action))
            {
                continue;
            }
            if minute(state.signal) <= minute(came) {
                // Nothing was done with it there, or not any more.
                if let Some(kept) = kept.filter(|kept| kept.heard && (kept.action == ReminderDo::Dismiss || kept.until > now)) {
                    found.push((kept.clone(), false));
                }
                continue;
            }
            if !due {
                continue;
            }
            // The time moved for another occurrence that was answered here, as far as anybody knows.
            // (Or is what one was put off to before this one came up, should a server keep it.)
            let moved = |other: &&ReminderAction| {
                (other.at >= came || (other.until != 0 && minute(other.until) == minute(state.signal))) && !other.same_reminder(&action)
            };
            if mine.iter().any(moved) {
                continue;
            }
            // When the next one after it comes up. (A day more than is looked for: a night the
            // clocks change may put it off by an hour.)
            let ups = |other: &&Event| -> Vec<Timestamp> {
                let ahead = other.occurrences_in(start.date, start.date.add_days(LOOKED_AHEAD + 1), &here);
                let begins = |o: &Occurrence| match other.recurrence {
                    Some(_) => remote::occurrence_instant(other, o.day, &here),
                    None => other.instants(&here).0,
                };
                ahead.iter().filter_map(|o| comes_up(other, o.start.date, begins(o), zone)).collect()
            };
            let next = of_it.iter().flat_map(ups).filter(|next| minute(*next) > minute(came)).min();
            // Of one the owner put off here, the time they gave it says nothing new, nor does an older
            // one, nor the next one's own where that comes first: the server has the earlier of the
            // two ([MS-OXORMDR] 3.1.4.7.2).
            let nothing_new = |own: &ReminderAction| {
                minute(state.signal) == minute(own.until)
                    || (state.signal <= now && minute(state.signal) < minute(own.until))
                    || next.is_some_and(|next| minute(next) <= minute(state.signal) && next <= own.until)
            };
            if own.is_some_and(nothing_new) {
                continue;
            }
            // (A server that keeps no seconds says the same time.)
            let signal = kept.map(|kept| kept.until).filter(|until| minute(*until) == minute(state.signal)).unwrap_or(state.signal);
            let far = repeats && state.signal >= came.saturating_add(LOOKED_AHEAD * DAY);
            let passed = far || next.is_some_and(|next| minute(next) <= minute(state.signal));
            (action.action, action.until) = if passed { (ReminderDo::Dismiss, 0) } else { (ReminderDo::Snooze, signal) };
            (action.at, action.heard) = (state.read_at, true);
            if !kept.is_some_and(|kept| kept.heard && kept.action == action.action && kept.until == action.until) {
                found.push((action, true));
            }
        }
    }
    let changed = !found.is_empty();
    for (action, rests) in found {
        if rests {
            settle(s, action);
        } else {
            s.mailbox.reminders_settled.retain(|kept| *kept != action);
        }
    }
    changed
}

#[cfg(test)]
#[path = "calendar_reminders_back_tests.rs"]
mod back_tests;
#[cfg(test)]
#[path = "calendar_reminders_tests.rs"]
mod tests;
