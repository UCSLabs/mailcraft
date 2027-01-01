// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! In conversation view, reading a reply reads the earlier messages it carries under its own text:
//! they are marked read with it, so that the conversation doesn't stay unread for mail the owner
//! has just read (#3650). The reading pane shows one message, so a message of the conversation is taken as
//! read only when the one shown answers it and quotes its text whole, word for word but for links: an answer
//! beside it and one that is newer stay unread until they are opened. So do an invitation, which
//! waits for an answer, and one the owner marked unread. A reply leaves out the files and may leave
//! out the pictures of what it quotes: a message is read with it all the same.

use std::collections::HashSet;
use std::hash::{Hash, Hasher};

use mailcraft_model::shown::ShownBudget;
use mailcraft_model::{Id, Message};
use mailcraft_time::DateTime;

use crate::{Session, SortBy};

/// The most messages of a conversation looked at for one opened, the newest first.
const MOST: usize = 50;

/// The largest message looked at, and the most read for one opened, in bytes of text and HTML:
/// past them a message stays unread.
const LARGEST: u64 = 2 << 20;
const MOST_READ: u64 = 8 << 20;

/// No message is begun on, nor another place in one, past this long, however their senders wrote
/// them.
#[cfg(not(target_arch = "wasm32"))]
const LONGEST: std::time::Duration = std::time::Duration::from_millis(500);

/// The most messages that wait for texts at once: more than the window opens windows. (An agent may
/// open any number, and closes none.)
const WAITING: usize = 20;

/// The message marked read by opening it, while texts are still to come from the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Waiting {
    pub(crate) shown: Id,
    /// Those whose text is to come: of it, or of earlier messages of its conversation.
    pub(super) texts: Vec<Id>,
    /// Opened in a window of its own, which shows it with the reading pane off too.
    pub(crate) window: bool,
}

/// What is marked read now that `id`, unread, is: it, and the earlier messages it carries.
/// `window`: it is opened in a window of its own.
pub(crate) fn read_now(s: &mut Session, id: Id, window: bool) -> Vec<Id> {
    let mut read = vec![id];
    read.extend(read_with(s, id, window));
    read
}

/// The earlier messages read with those opened, now that a text waited for has come from the
/// server, while the one that carries them is still shown, selected or in a window of its own, and
/// File › Options still marks it.
pub(crate) fn arrived(s: &mut Session) -> Vec<Id> {
    let mut read: Vec<Id> = Vec::new();
    #[cfg(not(target_arch = "wasm32"))]
    let started = std::time::Instant::now();
    for waiting in std::mem::take(&mut s.read_along) {
        // (Several windows may wait for the same text: the rest is for the next command.)
        #[cfg(not(target_arch = "wasm32"))]
        if started.elapsed() >= LONGEST {
            s.read_along.push(waiting);
            continue;
        }
        for id in arrived_for(s, waiting) {
            if !read.contains(&id) {
                read.push(id);
            }
        }
    }
    read
}

fn arrived_for(s: &mut Session, waiting: Waiting) -> Vec<Id> {
    let (id, window) = (waiting.shown, waiting.window);
    let shown = window || (s.sel.messages == [id] && s.view.reading_pane != crate::session::Pane::Off);
    if !shown || !s.prefs.mark_read_on_open || s.mailbox.message(id).is_none() {
        return Vec::new();
    }
    // (Away in the calendar, say, or with the list arranged otherwise for a while, it is looked at when
    // the mail is back in view as conversations.)
    let away = (!window && s.view.module != crate::session::Module::Mail) || !as_conversations(s);
    if away || waiting.texts.iter().all(|x| s.mailbox.message(*x).is_some_and(|m| m.unfetched)) {
        s.read_along.push(waiting);
        return Vec::new();
    }
    read_with(s, id, window)
}

/// Whether the list groups mail in conversations: only arranged by date.
fn as_conversations(s: &Session) -> bool {
    s.view.conversations && s.view.sort == SortBy::Date
}

/// Notes what is waited for, the oldest let go of past [`WAITING`].
fn wait(s: &mut Session, waiting: Waiting) {
    if let Some(has) = s.read_along.iter_mut().find(|w| w.shown == waiting.shown) {
        *has = Waiting { window: has.window || waiting.window, ..waiting };
        return;
    }
    if s.read_along.len() >= WAITING {
        s.read_along.remove(0);
    }
    s.read_along.push(waiting);
}

