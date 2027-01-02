// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Autocorrect: the owner's own list of texts that are replaced as they are typed, and what a
//! word just ended becomes by it.
//!
//! The list is pairs of `replace` and `with`. `replace` starts and ends with a letter or a digit
//! and may have spaces, apostrophes, hyphens and the like inside.
//!
//! **To start with** the list has [`STARTER`]: plain slips of the keyboard and the spelling in
//! English. They work only while the writing language is English, so that they never touch text in
//! another. Each can be changed or removed. One that is changed is the owner's own, as is
//! everything they add, and works in any language. One that is removed is remembered as removed:
//! neither a later run nor a later version, whose starting list may be longer, brings it back.
//!
//! **When.** A word is looked up once it is ended ([`ends_word`]): by a space, a tab, a line end,
//! or punctuation. An apostrophe, a hyphen, an underscore, `@`, a slash and a backslash don't end
//! one: "well-teh" and "teh's" are words of their own, looked up whole.
//!
//! **What.** Whole words only: before the text stands the start of the paragraph, a space, or
//! punctuation that opens or separates. The longest text of the list that fits wins. Never a part
//! of an address: nothing after `://`, `www.`, `@`, a slash, a backslash or an inner dot in the
//! same stretch without spaces; and a word ended by a full stop or a colon that goes on without a
//! space ("teh.example") was no word, so its replacement is taken back ([`Run`]).
//!
//! **Capitals.** Text written in the list with a capital in it is replaced only when typed just so
//! (unless the list has it in small letters as well). Text in small letters is replaced however it
//! is typed, and what goes in follows: a word begun with a capital gives one begun with a capital,
//! a word all in capitals gives capitals (unless one word becomes several, as an abbreviation
//! does: then as the list has it). What the list itself writes with capitals goes in as written.
//!
//! The list may come from a settings file or a text file somebody else wrote: every text is
//! bounded and checked, and what isn't fit is left out.

use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::rich::{LINE_BREAK, MAX_FIND, OBJECT};

/// The most entries kept.
pub const MAX_ENTRIES: usize = 2_000;
/// The longest text replaced, in characters.
pub const MAX_REPLACE: usize = 64;
/// The longest text put in, in characters.
pub const MAX_WITH: usize = MAX_FIND;
/// The largest text file read as a list, in bytes: [`MAX_ENTRIES`] of the longest entries fit.
pub const MAX_FILE: usize = 4 << 20;
/// How much of what stands before the caret is looked at, in characters: the longest text
/// replaced, and enough before it to see an address it would be part of.
pub const CONTEXT: usize = 320;
/// The longest text put in at the keyboard in one go (an input method's, dictation's) whose words
/// are looked up, in bytes. A longer one goes in as it is.
pub const MAX_AT_ONCE: usize = 2_000;

