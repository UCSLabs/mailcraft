// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! An iCalendar file whose events and to-dos are here already, as when a calendar that was saved from
//! MailCraft comes back (#3658): which of those here an item of the file is, and what the one here
//! keeps when the file's replaces it.

use std::collections::{HashMap, HashSet, VecDeque};

use mailcraft_model::{Event, Id, Mailbox, Task};
use mailcraft_time::Timestamp;

use crate::Session;
use crate::cmd::calendar::{same_organizer, tidy_imported, tidy_title};

/// Whether an import may replace `event`: one of this computer, and not a copy of a calendar on the
/// web (the next refresh would take the import away).
pub(crate) fn replaceable(mailbox: &Mailbox, event: &Event) -> bool {
    event.origin.is_local() && mailbox.calendar(event.calendar).is_none_or(|calendar| !calendar.is_subscribed())
}

/// `have` as a file saved now would give it back: what a file says of it that differs from this is
/// new, and what is as this has it only came back the way a file says it (a series with the zone of
/// the calendar, starting on the first day it has).
fn as_saved(s: &Session, have: &Event, offset_at: &dyn Fn(Timestamp) -> i32) -> Event {
    let opts = mailcraft_ical::WriteOptions { method: String::new(), now: s.now() };
    let text = mailcraft_ical::write_in(&[have], &[], &opts, Some(s.zone()));
    let saved = mailcraft_ical::parse(&text, offset_at).events.into_iter().next();
    tidy_imported(saved.unwrap_or_else(|| have.clone()), offset_at)
}

/// The event here that `e`, as a file has it, was saved from, when that has no `UID` of its own.
/// The one it was saved with says its number, which in another mailbox is another event's: so it is
/// the same one only with the same title, at the same time.
pub(crate) fn saved_event(s: &Session, e: &Event, offset_at: &dyn Fn(Timestamp) -> i32) -> Option<Id> {
    let have = s.mailbox.event(mailcraft_ical::unnamed_event(&e.uid)?)?;
    let same = have.uid.is_empty() && replaceable(&s.mailbox, have) && same_organizer(have, e) && have.all_day == e.all_day && {
        let was = as_saved(s, have, offset_at);
        was.title == e.title && was.instants(offset_at).0 == e.instants(offset_at).0
    };
    same.then_some(have.id)
}

/// The title of an event whose `UID` was made of its number, which another mailbox gives to another
/// event: with the same `UID` it is the same one only with the same title. Empty for any other.
pub(crate) fn numbered_title(e: &Event) -> String {
    // (A changed day of a series has the series' and its day: `<uid>#<day>`.)
    let uid = e.uid.split_once('#').map_or(e.uid.as_str(), |(series, _)| series);
    mailcraft_ical::unnamed_event(uid).map_or_else(String::new, |_| tidy_title(&as_written(&e.title)))
}

fn take<T: PartialEq>(out: &mut T, new: T, was: &T) {
    if new != *was {
        *out = new;
    }
}

/// `have` with what `e`, out of a file, says of it that is new. What no such file says stays.
pub(crate) fn replaced(s: &Session, have: &Event, e: Event, offset_at: &dyn Fn(Timestamp) -> i32) -> Event {
    let was = as_saved(s, have, offset_at);
    let when = |e: &Event| {
        let zones = (e.start_zone.clone(), e.end_zone.clone(), e.start_repeated, e.end_repeated);
        (e.start, e.end, e.all_day, zones, e.recurrence.clone(), e.exceptions.clone(), e.first_only)
    };
    let mut out = have.clone();
    // (A changed day saved as an event of its own no longer says what instant its series has it at:
    // the one here does.)
    out.origin.original = e.origin.original.or(have.origin.original);
    if when(&e) != when(&was) {
        // (Another time that was proposed was for the time it had.)
        if (e.start, e.end) != (have.start, have.end) {
            out.proposals.clear();
        }
        (out.start, out.end, out.all_day) = (e.start, e.end, e.all_day);
        (out.start_zone, out.end_zone) = (e.start_zone, e.end_zone);
        (out.start_repeated, out.end_repeated) = (e.start_repeated, e.end_repeated);
        (out.recurrence, out.exceptions, out.first_only) = (e.recurrence, e.exceptions, e.first_only);
    }
    take(&mut out.title, e.title, &was.title);
    take(&mut out.location, e.location, &was.location);
    take(&mut out.description, e.description, &was.description);
    take(&mut out.organizer, e.organizer, &was.organizer);
    take(&mut out.attendees, e.attendees, &was.attendees);
    take(&mut out.reminder_minutes, e.reminder_minutes, &was.reminder_minutes);
    take(&mut out.show_as, e.show_as, &was.show_as);
    take(&mut out.categories, e.categories, &was.categories);
    take(&mut out.private, e.private, &was.private);
    take(&mut out.cancelled, e.cancelled, &was.cancelled);
    take(&mut out.importance, e.importance, &was.importance);
    take(&mut out.response_options, e.response_options, &was.response_options);
    take(&mut out.online, e.online, &was.online);
    out
}