/// The unread messages of the conversation of `id` that are read with it. Notes those whose text
/// is still to come ([`Session::read_along`]).
fn read_with(s: &mut Session, id: Id, window: bool) -> Vec<Id> {
    if !as_conversations(s) {
        return Vec::new();
    }
    let Some(shown) = s.mailbox.message(id) else { return Vec::new() };
    let date = shown.date;
    if shown.unfetched {
        // (What it answers may only be known once it is here.)
        wait(s, Waiting { shown: id, texts: vec![id], window });
        return Vec::new();
    }
    // (The browser has no clock here: the bounds on size are what holds there.)
    #[cfg(not(target_arch = "wasm32"))]
    let started = std::time::Instant::now();
    #[cfg(not(target_arch = "wasm32"))]
    let out_of_time = || started.elapsed() >= LONGEST;
    #[cfg(target_arch = "wasm32")]
    let out_of_time = || false;
    let answers: HashSet<String> = shown.references.iter().chain(std::iter::once(&shown.in_reply_to)).cloned().collect();
    let conversation = s.conversation(id);
    let earlier: Vec<Id> = conversation
        .iter()
        .rev()
        .copied()
        .take_while(|_| !out_of_time())
        .filter(|x| *x != id && !s.kept_unread.contains(x))
        .filter(|x| s.mailbox.message(*x).is_some_and(|m| m.date <= date && may_be_read_with(m) && answers.contains(&m.message_id)))
        .take(MOST)
        .collect();
    if earlier.is_empty() {
        return Vec::new();
    }
    let texts: Vec<Id> = earlier.iter().copied().filter(|x| s.mailbox.message(*x).is_some_and(|m| m.unfetched)).collect();
    if !texts.is_empty() {
        wait(s, Waiting { shown: id, texts, window });
    }
    let mut budget = ShownBudget { work: MOST_READ, out_of_time: &out_of_time };
    let mut left = MOST_READ;
    let Some(page) = whole(s, id, &mut left).and_then(|m| Page::of(&m, &mut budget)) else { return Vec::new() };
    earlier.into_iter().filter(|x| !out_of_time() && whole(s, *x, &mut left).is_some_and(|m| page.carries(&m, &mut budget))).collect()
}

/// Whether `m` may be read by way of another: not one that is sent or written here, nor one that
/// comes back by itself, nor an invitation.
fn may_be_read_with(m: &Message) -> bool {
    !m.read
        && !m.draft
        && !m.sending
        && !m.sealed_draft
        && m.snooze.is_none()
        && !m.message_id.is_empty()
        && !m.attachments.iter().any(crate::session::is_calendar_part)
}

/// Message `id` with its text and HTML in memory, when all of it is here and it is no larger than
/// what is `left` to read.
fn whole(s: &Session, id: Id, left: &mut u64) -> Option<std::sync::Arc<Message>> {
    let m = s.mailbox.message(id)?;
    if m.unfetched || m.incomplete || m.not_downloaded > 0 || m.parts_sealed || m.parts_cut || m.stale {
        return None;
    }
    let here = m.body.text.len().saturating_add(m.body.html.as_ref().map_or(0, String::len));
    let size = m.kept.as_ref().map_or(0, |k| k.len()).saturating_add(here as u64);
    if size > LARGEST {
        return None;
    }
    *left = left.checked_sub(size)?;
    // (A body that couldn't be read says so in its place.)
    s.loaded_message_where(id, |_| false).ok().filter(|m| !m.body_is_kept() && !m.kept.as_deref().is_some_and(|k| k.failed))
}

/// The most words, right above a quote, that are looked at for who wrote it, and the most a
/// sender's name may have.
const ABOVE: usize = 5_000;
const NAME: usize = 40;

/// The most places of one message where the same words are looked at, and of those that lines may
/// lead a quote above, the most where these are read.
const LOOKED: usize = 1_000;
const PLACES: usize = 4;

/// The most words between those lines and the quote: a warning a server put above it (`You don't
/// often get email from…`), or the rest of a long subject.
const BETWEEN: usize = 60;

/// The message shown: what it says, with what stands in square brackets and without.
struct Page {
    texts: [Text; 2],
}