/// What the list has to start with, in English. None is a word, a name or a usual abbreviation,
/// and what goes in is spelt so in British and in American English (the
/// engine's tests hold them against the dictionary there is).
pub const STARTER: &[(&str, &str)] = &[
    ("abotu", "about"),
    ("accomodation", "accommodation"),
    ("acheive", "achieve"),
    ("agian", "again"),
    ("alot", "a lot"),
    ("arguement", "argument"),
    ("attatched", "attached"),
    ("beacuse", "because"),
    ("becasue", "because"),
    ("becuase", "because"),
    ("begining", "beginning"),
    ("beleive", "believe"),
    ("buisness", "business"),
    ("concious", "conscious"),
    ("coudl", "could"),
    ("couldnt", "couldn't"),
    ("definately", "definitely"),
    ("didnt", "didn't"),
    ("diffrent", "different"),
    ("doesnt", "doesn't"),
    ("embarass", "embarrass"),
    ("enviroment", "environment"),
    ("goverment", "government"),
    ("hasnt", "hasn't"),
    ("htat", "that"),
    ("immediatly", "immediately"),
    ("isnt", "isn't"),
    ("jsut", "just"),
    ("knwo", "know"),
    ("lenght", "length"),
    ("neccessary", "necessary"),
    ("noticable", "noticeable"),
    ("occassion", "occasion"),
    ("occured", "occurred"),
    ("occurence", "occurrence"),
    ("peopel", "people"),
    ("poeple", "people"),
    ("prefered", "preferred"),
    ("recieve", "receive"),
    ("recieved", "received"),
    ("recomend", "recommend"),
    ("remeber", "remember"),
    ("seperate", "separate"),
    ("seperately", "separately"),
    ("shoudl", "should"),
    ("shouldnt", "shouldn't"),
    ("strenght", "strength"),
    ("teh", "the"),
    ("tehy", "they"),
    ("thsi", "this"),
    ("tihs", "this"),
    ("tommorow", "tomorrow"),
    ("tommorrow", "tomorrow"),
    ("tomorow", "tomorrow"),
    ("truely", "truly"),
    ("unfortunatly", "unfortunately"),
    ("untill", "until"),
    ("usefull", "useful"),
    ("waht", "what"),
    ("wasnt", "wasn't"),
    ("whcih", "which"),
    ("wiht", "with"),
    ("wnat", "want"),
    ("woudl", "would"),
    ("wouldnt", "wouldn't"),
    ("writting", "writing"),
    ("yuo", "you"),
];

/// One pair of the list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Entry {
    pub replace: String,
    pub with: String,
    /// One of [`STARTER`], as it came: only for text in English.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub starter: bool,
}

/// Why a pair isn't taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// `replace` is empty, too long, or doesn't start and end with a letter or a digit.
    Replace,
    /// `with` is empty, too long or not one line.
    With,
    /// Both are the same.
    Same,
    /// The list has [`MAX_ENTRIES`].
    Full,
}

/// What [`List::set`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Set {
    Added,
    Changed,
    Unchanged,
}

/// The replacement of a word just ended: the last `chars` characters become `with`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Correction {
    pub chars: usize,
    pub with: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Kept {
    /// `replace` as it is looked for ([`fold`]).
    key: String,
    entry: Entry,
}

/// The list, in the order of the texts replaced. A clone shares it. The default is the list there
/// is to start with, [`STARTER`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct List {
    /// In order of `key`, then of `entry.replace`.
    kept: Arc<Vec<Kept>>,
    /// The texts of a starting list, this version's or another's, that the owner removed.
    removed: Arc<Vec<String>>,
}

impl Default for List {
    fn default() -> List {
        let mut list = List::empty();
        for (replace, with) in STARTER {
            let _ = list.take(replace, with, true);
        }
        list
    }
}

/// `c` as it is looked for: in lower case (a character whose lower case is several is as it is,
/// but for the capital of Turkish `i`), one kind of apostrophe and one kind of space.
fn fold(c: char) -> char {
    match plain(c) {
        c if c.is_ascii() => c.to_ascii_lowercase(),
        '\u{130}' => 'i',
        c => {
            let mut lower = c.to_lowercase();
            match (lower.next(), lower.next()) {
                (Some(l), None) => l,
                _ => c,
            }
        }
    }
}

/// One kind of apostrophe, and one kind of space.
pub(crate) fn plain(c: char) -> char {
    match c {
        '\u{2019}' | '\u{02bc}' => '\'',
        '\u{a0}' | '\u{202f}' => ' ',
        c => c,
    }
}

/// Whether a text to replace may start or end with `c`: a letter or a digit, or a sign written
/// onto one (a combining accent, a vowel sign).
fn of_word(c: char) -> bool {
    c.is_alphanumeric()
        || matches!(c, '\u{0300}'..='\u{036f}' | '\u{0591}'..='\u{05bd}' | '\u{064b}'..='\u{065f}')
        || (matches!(c, '\u{0900}'..='\u{0dff}') && !matches!(c, '\u{0964}' | '\u{0965}'))
}

