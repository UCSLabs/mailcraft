// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The dates an automatic reply names ("back on 5 January"), to say so when the last of them has
//! passed: a reply from an earlier absence, set again with its old dates.
//!
//! A reading, not a parser of everything people write: a day with a month's name, in English or the
//! window's language, and a date in numbers in the order the window writes them. What it doesn't know
//! ("next Monday") it says nothing of.

use mailcraft_time::Date;

/// Most of a reply that is read, in characters: the reply itself may be longer.
const MOST_READ: usize = 20_000;

/// How dates are written here: whether the day comes before the month in numbers, and the month a
/// word names in the window's language.
pub(crate) struct Written<'a> {
    pub day_first: bool,
    pub month: &'a dyn Fn(&str) -> Option<u8>,
}

/// A piece of the text: a run of digits, a run of letters, or one other character. (Spaces are left
/// out, but for that they keep what is on either side apart.)
#[derive(Clone, Copy, Debug, PartialEq)]
enum Piece<'a> {
    Number(&'a str),
    Word(&'a str),
    Mark(char),
}

fn pieces(text: &str) -> Vec<Piece<'_>> {
    let end = text.char_indices().nth(MOST_READ).map_or(text.len(), |(at, _)| at);
    let mut rest = text.get(..end).unwrap_or_default();
    let mut out = Vec::new();
    while let Some(c) = rest.chars().next() {
        let run = |of: fn(char) -> bool| rest.find(|c: char| !of(c)).unwrap_or(rest.len());
        let (len, piece): (usize, fn(&str) -> Piece<'_>) = if c.is_ascii_digit() {
            (run(|c| c.is_ascii_digit()), |s| Piece::Number(s))
        } else if c.is_alphabetic() {
            (run(char::is_alphabetic), |s| Piece::Word(s))
        } else {
            (c.len_utf8(), |s| Piece::Mark(s.chars().next().unwrap_or(' ')))
        };
        let (this, after) = rest.split_at_checked(len).unwrap_or((rest, ""));
        if !c.is_whitespace() {
            out.push(piece(this));
        } else if !matches!(out.last(), Some(Piece::Mark(' ')) | None) {
            out.push(Piece::Mark(' '));
        }
        rest = after;
    }
    out
}

/// The last date `text` names, where one without a year is the nearest to `today`.
pub(crate) fn last_date(text: &str, today: Date, written: &Written<'_>) -> Option<Date> {
    let all = pieces(text);
    (0..all.len()).filter_map(|at| date_at(&all, at, today, written)).max_by_key(|d| d.to_days())
}