impl Page {
    fn of(m: &Message, budget: &mut ShownBudget<'_>) -> Option<Page> {
        let shown = m.shown_within(budget).filter(|s| s.withheld.is_none())?;
        // (Without: a program may write the name of a picture it leaves out as `[logo]`.)
        Some(Page { texts: [Text::of(&shown.text, picture_left_out), Text::of(&shown.text, |_| true)] })
    }

    /// Whether all the text of `m`, which it answers, is quoted in it: whole lines, right under the
    /// lines that name its sender and when it was sent.
    fn carries(&self, m: &Message, budget: &mut ShownBudget<'_>) -> bool {
        if (budget.out_of_time)() {
            return false;
        }
        let Some(shown) = m.shown_within(budget).filter(|s| s.withheld.is_none()) else { return false };
        let who = [&m.from.email, &m.from.name].map(|who| words(who));
        // (By what is the same in any time zone: the year, with four figures or two, and the
        // minute, but for the zones half an hour off. Which message of its sender it is, and that
        // it isn't another's to them, is told by the minute; a program may round it.)
        let at = |seconds: i64| DateTime::from_timestamp(m.date.saturating_add(seconds), 0);
        let years = [-86_400, 86_400].map(|s| i64::from(at(s).date.year));
        let minutes = [-60, 0, 60, 1_740, 1_800, 1_860].map(|s| i64::from(at(s).minute));
        let is_year =
            |w: u64| figure(w).is_some_and(|(many, n)| years.iter().any(|y| (many == 4 && n == *y) || (many == 2 && n == y.rem_euclid(100))));
        let days = [-86_400, 0, 86_400].map(|s| (i64::from(at(s).date.month), i64::from(at(s).date.day)));
        let is_day = |month: i64, day: i64| days.contains(&(month, day));
        let is_time = |hour: u64, minute: u64| {
            figure(hour).is_some_and(|(many, h)| many <= 2 && h <= 24) && figure(minute).is_some_and(|(many, m)| many == 2 && minutes.contains(&m))
        };
        let marks = ["h", "uhr", "時", "时", "點", "点", "시"].map(word_of);
        let named = |above: &[u64]| {
            // (Figures one after the other: a time, a date, or both.)
            let mut end = 0usize;
            let timed = above.chunk_by(|a, b| figure(*a).is_some() && figure(*b).is_some()).any(|run| {
                // (A day a few words before it, the month's name between: `16 de enero de 2024`.)
                let words = above.get(end.saturating_sub(4)..end).unwrap_or_default();
                let after_day = words.iter().any(|w| figure(*w).is_some_and(|(many, n)| many <= 2 && (1..=31).contains(&n)));
                end = end.saturating_add(run.len());
                matches!(run.get(date_of(run, after_day, is_year, is_day)..), Some([h, m, ..]) if is_time(*h, *m))
            }) || above.windows(3).any(|w| matches!(w, [h, mark, m] if marks.contains(mark) && is_time(*h, *m)));
            timed
                && above.iter().any(|w| is_year(*w))
                && who.iter().any(|who| !who.is_empty() && who.len() <= NAME && who.iter().all(|w| above.contains(w)))
        };
        let quoted = |text: &str| {
            let quoted = Text::of(text, picture_left_out).words;
            self.texts.iter().any(|text| {
                let places = places(&text.words, &quoted).into_iter().take(LOOKED).take_while(|_| !(budget.out_of_time)());
                places.filter_map(|at| text.above(at, quoted.len())).take(PLACES).any(named)
            })
        };
        quoted(&shown.text) || without_signature(&shown.text, m.body.html.is_some()).is_some_and(quoted)
    }
}

/// A text by its words, and the lines that have any.
struct Text {
    words: Vec<u64>,
    lines: Vec<Line>,
}

struct Line {
    /// The first of its words.
    first: usize,
    /// Whether an empty line is above it.
    apart: bool,
    /// Whether it may be the last line above a quote: it ends with a colon (`Xenia wrote:`), or
    /// begins with a word or a few and one (`Subject: Shelves`).
    leads: bool,
}