/// Text on one line: no control character, no line break, no picture or table.
fn one_line(text: &str, most: usize) -> bool {
    text.len() <= most.saturating_mul(4)
        && text.chars().count() <= most
        && !text.chars().any(|c| c.is_control() || matches!(c, LINE_BREAK | '\u{2029}' | OBJECT))
}

/// Whether `replace` is fit to be a text to replace.
pub(crate) fn replaceable(replace: &str) -> bool {
    let ends = |c: Option<char>| c.is_some_and(of_word);
    one_line(replace, MAX_REPLACE) && ends(replace.chars().next()) && ends(replace.chars().next_back())
}

/// The pair as it is kept: without spaces around, and fit to be.
pub(crate) fn clean(replace: &str, with: &str) -> Result<Entry, Refused> {
    let (replace, with) = (replace.trim(), with.trim());
    if !replaceable(replace) {
        return Err(Refused::Replace);
    }
    if with.is_empty() || !one_line(with, MAX_WITH) {
        return Err(Refused::With);
    }
    if replace == with {
        return Err(Refused::Same);
    }
    Ok(Entry { replace: replace.to_string(), with: with.to_string(), starter: false })
}

/// The same text to replace: letter for letter, whichever apostrophe is written.
fn same(a: &str, b: &str) -> bool {
    a.chars().map(plain).eq(b.chars().map(plain))
}

/// Whether the starting list has this very pair.
pub(crate) fn starts_with(replace: &str, with: &str) -> bool {
    STARTER.iter().any(|(r, w)| same(r, replace) && same(w, with))
}

/// Whether a writing language's tag is one of English.
fn is_english(language: &str) -> bool {
    language.split(['-', '_']).next().is_some_and(|l| l.eq_ignore_ascii_case("en"))
}

impl List {
    /// A list with nothing in it, not even what there is to start with.
    pub fn empty() -> List {
        List { kept: Arc::default(), removed: Arc::default() }
    }

    /// Whether it is as it was to start with: nothing to keep.
    pub fn is_untouched(&self) -> bool {
        self.removed.is_empty() && self.iter().all(|e| e.starter)
    }

    pub fn len(&self) -> usize {
        self.kept.len()
    }

    pub fn is_empty(&self) -> bool {
        self.kept.is_empty()
    }

    /// The entries, in the order of the texts replaced.
    pub fn iter(&self) -> impl Iterator<Item = &Entry> {
        self.kept.iter().map(|k| &k.entry)
    }

    /// The entry at `index` of that order.
    pub fn at(&self, index: usize) -> Option<&Entry> {
        self.kept.get(index).map(|k| &k.entry)
    }

    /// What `replace` is replaced with.
    pub fn get(&self, replace: &str) -> Option<&Entry> {
        let replace = replace.trim();
        self.at(self.place(&key(replace), replace)?)
    }

    /// Where `replace` is, looked for by `key`.
    fn place(&self, key: &str, replace: &str) -> Option<usize> {
        let from = self.kept.partition_point(|k| k.key.as_str() < key);
        let at = self.kept.iter().skip(from).take_while(|k| k.key == key).position(|k| same(&k.entry.replace, replace))?;
        Some(from + at)
    }

    /// The entries looked for by `key`.
    fn under(&self, key: &str) -> &[Kept] {
        let from = self.kept.partition_point(|k| k.key.as_str() < key);
        let rest = self.kept.get(from..).unwrap_or_default();
        rest.get(..rest.partition_point(|k| k.key == key)).unwrap_or_default()
    }

    /// Have `replace` replaced with `with` from now on, in any language: the owner's own entry.
    pub fn set(&mut self, replace: &str, with: &str) -> Result<Set, Refused> {
        self.take(replace, with, false)
    }

