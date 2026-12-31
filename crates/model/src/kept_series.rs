// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Which series a server can keep as they are: asked before one is offered its calendar, and by what
//! says the rule to the server, which refuses the others.

use mailcraft_time::{Date, Weekday, Zone};

use crate::zoned::OffsetAt;
use crate::{Event, Freq, Recurrence};

/// The servers that keep a series by a rule of Outlook's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeriesServer {
    /// Microsoft 365, through Graph.
    Microsoft,
    /// An Exchange server, through its web services.
    Exchange,
}

impl SeriesServer {
    /// The most occurrences a series is told to have.
    fn most(self) -> u32 {
        match self {
            SeriesServer::Microsoft => 9_999,
            SeriesServer::Exchange => 999,
        }
    }

    /// The name the server knows a zone by: the one Windows has for it, else, for Microsoft 365,
    /// its name in the IANA database, which Graph takes for most zones. `None` for one it has no
    /// name for, as an offset.
    pub fn zone_name(self, zone: Zone) -> Option<String> {
        match (zone.windows_name(), self) {
            (Some(windows), _) => Some(windows.to_string()),
            (None, SeriesServer::Microsoft) => Some(zone.id()).filter(|id| id.contains('/')),
            (None, SeriesServer::Exchange) => None,
        }
    }
}

/// The most days, weeks, months or years between two occurrences.
const MAX_INTERVAL: u32 = 999;

impl Recurrence {
    /// Whether a series from `first` can be said to `server` as it is.
    pub fn kept_by(&self, first: Date, server: SeriesServer) -> bool {
        // (0 reads as 1. A range ends one way: by a count, or by a day.)
        let interval = self.interval.max(1);
        let ends = self.count.is_none_or(|count| self.until.is_none() && (1..=server.most()).contains(&count));
        if interval > MAX_INTERVAL || !ends || !self.as_outlook_counts(first) {
            return false;
        }
        // One weekday, counted first to fourth or last (a fifth has no name).
        let one_day = self.by_day.iter().all(|day| self.by_day.first() == Some(day));
        let named = self.nth.filter(|nth| *nth != 0).is_none_or(|nth| one_day && matches!(nth, 1..=4 | -1));
        match (self.freq, server) {
            // ("Every weekday" is said as a week with those days in it.)
            (Freq::Daily, _) => self.by_day.is_empty() || interval == 1,
            (Freq::Weekly, SeriesServer::Microsoft) => true,
            // The schema's oldest versions can't say which day the weeks are counted from: a server
            // counts them from Sunday, and what comes back is read as weeks from Monday. Every
            // other week on a Sunday and another day would fall on other days by one of the two.
            (Freq::Weekly, SeriesServer::Exchange) => [Weekday::Sun, Weekday::Mon].iter().all(|day| self.same_weeks(Some(first), *day)),
            // (Exchange's yearly patterns have no interval.)
            (Freq::Yearly, SeriesServer::Exchange) => named && interval == 1,
            (Freq::Monthly | Freq::Yearly, _) => named,
        }
    }
}

impl Event {
    /// Whether `server` can keep the series as it is, in a calendar shown in `here`: its rule, and the
    /// zone by whose clock it repeats. (So for an event that happens once.)
    pub fn series_kept_by(&self, here: OffsetAt, server: SeriesServer) -> bool {
        let Some(rule) = &self.recurrence else { return true };
        let first = self.first_day(here);
        // (One that ends before it starts has no days: a server would give it its first.)
        rule.until.is_none_or(|until| until >= first)
            && rule.kept_by(first, server)
            && self.zone().is_none_or(|zone| server.zone_name(zone).is_some())
    }
}