impl Text {
    /// `text` without what is in square brackets, of a few words, that `left_out` says so of.
    fn of(text: &str, left_out: impl Fn(&str) -> bool) -> Text {
        let mut bare = String::with_capacity(text.len());
        let mut rest = text;
        while let Some((before, after)) = rest.split_once('[') {
            bare.push_str(before);
            bare.push(' ');
            let end = after.find(['[', ']']).filter(|end| *end <= BRACKETED && after.get(*end..).is_some_and(|a| a.starts_with(']')));
            let bracketed = end.and_then(|end| Some((after.get(..end)?, after.get(end.checked_add(1)?..)?)));
            rest = bracketed.filter(|(within, _)| left_out(within)).map_or(after, |(_, beyond)| beyond);
        }
        bare.push_str(rest);
        let (mut found, mut lines, mut apart) = (Vec::new(), Vec::new(), true);
        for line in bare.lines() {
            let first = found.len();
            add_words(line, &mut found);
            if found.len() == first {
                apart = true;
                continue;
            }
            lines.push(Line { first, apart, leads: leads(line) });
            apart = false;
        }
        Text { words: found, lines }
    }

    /// The words of the lines that may lead a quote above the `many` at `at`, when those are whole
    /// lines.
    fn above(&self, at: usize, many: usize) -> Option<&[u64]> {
        let line = self.lines.binary_search_by_key(&at, |l| l.first).ok()?;
        let end = at.checked_add(many)?;
        if end != self.words.len() && self.lines.binary_search_by_key(&end, |l| l.first).is_err() {
            return None;
        }
        let above = self.lines.get(..line)?;
        let last = above.iter().rposition(|l| l.leads || at.saturating_sub(l.first) > BETWEEN)?;
        let above = above.get(..=last).filter(|a| a.last().is_some_and(|l| l.leads))?;
        // Up to an empty line, but for one between two lines of a header (`From: …`, `Sent: …`).
        let mut first = above.last()?.first;
        for (i, line) in above.iter().enumerate().rev() {
            first = line.first;
            let header = i.checked_sub(1).and_then(|i| above.get(i)).is_some_and(|l| l.leads);
            if (line.apart && !header) || at.saturating_sub(first) > ABOVE {
                break;
            }
        }
        self.words.get(first.max(at.saturating_sub(ABOVE))..at)
    }
}

/// Whether `line` may be the last one above a quote ([`Line::leads`]).
fn leads(line: &str) -> bool {
    let line = line.trim();
    let colon = |c: char| matches!(c, ':' | '：');
    line.ends_with(colon)
        || line.find(colon).and_then(|at| line.split_at_checked(at)).is_some_and(|(label, rest)| {
            // (No space after the wide one, in Chinese and Japanese.)
            let spaced = rest.starts_with('：') || rest.chars().nth(1).is_some_and(char::is_whitespace);
            spaced && label.split_whitespace().take(5).count() < 5
        })
}

/// Whether what is `within` square brackets is what a program writes for a picture it leaves out.
fn picture_left_out(within: &str) -> bool {
    let within = within.trim_start();
    ["image:", "cid:"].iter().any(|sign| within.get(..sign.len()).is_some_and(|start| start.eq_ignore_ascii_case(sign)))
}

/// The longest signature, in bytes.
const SIGNATURE: usize = 4_000;

/// `text` without the signature after its last `-- ` line (`--` once read from HTML), which some
/// programs leave out of what they quote. `None` when it has none.
fn without_signature(text: &str, html: bool) -> Option<&str> {
    let (mut end, mut at) = (None, 0usize);
    for line in text.split_inclusive('\n') {
        let line_is = line.trim_end_matches(['\r', '\n']);
        if line_is == "-- " || (html && line_is.trim() == "--") {
            end = Some(at);
        }
        at = at.saturating_add(line.len());
    }
    end.filter(|end| text.len().saturating_sub(*end) <= SIGNATURE).and_then(|end| text.get(..end))
}

/// Where `part` is in `all`, in one pass over each (Knuth, Morris and Pratt),
/// whatever a sender wrote to make it slow. Nowhere for an empty one.
fn places(all: &[u64], part: &[u64]) -> Vec<usize> {
    // How much of the start of `part` ends at each of its words.
    let step = |starts: &[usize], mut had: usize, word: &u64| {
        while had > 0 && part.get(had) != Some(word) {
            had = had.checked_sub(1).and_then(|i| starts.get(i)).copied().unwrap_or(0);
        }
        if part.get(had) == Some(word) { had.saturating_add(1) } else { 0 }
    };
    let mut starts: Vec<usize> = Vec::with_capacity(part.len());
    for (i, word) in part.iter().enumerate() {
        let had = if i == 0 { 0 } else { step(&starts, starts.last().copied().unwrap_or(0), word) };
        starts.push(had);
    }
    let (mut had, mut found) = (0usize, Vec::new());
    for (i, word) in all.iter().enumerate() {
        had = step(&starts, had, word);
        if had > 0 && had == part.len() {
            found.extend(i.saturating_add(1).checked_sub(had));
        }
    }
    found
}