    /// Put the pair in; `starter`: as one of the starting list, which leaves the same pair of the
    /// owner's own as it is.
    fn take(&mut self, replace: &str, with: &str, starter: bool) -> Result<Set, Refused> {
        let entry = Entry { starter, ..clean(replace, with)? };
        let key = key(&entry.replace);
        let place = self.place(&key, &entry.replace);
        let there = place.and_then(|at| self.at(at));
        if there.is_some_and(|e| e.replace == entry.replace && e.with == entry.with && (starter || !e.starter)) {
            return Ok(Set::Unchanged);
        }
        // (What there is to start with takes none of the room, however long it gets.)
        if !starter && there.is_none_or(|e| e.starter) && self.iter().filter(|e| !e.starter).count() >= MAX_ENTRIES {
            return Err(Refused::Full);
        }
        if self.removed.iter().any(|r| same(r, &entry.replace)) {
            Arc::make_mut(&mut self.removed).retain(|r| !same(r, &entry.replace));
        }
        let kept = Arc::make_mut(&mut self.kept);
        if let Some(at) = place {
            if let Some(kept) = kept.get_mut(at) {
                kept.entry = entry;
            }
            return Ok(Set::Changed);
        }
        let at = kept.partition_point(|k| (k.key.as_str(), k.entry.replace.as_str()) < (key.as_str(), entry.replace.as_str()));
        kept.insert(at, Kept { key, entry });
        Ok(Set::Added)
    }

    /// Take `replace` out. Whether it was there.
    pub fn remove(&mut self, replace: &str) -> bool {
        let replace = replace.trim();
        let Some(at) = self.place(&key(replace), replace) else { return false };
        let gone = Arc::make_mut(&mut self.kept).remove(at).entry;
        if gone.starter || STARTER.iter().any(|(r, _)| same(r, &gone.replace)) {
            self.forget(&gone.replace);
        }
        true
    }

    /// Have `replace` of the starting list not come back. (What the owner put in for it stays.)
    fn forget(&mut self, replace: &str) {
        if !replaceable(replace) || self.removed.iter().any(|r| same(r, replace)) {
            return;
        }
        // (Full of texts this version's list doesn't have: what it has is still taken out of it.)
        if self.removed.len() >= MAX_ENTRIES && !STARTER.iter().any(|(r, _)| same(r, replace)) {
            return;
        }
        let place = self.place(&key(replace), replace);
        match place.and_then(|at| Some((at, self.at(at)?.starter))) {
            Some((_, false)) => return,
            Some((at, true)) => {
                Arc::make_mut(&mut self.kept).remove(at);
            }
            None => {}
        }
        Arc::make_mut(&mut self.removed).push(replace.to_string());
    }

    /// The texts of a starting list that the owner removed.
    pub(crate) fn removed(&self) -> impl Iterator<Item = &str> {
        self.removed.iter().map(String::as_str)
    }

    /// Have the pair as the starting list has it, also where the owner's own entry was.
    pub(crate) fn set_starter(&mut self, replace: &str, with: &str) -> Result<Set, Refused> {
        if let Some(at) = self.place(&key(replace), replace)
            && self.at(at).is_some_and(|e| !e.starter)
        {
            Arc::make_mut(&mut self.kept).remove(at);
        }
        self.take(replace, with, true)
    }

    /// Take `replace` out, and where it is of a `starter` list have it not come back.
    pub(crate) fn remove_for_good(&mut self, replace: &str, starter: bool) {
        self.remove(replace);
        if starter {
            self.forget(replace);
        }
    }

    /// Take in what the owner did to `newer`, another list that began as this one did: what they
    /// put in it, as much as there is room for, and what they removed of the starting list.
    pub fn join(&mut self, newer: &List) {
        for entry in newer.iter().filter(|e| !e.starter) {
            let _ = self.set(&entry.replace, &entry.with);
        }
        for replace in newer.removed.iter() {
            self.remove_for_good(replace, true);
        }
    }

    /// The list as a text file: a pair a line, a tab between the two.
    pub fn to_text(&self) -> String {
        self.iter().fold(String::new(), |mut out, e| {
            for part in [e.replace.as_str(), "\t", e.with.as_str(), "\n"] {
                out.push_str(part);
            }
            out
        })
    }