/// The date that starts at piece `at`.
fn date_at(all: &[Piece<'_>], at: usize, today: Date, written: &Written<'_>) -> Option<Date> {
    match all.get(at)? {
        Piece::Number(_) => numeric(all, at, today, written).or_else(|| {
            // 5 January, 5th of January 2027, 5. Januar
            let day = day_of(all.get(at)?)?;
            let next = skip(all, at + 1, |p| matches!(p, Piece::Mark(' ' | '.' | '-')) || small(p));
            let Piece::Word(word) = all.get(next)? else { return None };
            dated(today, year_after(all, next + 1), month_of(word, written)?, day)
        }),
        Piece::Word(word) => {
            // January 5, January 5th, 2027, and January 5-12 for its later day
            let month = month_of(word, written)?;
            let first = skip(all, at + 1, |p| matches!(p, Piece::Mark(' ' | '.')));
            let mut day = day_of(all.get(first)?)?;
            let mut after = skip(all, first + 1, ordinal);
            let to = skip(all, after, |p| matches!(p, Piece::Mark(' ' | '-' | '\u{2013}')) || matches!(p, Piece::Word("to")));
            if to > after
                && all.get(after..to).is_some_and(|between| between.iter().any(|p| !matches!(p, Piece::Mark(' '))))
                && let Some(later) = all.get(to).and_then(day_of)
                && later > day
            {
                (day, after) = (later, skip(all, to + 1, ordinal));
            }
            dated(today, year_after(all, after), month, day)
        }
        Piece::Mark(_) => None,
    }
}

/// 05/01/2027, 5.1.27, 2027-01-05, and 05/01.
fn numeric(all: &[Piece<'_>], at: usize, today: Date, written: &Written<'_>) -> Option<Date> {
    let separator = |at: usize| match all.get(at) {
        Some(Piece::Mark(c @ ('/' | '.' | '-'))) => Some(*c),
        _ => None,
    };
    let number = |at: usize| match all.get(at) {
        Some(Piece::Number(digits)) if digits.len() <= 4 => digits.parse::<u32>().ok().map(|n| (n, digits.len())),
        _ => None,
    };
    // (Not from the middle of a longer one: a telephone number, a version.)
    if at.checked_sub(1).and_then(separator).is_some() && at.checked_sub(2).and_then(number).is_some() {
        return None;
    }
    let between = separator(at + 1)?;
    let ((a, a_len), (b, _)) = (number(at)?, number(at + 2)?);
    let third = (separator(at + 3) == Some(between)).then(|| number(at + 4)).flatten();
    if third.is_some() && separator(at + 5).is_some() && number(at + 6).is_some() {
        return None;
    }
    let in_order = |year: Option<i32>| {
        let (day, month) = if written.day_first { (a, b) } else { (b, a) };
        // (Written the other way round where it can only be that: 12/25.)
        dated(today, year, u8::try_from(month).ok()?, u8::try_from(day).ok()?)
            .or_else(|| dated(today, year, u8::try_from(day).ok()?, u8::try_from(month).ok()?))
    };
    match third {
        Some((day, _)) if a_len == 4 => Date::new(i32::try_from(a).ok()?, u8::try_from(b).ok()?, u8::try_from(day).ok()?),
        Some((year, 4)) => in_order(i32::try_from(year).ok()),
        Some((year, 2)) => in_order(i32::try_from(year + 2000).ok()),
        Some(_) => None,
        // (Round the clock, and a part of something.)
        None if between != '/' || matches!((a, b), (24, 7) | (1, 2 | 3 | 4) | (2, 3) | (3, 4)) => None,
        None => in_order(None),
    }
}

/// The first piece from `at` on that isn't one to pass over, a few at most.
fn skip(all: &[Piece<'_>], at: usize, over: impl Fn(&Piece<'_>) -> bool) -> usize {
    at + all.iter().skip(at).take(4).take_while(|p| over(p)).count()
}

/// 1st, 2nd, 3rd, 4th.
fn ordinal(p: &Piece<'_>) -> bool {
    matches!(p, Piece::Word("st" | "nd" | "rd" | "th"))
}

/// What may stand between a day and its month.
fn small(p: &Piece<'_>) -> bool {
    ordinal(p) || matches!(p, Piece::Word("of" | "de"))
}

fn day_of(p: &Piece<'_>) -> Option<u8> {
    match p {
        Piece::Number(digits) if digits.len() <= 2 => digits.parse().ok().filter(|day| (1..=31).contains(day)),
        _ => None,
    }
}

fn month_of(word: &str, written: &Written<'_>) -> Option<u8> {
    // ("May" and "Mar" begin with a capital: "you may 2 weeks later" names no day.)
    let named = word.chars().next().is_some_and(char::is_uppercase) || word.len() > 3;
    let english = (named && (word.len() == 3 || word.eq_ignore_ascii_case("sept"))).then(|| mailcraft_time::parse_month(word)).flatten();
    let whole = || (1..=12).find(|m| mailcraft_time::month_name(*m).eq_ignore_ascii_case(word)).filter(|_| named);
    english.or_else(whole).or_else(|| (written.month)(word))
}

/// The year written after a day and its month, if one is.
fn year_after(all: &[Piece<'_>], at: usize) -> Option<i32> {
    match all.get(skip(all, at, |p| matches!(p, Piece::Mark(' ' | ',' | '.')) || matches!(p, Piece::Word("de"))))? {
        Piece::Number(digits) if digits.len() == 4 => digits.parse().ok().filter(|year| (1990..=2200).contains(year)),
        _ => None,
    }
}

/// The day, in the year written or else the one that brings it nearest to `today`.
fn dated(today: Date, year: Option<i32>, month: u8, day: u8) -> Option<Date> {
    match year {
        Some(year) => Date::new(year, month, day),
        None => {
            (today.year - 1..=today.year + 1).filter_map(|year| Date::new(year, month, day)).min_by_key(|d| d.to_days().abs_diff(today.to_days()))
        }
    }
}