/// The to-dos of this computer that those of a file can be, each one at most once: a file may have
/// several with one `UID`.
pub(crate) struct Tasks {
    by_uid: HashMap<String, VecDeque<Id>>,
    taken: HashSet<Id>,
}

impl Tasks {
    pub(crate) fn of(mailbox: &Mailbox) -> Self {
        let mut by_uid: HashMap<String, VecDeque<Id>> = HashMap::new();
        for t in mailbox.tasks.values().filter(|t| !t.uid.is_empty() && t.origin.is_local()) {
            by_uid.entry(t.uid.clone()).or_default().push_back(t.id);
        }
        Tasks { by_uid, taken: HashSet::new() }
    }

    /// The one here that `t` was saved from ([`saved_event`]: the same title, due the same day), or
    /// else one with its `UID`: the one most like it, and for a `UID` made of a number, which
    /// another mailbox gives to something else, only one with the same title.
    fn find(&mut self, mailbox: &Mailbox, t: &Task) -> Option<Id> {
        let number = mailcraft_ical::unnamed_task(&t.uid);
        let title = as_written(&t.title);
        let titled = |have: &Task| as_written(&have.title) == title;
        let saved =
            number.and_then(|id| mailbox.task(id)).filter(|have| have.uid.is_empty() && have.origin.is_local() && have.due == t.due && titled(have));
        let id = match saved.map(|have| have.id).filter(|id| !self.taken.contains(id)) {
            Some(id) => id,
            None => {
                let named = self.by_uid.get_mut(&t.uid)?;
                let is = |id: &Id, due: bool| mailbox.task(*id).is_some_and(|have| titled(have) && (!due || have.due == t.due));
                let like = named.iter().position(|id| is(id, true)).or_else(|| named.iter().position(|id| is(id, false)));
                named.remove(like.or(number.is_none().then_some(0))?)?
            }
        };
        self.taken.insert(id);
        Some(id)
    }

    /// Put `t`, out of a file, in the place of the one here that it is, or beside the others. Its
    /// number, and whether it was here already.
    pub(crate) fn put(&mut self, mailbox: &mut Mailbox, t: Task) -> (Id, bool) {
        if let Some(id) = self.find(mailbox, &t)
            && let Ok(have) = mailbox.task_mut(id)
        {
            replace(have, t);
            return (id, true);
        }
        (mailbox.add_task(Task { id: 0, ..t }), false)
    }
}

/// `have` as the file has it, but for what no file says: the message it stands for, how it repeats,
/// that the owner keeps it here.
fn replace(have: &mut Task, t: Task) {
    // What was done since stays done. One that stands for a message, or that repeats, is done by
    // `tasks.complete` alone, which marks the message and makes the next one.
    if have.completed.is_none() && have.message.is_none() && have.repeat.is_none() {
        have.completed = t.completed;
    }
    // (One that repeats has a due date. Another one moves this to-do, as by hand, and not its series.)
    if t.due.is_some() || have.repeat.is_none() {
        have.due = t.due;
    }
    have.title = t.title;
    have.notes = t.notes;
    have.start = t.start;
    have.importance = t.importance;
    have.categories = t.categories;
    if have.reminder != t.reminder {
        have.reminder = t.reminder;
        // (The time that the clocks skipped was the other reminder's.)
        if let Some(series) = &mut have.repeat {
            series.remind_at = None;
        }
    }
}

/// A title as a file gives it back: every line break the same, and without the characters that
/// aren't written.
fn as_written(title: &str) -> String {
    title.replace("\r\n", "\n").replace('\r', "\n").replace(|c: char| c.is_control() && !matches!(c, '\t' | '\n'), "")
}
