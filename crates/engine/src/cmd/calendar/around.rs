// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What else is on the calendar around an event that isn't put there yet: for an invitation
//! (`calendar.invitation`) and for a calendar file (`calendar.readFile`).

use mailcraft_model::{Occurrence, ShowAs};
use mailcraft_time::{Date, DateTime};
use serde_json::{Value, json};

use crate::Session;

/// How much is listed of what is on at the same time, and of the day.
const MAX_CONFLICTS: usize = 20;
const MAX_DAY: usize = 40;

/// What is on in the calendars that are shown, on the days of an event and the day before it.
pub(super) struct Around {
    event: (DateTime, DateTime),
    pub(super) all: Vec<Occurrence>,
}

impl Around {
    /// (`event`: when it starts and ends.)
    pub(super) fn of(s: &Session, event: (DateTime, DateTime)) -> Around {
        let (first, last) = (event.0.date, event.1.date.max(event.0.date));
        let last = if first.days_until(last) > 31 { first.add_days(31) } else { last };
        Around { event, all: super::occurrences(s, first.add_days(-1), last) }
    }

    /// The first few of those that `wanted` takes, listed.
    pub(super) fn listed<'a>(&'a self, s: &Session, wanted: impl Fn(&Occurrence) -> bool + 'a) -> Vec<Value> {
        self.all.iter().filter(|o| wanted(o)).filter_map(|o| listed(s, o)).take(MAX_CONFLICTS).collect()
    }

    /// The first few that are on at the same time as the event, of those that `wanted` takes: not what
    /// is shown as free.
    pub(super) fn at_the_same_time(&self, s: &Session, wanted: impl Fn(&Occurrence) -> bool) -> Vec<Value> {
        let taken = |o: &Occurrence| s.mailbox.event(o.event).is_some_and(|other| other.show_as != ShowAs::Free);
        self.listed(s, |o| self.conflicts(o) && wanted(o) && taken(o))
    }

    /// Whether `o` is on at the same time as the event.
    fn conflicts(&self, o: &Occurrence) -> bool {
        o.start < self.event.1 && o.end > self.event.0
    }

    /// The day `first`, with what of it is the event itself marked so.
    pub(super) fn day(&self, s: &Session, first: Date, itself: impl Fn(&Occurrence) -> bool) -> Vec<Value> {
        self.all
            .iter()
            .filter(|o| o.start.date <= first && o.end.date >= first && (o.end > DateTime::at_midnight(first) || o.start.date == first))
            .filter_map(|o| {
                let mut one = listed(s, o)?;
                one["self"] = json!(itself(o));
                Some(one)
            })
            .take(MAX_DAY)
            .collect()
    }
}

fn listed(s: &Session, o: &Occurrence) -> Option<Value> {
    let other = s.mailbox.event(o.event)?;
    Some(json!({"id": other.id, "title": other.title, "start": o.start.iso(), "end": o.end.iso(), "allDay": other.all_day, "showAs": other.show_as}))
}