    /// Take in a text file as [`List::to_text`] writes one: what it says of a text wins over what
    /// the list said. A line that isn't a pair fit to be kept is left out and counted. (A pair of
    /// the starting list, which every list written out has, is only that: it stays for English.)
    pub fn add_text(&mut self, text: &str) -> Added {
        let mut done = Added::default();
        for line in text.strip_prefix('\u{feff}').unwrap_or(text).lines().filter(|l| !l.trim().is_empty()) {
            let set = line
                .split_once('\t')
                .ok_or(Refused::Replace)
                .and_then(|(replace, with)| self.take(replace, with, starts_with(replace.trim(), with.trim())));
            match set {
                Ok(Set::Added) => done.added += 1,
                Ok(Set::Changed) => done.changed += 1,
                Ok(Set::Unchanged) => done.unchanged += 1,
                Err(refused) => {
                    done.left_out += 1;
                    done.no_room += usize::from(refused == Refused::Full);
                }
            }
        }
        done
    }

    /// What the end of `before` becomes, now that a word is ended after it; `None` when nothing.
    ///
    /// `before` is what stands before the caret in the paragraph, or its last [`CONTEXT`]
    /// characters (`cut`: there is more before it). Only the last `typed` characters may be
    /// replaced: what was typed at the keyboard just now. `language` is the writing language's
    /// tag: for its capitals, and because the starting list is only for English.
    pub fn correction(&self, before: &str, cut: bool, typed: usize, language: &str) -> Option<Correction> {
        if self.is_empty() || !before.chars().next_back().is_some_and(of_word) {
            return None;
        }
        let chars: Vec<char> = before.chars().collect();
        let end = chars.len();
        let english = is_english(language);
        let first = end - typed.min(MAX_REPLACE).min(end);
        for start in first..end {
            let word = chars.get(start..).unwrap_or_default();
            let ahead = chars.get(..start).unwrap_or_default();
            if !word.first().copied().is_some_and(of_word) || !stands_alone(ahead, cut) {
                continue;
            }
            let key: String = word.iter().copied().map(fold).collect();
            let under = self.under(&key);
            if under.is_empty() {
                continue;
            }
            let as_typed: String = word.iter().collect();
            let under = || under.iter().filter(|k| english || !k.entry.starter);
            let exact = under().find(|k| same(&k.entry.replace, &as_typed)).map(|k| k.entry.with.clone());
            let with = exact.or_else(|| {
                let small = under().find(|k| !k.entry.replace.chars().any(char::is_uppercase))?;
                Some(in_capitals_of(word, &small.entry.with, language))
            });
            let Some(with) = with else { continue };
            // (What is right as it stands is left, and so is what is inside it.)
            let fits = with != as_typed && with.chars().count() <= MAX_WITH && !in_address(ahead, cut);
            return fits.then_some(Correction { chars: end - start, with });
        }
        None
    }
}

fn key(replace: &str) -> String {
    replace.chars().map(fold).collect()
}

/// Whether a word may start after `ahead`: at the start of the paragraph, after a space, or after
/// punctuation that opens or separates.
fn stands_alone(ahead: &[char], cut: bool) -> bool {
    match ahead.split_last() {
        None => !cut,
        // An apostrophe is a quote that opens only where a word may start.
        Some(('\'' | '\u{2019}', rest)) => match rest.split_last() {
            None => !cut,
            Some((c, _)) => separates(*c),
        },
        Some((c, _)) => separates(*c),
    }
}

/// What a word may follow. A full stop and a colon are left out: "x.teh" is a name of some kind.
fn separates(c: char) -> bool {
    c == OBJECT || c == '\u{2018}' || direction_mark(c) || (ends_word(c) && !goes_on(c))
}