/// The most that is taken for the name of a picture in square brackets, in bytes.
const BRACKETED: usize = 300;

fn words(text: &str) -> Vec<u64> {
    let mut found = Vec::new();
    add_words(text, &mut found);
    found
}

/// The most figures of a number that is kept as such.
const FIGURES: usize = 9;

/// A word by its hash, or a number of a few figures by how many they are and what it comes to.
fn word_of(word: &str) -> u64 {
    if word.len() <= FIGURES
        && let Ok(number) = word.parse::<u32>()
    {
        return ((word.len() as u64) << 32) | u64::from(number);
    }
    let mut hasher = std::hash::DefaultHasher::new();
    word.to_lowercase().hash(&mut hasher);
    hasher.finish() | (1 << 63)
}

/// How many figures the number `word` has and what it comes to, when it is one ([`word_of`]).
fn figure(word: u64) -> Option<(u64, i64)> {
    (word >> 63 == 0).then_some((word >> 32, i64::from(word as u32)))
}

/// How many of the figures `run`, one after the other, are a date before a time: `16, 1, 2024`,
/// `2024, 1, 16`, or what follows the name of a month, `16, 2024` and `2024`. `after_day`: the day
/// stands before the name of the month. `is_day`: whether a month and a day are the message's.
fn date_of(run: &[u64], after_day: bool, is_year: impl Fn(u64) -> bool, is_day: impl Fn(i64, i64) -> bool) -> usize {
    let at = |i: usize| run.get(i).and_then(|w| figure(*w));
    let up_to = |i: usize, most: i64| at(i).is_some_and(|(many, n)| many <= 2 && (1..=most).contains(&n));
    let two = |i: usize| at(i).is_some_and(|(many, _)| many == 2);
    // (Two figures more for the time: a zone, `+0100`, is four. Or none: `2024-01-16 at 9:24`.)
    let month_and_day = up_to(1, 12) && up_to(2, 31) && (two(4) || (run.len() == 3 && !after_day));
    // The year with all its figures tells more than one with two, which a day or a minute may be.
    if let Some(year) = run.iter().position(|w| figure(*w).is_some_and(|(many, _)| many == 4) && is_year(*w)) {
        let day = |month: usize, day: usize| matches!((at(month), at(day)), (Some((_, month)), Some((_, day))) if is_day(month, day));
        return match year {
            0 if month_and_day => 3,
            2 if day(0, 1) || day(1, 0) => 3,
            // (`9:24 2024/01/16`: the time goes first. Else it is of another day.)
            2 if day(3, 4) => 0,
            2 => run.len(),
            0..3 => year + 1,
            // (The time goes first.)
            _ => 0,
        };
    }
    let is = |i: usize| two(i) && run.get(i).is_some_and(|w| is_year(*w));
    // (`24, 9, 24` may be a date alone or `16-Jan-24 9:24`: taken for the date, it reads nothing.)
    if is(2) && up_to(0, 31) && up_to(1, 31) {
        3
    } else if is(0) {
        if month_and_day { 3 } else { 1 }
    } else {
        0
    }
}

/// The words of `text` in order, each by its hash, without the addresses in it: programs write a
/// link out, leave it out or send it another way as they quote it.
fn add_words(text: &str, found: &mut Vec<u64>) {
    let pieces = text.split(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '(' | ')' | ']'));
    for piece in pieces.filter(|w| !w.contains("://") && !w.starts_with("mailto:") && !w.starts_with("tel:")) {
        for word in piece.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
            // (Figures by themselves: `2026年1月1日`, `14h05`.)
            let mut rest = word;
            while let Some(figure) = rest.chars().next().map(|c| c.is_ascii_digit()) {
                let end = rest.find(|c: char| c.is_ascii_digit() != figure).unwrap_or(rest.len());
                let Some((one, after)) = rest.split_at_checked(end) else { break };
                found.push(word_of(one));
                rest = after;
            }
        }
    }
}

#[cfg(test)]
pub(super) fn found(all: &str, part: &str) -> Vec<usize> {
    places(&words(all), &words(part))
}
