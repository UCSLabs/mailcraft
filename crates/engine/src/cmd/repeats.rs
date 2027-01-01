// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Events of calendar documents that repeat in a way that can't be kept: what the owner is told of
//! them, in the same words wherever they come from.

use std::collections::HashMap;

use mailcraft_i18n::Text;
use mailcraft_model::Event;
use mailcraft_time::Date;

/// Most titles named in one line.
const MAX_NAMED: usize = 3;
/// Longest title in it, in characters.
const MAX_TITLE: usize = 255;

/// The titles of such events: those that are here on the first day only, and on some of their days.
#[derive(Default)]
pub(crate) struct Short {
    first: Titles,
    some: Titles,
}

#[derive(Default)]
struct Titles {
    named: Vec<String>,
    more: bool,
}

impl Titles {
    fn add(&mut self, title: &str) {
        if self.named.len() < MAX_NAMED {
            let untitled = || said!("(No title)").to_string();
            self.named.push(mailcraft_names::incoming(title, MAX_TITLE).unwrap_or_else(untitled));
        } else {
            self.more = true;
        }
    }

    fn joined(&self) -> Option<String> {
        let more = if self.more { ", ..." } else { "" };
        (!self.named.is_empty()).then(|| format!("{}{more}", self.named.join(", ")))
    }
}

impl Short {
    /// Counts `event` in when it isn't here on all its days.
    pub(crate) fn add(&mut self, event: &Event) {
        if event.first_only {
            self.first.add(&event.title);
        } else if event.recurrence.as_ref().is_some_and(|rule| rule.partly) {
            self.some.add(&event.title);
        }
    }

    /// [`add`](Self::add) for what a server or the web brings by itself: not for a series that was
    /// over before yesterday (its last day is in `ends`, [`mailcraft_ical::IcsFile::ends`], or its own
    /// rule), of which no day to come is missing.
    pub(crate) fn add_unless_over(&mut self, event: &Event, ends: &HashMap<String, Date>, today: Date) {
        let last = if event.first_only { ends.get(&event.uid).copied() } else { event.recurrence.as_ref().and_then(|rule| rule.until) };
        // (A day more: an `UNTIL` in UTC may be the next day here.)
        if last.is_none_or(|last| last.add_days(1) >= today) {
            self.add(event);
        }
    }

    /// What the owner is told, a line for each of the two.
    pub(crate) fn lines(&self) -> Vec<String> {
        self.first.joined().map(on_first).into_iter().chain(self.some.joined().map(on_some)).map(|line| line.to_string()).collect()
    }
}

fn on_first(titles: String) -> Text {
    said!("{titles}: shown on the first day only. How it repeats can't be kept.", titles)
}

fn on_some(titles: String) -> Text {
    said!("{titles}: shown on some of its days only. How it repeats can't be kept.", titles)
}

/// A line of an answer's `messages`, which are in English, for the window to say in its language:
/// one that [`Short::lines`] wrote as the text it was made from, any other as it is.
pub fn said_again(line: &str) -> Text {
    let titles = |text: fn(String) -> Text| line.strip_suffix(text(String::new()).to_string().as_str()).map(|titles| text(titles.to_string()));
    titles(on_first).or_else(|| titles(on_some)).unwrap_or_else(|| Text::verbatim(line))
}

/// Whether `event`, which came again, is `here` as it is, so that nothing new is to be said of it.
/// (Not looked at: where it comes from, which may have another mark for the same event.)
pub(crate) fn known(here: &Event, event: &Event) -> bool {
    *here == Event { id: here.id, origin: here.origin.clone(), ..event.clone() }
}