/// The marks that say which way text runs, which are no part of a word.
fn direction_mark(c: char) -> bool {
    matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// Whether what follows `ahead` is part of a web or e-mail address, a path or a file's name: by
/// what stands before it without a space between.
fn in_address(ahead: &[char], cut: bool) -> bool {
    let from = ahead.iter().rposition(|c| c.is_whitespace() || *c == OBJECT).map(|i| i + 1);
    if from.is_none() && cut {
        return true;
    }
    let token = ahead.get(from.unwrap_or(0)..).unwrap_or_default();
    let inner_dot = token.windows(3).any(|w| matches!(w, [a, '.', b] if a.is_alphanumeric() && b.is_alphanumeric()));
    inner_dot || token.iter().any(|c| matches!(c, '@' | '/' | '\\'))
}

/// Whether typing `c` ends the word before it.
pub fn ends_word(c: char) -> bool {
    c.is_whitespace()
        || c == LINE_BREAK
        || goes_on(c)
        || matches!(
            c,
            ',' | ';' | '!' | '?' | '"' | '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>'
            // Dashes, quotes and the ellipsis.
            | '\u{2013}' | '\u{2014}' | '\u{2026}' | '\u{201c}'..='\u{201f}' | '\u{ab}' | '\u{bb}' | '\u{2039}' | '\u{203a}'
            // Openers of Spanish, Arabic and Urdu, Indic, and East Asian punctuation.
            | '\u{bf}' | '\u{a1}' | '\u{060c}' | '\u{061b}' | '\u{061f}' | '\u{06d4}' | '\u{0964}' | '\u{0965}'
            | '\u{3001}' | '\u{3002}' | '\u{3008}'..='\u{3011}' | '\u{ff01}' | '\u{ff08}' | '\u{ff09}' | '\u{ff0c}'
            | '\u{ff1a}' | '\u{ff1b}' | '\u{ff1f}'
        )
}

/// What ends a word, unless a letter or a digit follows without a space: then it was inside an
/// address, a file's name or a time.
fn goes_on(c: char) -> bool {
    matches!(c, '.' | ':')
}

/// Whether text that goes on with `c` after a full stop or a colon is an address or a name.
fn joins(c: char) -> bool {
    of_word(c) || matches!(c, '/' | '\\' | '@' | '-' | '_')
}

/// Whether the text goes on after `ender`, just typed, with `next`, which stands there already: then
/// the word before it is part of an address or a name, as one that is typed on ([`Run`]).
pub fn runs_on(ender: char, next: char) -> bool {
    // (A quote may close the first part of an e-mail address: `"teh"@example.org`.)
    (goes_on(ender) && joins(next)) || (ender == '"' && next == '@')
}

/// `text`, put in at the keyboard in one go, as the pieces that keys would have made of it: each
/// character that ends a word (or `\r\n`) by itself, and what stands between them.
pub fn pieces(text: &str) -> Vec<&str> {
    if text.is_empty() || text.len() > MAX_AT_ONCE {
        return vec![text];
    }
    let mut out = Vec::new();
    for (i, line) in text.split("\r\n").enumerate() {
        if i > 0 {
            out.push("\r\n");
        }
        let ended = line.split_inclusive(ends_word).filter_map(|part| part.split_at_checked(part.trim_end_matches(ends_word).len()));
        out.extend(ended.flat_map(|(word, end)| [word, end]).filter(|piece| !piece.is_empty()));
    }
    out
}

/// `with`, in the capitals the text was typed in.
fn in_capitals_of(typed: &[char], with: &str, language: &str) -> String {
    let upper = typed.iter().filter(|c| c.is_uppercase()).count();
    if upper == 0 || with.chars().any(char::is_uppercase) {
        return with.to_string();
    }
    let all = upper > 1 && !typed.iter().any(|c| c.is_lowercase());
    if all {
        let words = typed.split(|c| c.is_whitespace()).filter(|w| !w.is_empty()).count();
        let grows = with.split_whitespace().count() > words;
        return if grows { with.to_string() } else { with.chars().map(|c| capital(c, language)).collect() };
    }
    if !typed.first().is_some_and(|c| c.is_uppercase()) {
        return with.to_string();
    }
    let mut rest = with.chars();
    match rest.next() {
        Some(first) => capital(first, language) + rest.as_str(),
        None => String::new(),
    }
}

fn capital(c: char, language: &str) -> String {
    let language = language.split(['-', '_']).next().unwrap_or_default();
    if c == 'i' && (language.eq_ignore_ascii_case("tr") || language.eq_ignore_ascii_case("az")) {
        return '\u{130}'.to_string();
    }
    c.to_uppercase().collect()
}

/// What was typed at the keyboard in one go, up to the caret, in characters of the text: only
/// that is replaced, never what was pasted, what a command wrote, or what was there before.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Run {
    from: usize,
    to: usize,
    /// What stands before this was decided on: a replacement, and the text before it.
    settled: usize,
    /// The replacement just made, at this character, goes if the text [`runs_on`] after it.
    provisional: Option<char>,
}

impl Run {
    /// `chars` characters were typed at `at`: more of this run, or the start of another.
    pub fn typed(run: Option<Run>, at: usize, chars: usize) -> Run {
        let to = at.saturating_add(chars);
        match run.filter(|r| r.to == at) {
            Some(run) => Run { to, provisional: None, ..run },
            None => Run { from: at, to, settled: at, provisional: None },
        }
    }

    /// The character before the caret was deleted by Backspace; `None` when that ends the run.
    pub fn erased(self, at: usize) -> Option<Run> {
        let to = at.checked_sub(1).filter(|to| self.to == at && *to >= self.from)?;
        // (Into the replacement: the owner changes it, and what comes of it is typed again.)
        let settled = if to < self.settled { self.from } else { self.settled };
        Some(Run { from: self.from, to, settled, provisional: None })
    }

    /// Where the caret was after it.
    pub fn caret(self) -> usize {
        self.to
    }

    /// How many characters before `caret` may be replaced.
    pub fn open(self, caret: usize) -> usize {
        if self.to == caret { caret.saturating_sub(self.settled) } else { 0 }
    }

    /// The word before `ender`, just typed, was replaced: what went in ends at `end`, and the
    /// caret is at `caret`.
    pub fn replaced(self, end: usize, caret: usize, ender: char) -> Run {
        Run { from: self.from.min(end), to: caret, settled: end, provisional: Some(ender) }
    }

    /// Whether typing `next` now shows that the word just replaced was none.
    pub fn takes_back(self, next: char) -> bool {
        self.provisional.is_some_and(|ender| runs_on(ender, next))
    }

    /// The replacement was taken back, and the caret is at `caret` again.
    pub fn back(self, caret: usize) -> Run {
        Run { from: self.from.min(caret), to: caret, settled: caret, provisional: None }
    }
}

/// What the owner made of the starting list: their own pairs, and after them the texts of the
/// starting list that they removed, each with nothing to put in.
impl Serialize for List {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Line<'a> {
            replace: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            with: Option<&'a str>,
        }
        let own = self.iter().filter(|e| !e.starter).map(|e| Line { replace: &e.replace, with: Some(&e.with) });
        s.collect_seq(own.chain(self.removed.iter().map(|replace| Line { replace, with: None })))
    }
}

/// Whatever a settings file holds: what is a pair fit to be kept is, and the rest is left out.
impl<'de> Deserialize<'de> for List {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<List, D::Error> {
        let mut list = List::default();
        if let serde_json::Value::Array(lines) = serde_json::Value::deserialize(d)? {
            for line in &lines {
                let Some(replace) = line.get("replace").and_then(serde_json::Value::as_str) else { continue };
                match line.get("with") {
                    None => list.forget(replace.trim()),
                    Some(with) => {
                        // (Refused where it isn't fit, or past the most there may be.)
                        let _ = with.as_str().map(|with| list.set(replace, with));
                    }
                }
            }
        }
        Ok(list)
    }
}

/// What [`List::add_text`] came to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Added {
    pub added: usize,
    pub changed: usize,
    /// Entries the list had already.
    pub unchanged: usize,
    /// Lines that are no entry, or that the list has no room for.
    pub left_out: usize,
    /// Of those left out, the entries the list has no room for.
    pub no_room: usize,
}
