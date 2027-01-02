// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What the owner taught MailCraft, as it is kept on their mail server so that it isn't on one
//! computer alone: their autocorrect list ([`crate::auto_correct`]) and their custom dictionary.
//! No I/O here: a host reads the record, has it merged with this computer's and writes it back.
//!
//! **What is in it.** For each text the owner put in, changed or removed: what they made of it and
//! when. What the starting list has is not in it until the owner does something about it, and
//! nothing says which computer or account it came from. As a file:
//!
//! ```json
//! {"v": 1,
//!  "autoCorrect": [{"replace": "hq", "with": "Head Quarters", "at": 1797580800000},
//!                  {"replace": "teh", "starter": true, "at": 1797580900000}],
//!  "dictionary": [{"word": "Vexillary", "at": 1797581000000},
//!                 {"word": "oldname", "gone": true, "at": 1797581100000}]}
//! ```
//!
//! An entry of `autoCorrect` without a `with` is one that was removed. `at` is in milliseconds since
//! 1970, UTC.
//!
//! **Merging** ([`OwnRecord::merge`]) goes text by text: the newest change wins, a removal like any
//! other, and a tie goes the same way on every computer. So it doesn't matter which computer merges
//! first, nor how often. A change is always dated after the one it replaces ([`OwnRecord::note`]),
//! so that a clock that is slow doesn't lose it. What was there before anything was dated is dated
//! 0: anything the owner did since is newer.
//!
//! **Removals** stay in the record, or the next computer would bring the text back: those of the
//! starting list for good, others for a year and at most [`MAX_REMOVED`].
//!
//! **A newer version** may add parts beside the two, fields to an entry, and entries this version
//! can't use. All of these are kept as they are and written back. It raises `v` only when an older
//! version must leave the file alone, and then this one does.
//!
//! The file is as hostile as any other: read within bounds, and what isn't an entry fit to be used
//! is kept but does nothing.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value, json};

use crate::auto_correct::{List, MAX_ENTRIES, MAX_REPLACE, clean, plain, replaceable, starts_with};

/// The form of the record this version writes.
const VERSION: u64 = 1;
/// The largest record read or written, in bytes.
pub const MAX_BYTES: usize = 4 << 20;
/// The most words of the custom dictionary.
pub const MAX_WORDS: usize = 10_000;
/// The longest word of the custom dictionary, in characters.
pub const MAX_WORD_CHARS: usize = 64;
/// The most removals kept of each part, besides those of the starting list.
pub const MAX_REMOVED: usize = 2_000;
/// How long a removal is kept, in milliseconds.
const KEEP_REMOVED: u64 = 366 * 24 * 3_600 * 1_000;
/// The latest time an entry may have (the end of the year 9999): a later one is none.
const MAX_AT: u64 = 253_402_300_799_999;

const PAIRS: &str = "autoCorrect";
const WORDS: &str = "dictionary";

/// What the owner made of one text, and when.
#[derive(Clone, Default, PartialEq, Eq)]
struct Item {
    /// The text replaced, or the word.
    text: String,
    /// What goes in for it. Nothing for a word, or one that is gone.
    with: String,
    /// It is of a starting list: as it came there, or removed from it.
    starter: bool,
    gone: bool,
    at: u64,
    /// What a newer version wrote of it.
    other: Map<String, Value>,
}

/// One part: what was made of each text, by the text with one kind of apostrophe.
#[derive(Clone, Default, PartialEq, Eq)]
struct Part {
    items: Arc<BTreeMap<String, Item>>,
    /// Entries this version can't use, as the file has them.
    unread: Arc<Vec<Value>>,
}

/// The record. A clone shares what it holds.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct OwnRecord {
    pairs: Part,
    words: Part,
    /// The parts a newer version wrote.
    other: Arc<Map<String, Value>>,
}

/// Counts only: the entries may hold names.
impl std::fmt::Debug for OwnRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OwnRecord").field("pairs", &self.pairs.items.len()).field("words", &self.words.items.len()).finish()
    }
}

/// Why a file isn't read as a record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unread {
    /// It is none, or a damaged one.
    NotOurs,
    /// A newer version wrote it so that this one must leave it alone.
    Newer,
}

/// Which of the two parts.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Of {
    Pairs,
    Words,
}

/// `word` as an entry of the custom dictionary: trimmed, 1 to [`MAX_WORD_CHARS`] characters, and only
/// letters, digits, `'`, `’` and `-`. Anything else, including a control character, is refused.
pub fn clean_word(word: &str) -> Option<String> {
    let word = word.trim();
    let of_word = |c: char| c.is_alphabetic() || c.is_ascii_digit() || matches!(c, '\'' | '\u{2019}' | '-');
    let fits = !word.is_empty() && word.chars().take(MAX_WORD_CHARS + 1).enumerate().all(|(n, c)| n < MAX_WORD_CHARS && of_word(c));
    fits.then(|| word.to_string())
}

fn key(text: &str) -> String {
    text.chars().map(plain).collect()
}

impl Of {
    fn name(self) -> &'static str {
        match self {
            Of::Pairs => "replace",
            Of::Words => "word",
        }
    }

    /// One entry of the file, or nothing when this version can't use it.
    fn read(self, value: &Value) -> Option<Item> {
        let mut other = value.as_object()?.clone();
        let text = other.remove(self.name())?.as_str().filter(|t| t.len() <= MAX_REPLACE.max(MAX_WORD_CHARS).saturating_mul(4))?.to_string();
        let at = other.remove("at").and_then(|at| at.as_u64()).filter(|at| *at <= MAX_AT).unwrap_or(0);
        let mut item = Item { text, at, ..Item::default() };
        match self {
            Of::Pairs => {
                item.starter = other.remove("starter").is_some_and(|s| s == true);
                match other.remove("with") {
                    None => item.gone = true,
                    Some(with) => item.with = with.as_str()?.to_string(),
                }
                let fit = if item.gone {
                    replaceable(&item.text)
                } else {
                    // (One of a starting list that isn't this version's has no place here.)
                    clean(&item.text, &item.with).is_ok_and(|e| e.replace == item.text && e.with == item.with)
                        && (!item.starter || starts_with(&item.text, &item.with))
                };
                if !fit {
                    return None;
                }
            }
            Of::Words => {
                item.gone = other.remove("gone").is_some_and(|g| g == true);
                if clean_word(&item.text).as_ref() != Some(&item.text) {
                    return None;
                }
            }
        }
        item.other = other;
        Some(item)
    }

    fn write(self, item: &Item) -> Value {
        let mut out = item.other.clone();
        out.insert(self.name().into(), json!(item.text));
        if self == Of::Pairs && !item.gone {
            out.insert("with".into(), json!(item.with));
        }
        if self == Of::Pairs && item.starter {
            out.insert("starter".into(), json!(true));
        }
        if self == Of::Words && item.gone {
            out.insert("gone".into(), json!(true));
        }
        if item.at > 0 {
            out.insert("at".into(), json!(item.at));
        }
        Value::Object(out)
    }
}

impl Item {
    /// Whether both say the same of the text, whenever they said it.
    fn says_as(&self, other: &Item) -> bool {
        self.gone == other.gone && (self.gone || (self.starter == other.starter && self.with == other.with))
    }

    /// Whether it takes the place of `other`: the newer does. Of the same time, what is there does
    /// before what is gone, and else it goes by what they say: only that it is the same everywhere
    /// matters.
    fn beats(&self, other: &Item) -> bool {
        let rank = |i: &Item| (i.at, !i.gone, i.starter);
        let words = |i: &Item| (i.with.clone(), i.text.clone(), Value::Object(i.other.clone()).to_string());
        rank(self).cmp(&rank(other)).then_with(|| words(self).cmp(&words(other))).is_gt()
    }
}

impl Part {
    fn read(of: Of, values: Vec<Value>) -> Part {
        let (mut items, mut unread) = (BTreeMap::new(), Vec::new());
        for value in values {
            match of.read(&value) {
                Some(item) => put(&mut items, item),
                None => unread.push(value),
            }
        }
        Part { items: Arc::new(items), unread: Arc::new(unread) }
    }

    fn write(&self, of: Of) -> Vec<Value> {
        self.items.values().map(|item| of.write(item)).chain(self.unread.iter().cloned()).collect()
    }

    fn live(&self) -> impl Iterator<Item = &Item> {
        self.items.values().filter(|i| !i.gone)
    }

    /// Set what is said of a text, dated `now`, or just after what was said of it before.
    fn date(&mut self, item: Item, now: u64) {
        let key = key(&item.text);
        let (after, other) = self.items.get(&key).map(|old| (old.at.saturating_add(1), old.other.clone())).unwrap_or_default();
        let item = Item { at: now.max(after).min(MAX_AT), other, ..item };
        Arc::make_mut(&mut self.items).insert(key, item);
    }

    /// Take out the removals that are too old, or too many.
    fn prune(&mut self, before: u64) {
        let ends = |i: &Item| i.gone && !i.starter;
        let mut gone: Vec<(u64, &String)> = self.items.iter().filter(|(_, i)| ends(i)).map(|(key, i)| (i.at, key)).collect();
        gone.sort_unstable();
        let many = gone.len().saturating_sub(MAX_REMOVED);
        let out: HashSet<String> =
            gone.iter().enumerate().filter(|(n, (at, _))| *n < many || *at < before).map(|(_, (_, key))| (*key).clone()).collect();
        if !out.is_empty() {
            Arc::make_mut(&mut self.items).retain(|key, _| !out.contains(key));
        }
    }
}

/// Put `item` among `items`, unless what is there of its text is newer.
fn put(items: &mut BTreeMap<String, Item>, item: Item) {
    let key = key(&item.text);
    if items.get(&key).is_none_or(|there| item.beats(there)) {
        items.insert(key, item);
    }
}

impl OwnRecord {
    /// Whether it says nothing of any text.
    pub fn is_empty(&self) -> bool {
        self.pairs.items.is_empty() && self.words.items.is_empty()
    }

    /// Whether there is nothing in it at all, not even what a newer version wrote.
    pub fn is_nothing(&self) -> bool {
        *self == OwnRecord::default()
    }

    /// Whether it says something of the autocorrect list (or else of the dictionary).
    pub fn has(&self, pairs: bool) -> bool {
        !if pairs { &self.pairs } else { &self.words }.items.is_empty()
    }

    /// Read a file. One with nothing in it is an empty record.
    pub fn from_file(bytes: &[u8]) -> Result<OwnRecord, Unread> {
        if bytes.len() > MAX_BYTES {
            return Err(Unread::NotOurs);
        }
        if bytes.iter().all(u8::is_ascii_whitespace) {
            return Ok(OwnRecord::default());
        }
        OwnRecord::from_value(serde_json::from_slice(bytes).map_err(|_| Unread::NotOurs)?)
    }

    fn from_value(value: Value) -> Result<OwnRecord, Unread> {
        let Value::Object(mut other) = value else { return Err(Unread::NotOurs) };
        match other.remove("v").as_ref().and_then(Value::as_u64) {
            Some(VERSION) => {}
            Some(newer) if newer > VERSION => return Err(Unread::Newer),
            _ => return Err(Unread::NotOurs),
        }
        let mut part = |of: Of, name: &str| match other.remove(name) {
            None => Ok(Part::default()),
            Some(Value::Array(values)) => Ok(Part::read(of, values)),
            Some(_) => Err(Unread::NotOurs),
        };
        Ok(OwnRecord { pairs: part(Of::Pairs, PAIRS)?, words: part(Of::Words, WORDS)?, other: Arc::new(other) })
    }

    fn to_value(&self) -> Value {
        let mut out = (*self.other).clone();
        out.insert("v".into(), json!(VERSION));
        for (name, part, of) in [(PAIRS, &self.pairs, Of::Pairs), (WORDS, &self.words, Of::Words)] {
            if !part.items.is_empty() || !part.unread.is_empty() {
                out.insert(name.into(), Value::Array(part.write(of)));
            }
        }
        Value::Object(out)
    }

    /// The file, unless it would be larger than [`MAX_BYTES`].
    pub fn to_file(&self) -> Option<Vec<u8>> {
        serde_json::to_vec(&self.to_value()).ok().filter(|bytes| bytes.len() <= MAX_BYTES)
    }

    /// Whether the two lists have room for all of it, what was removed of the starting list too.
    pub fn fits(&self) -> bool {
        let kept_out = self.pairs.items.values().filter(|i| i.gone && i.starter).count();
        self.pairs.live().filter(|i| !i.starter).count() <= MAX_ENTRIES && kept_out <= MAX_ENTRIES && self.words.live().count() <= MAX_WORDS
    }

    /// This computer's record and the one that was read from the server, `theirs`, as one: of each
    /// text what was said last, and what a newer version wrote there.
    #[must_use]
    pub fn merge(&self, theirs: &OwnRecord) -> OwnRecord {
        let part = |ours: &Part, theirs: &Part| {
            let mut items = theirs.items.clone();
            for item in ours.items.iter().filter(|(key, item)| theirs.items.get(*key) != Some(*item)).map(|(_, item)| item) {
                put(Arc::make_mut(&mut items), item.clone());
            }
            Part { items, unread: theirs.unread.clone() }
        };
        OwnRecord { pairs: part(&self.pairs, &theirs.pairs), words: part(&self.words, &theirs.words), other: theirs.other.clone() }
    }

    /// Without the removals that needn't be kept any more. `now` is this computer's clock, in
    /// milliseconds; one that runs years ahead by itself ends nothing: the time is no later than
    /// that of the newest change.
    #[must_use]
    pub fn pruned(&self, now: u64) -> OwnRecord {
        let newest = self.pairs.items.values().chain(self.words.items.values()).map(|i| i.at).max().unwrap_or(0);
        let before = now.min(newest).saturating_sub(KEEP_REMOVED);
        let mut out = self.clone();
        out.pairs.prune(before);
        out.words.prune(before);
        out
    }

    /// Note what the owner did to the two lists since the record last had them, at `now` (this
    /// computer's clock, in milliseconds). `first`: nothing was noted by this run before; where the
    /// record is empty too, nobody knows how old what is in the lists is, and it is dated 0. Whether
    /// anything was new.
    pub fn note(&mut self, list: &List, words: &[String], now: u64, first: bool) -> bool {
        let now = if first && self.is_empty() { 0 } else { now };
        let mut fresh: Vec<Item> = Vec::new();
        let mut here: HashSet<String> = HashSet::new();
        for entry in list.iter() {
            let key = key(&entry.replace);
            let item = Item { text: entry.replace.clone(), with: entry.with.clone(), starter: entry.starter, ..Item::default() };
            let known = self.pairs.items.get(&key);
            // (What came with the starting list is said only where something else was before.)
            if known.map_or(!entry.starter, |known| !known.says_as(&item)) {
                fresh.push(item);
            }
            here.insert(key);
        }
        for text in list.removed() {
            let key = key(text);
            if self.pairs.items.get(&key).is_none_or(|known| !known.gone) {
                fresh.push(Item { text: text.to_string(), starter: true, gone: true, ..Item::default() });
            }
            here.insert(key);
        }
        let lost = |part: &Part, here: &HashSet<String>| -> Vec<Item> {
            let lost = part.items.iter().filter(|(key, item)| !item.gone && !here.contains(*key));
            lost.map(|(_, item)| Item { gone: true, with: String::new(), ..item.clone() }).collect()
        };
        fresh.extend(lost(&self.pairs, &here));
        let mut changed = !fresh.is_empty();
        for item in fresh {
            self.pairs.date(item, now);
        }
        let (mut fresh, mut here) = (Vec::new(), HashSet::new());
        for word in words {
            let key = key(word);
            if clean_word(word).as_ref() == Some(word) && self.words.items.get(&key).is_none_or(|known| known.gone) && !here.contains(&key) {
                fresh.push(Item { text: word.clone(), ..Item::default() });
            }
            here.insert(key);
        }
        fresh.extend(lost(&self.words, &here));
        changed |= !fresh.is_empty();
        for item in fresh {
            self.words.date(item, now);
        }
        changed
    }

    /// The two lists as the record has them, from `list` and `words`, whose own changes were noted
    /// ([`OwnRecord::note`]). Words that are new come after the others.
    pub fn give(&self, list: &List, words: &[String]) -> (List, Vec<String>) {
        let mut list = list.clone();
        // (Those that go make room for those that come.)
        for item in self.pairs.items.values().filter(|i| i.gone) {
            list.remove_for_good(&item.text, item.starter);
        }
        // (And so do those that are the starting list's again, which take none of it.)
        for item in self.pairs.live().filter(|i| i.starter) {
            let _ = list.set_starter(&item.text, &item.with);
        }
        for item in self.pairs.live().filter(|i| !i.starter) {
            let _ = list.set(&item.text, &item.with);
        }
        let said = |word: &String| self.words.items.get(&key(word));
        let mut out: Vec<String> = words.iter().filter(|word| said(word).is_none_or(|item| !item.gone)).cloned().collect();
        let here: HashSet<String> = out.iter().map(|word| key(word)).collect();
        let mut new: Vec<&Item> = self.words.items.iter().filter(|(key, item)| !item.gone && !here.contains(*key)).map(|(_, item)| item).collect();
        new.sort_by(|a, b| (a.at, &a.text).cmp(&(b.at, &b.text)));
        out.extend(new.into_iter().map(|item| item.text.clone()));
        (list, out)
    }
}

/// As the settings keep it: as the file.
impl Serialize for OwnRecord {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.to_value().serialize(s)
    }
}

/// From the settings: what can't be read there is as if nothing had been noted.
impl<'de> Deserialize<'de> for OwnRecord {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<OwnRecord, D::Error> {
        Ok(OwnRecord::from_value(Value::deserialize(d)?).unwrap_or_default())
    }
}

/// What a host is asked: the account's server, and this computer's record.
#[derive(Clone, Default)]
pub struct OwnRecordAsk {
    /// The account's calendar and contacts homes ([`crate::DavServer`]): where its server is.
    pub homes: Vec<String>,
    pub username: String,
    /// The certificate the owner trusts there ([`crate::DavServer::trusted`]).
    pub trusted: String,
    pub record: OwnRecord,
    /// This computer's clock, in milliseconds.
    pub now: u64,
}

/// Why the server hasn't got the record as it is here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OwnRecordProblem {
    /// It has.
    #[default]
    None,
    /// It keeps no files for the account, or none that can be written without the danger of writing
    /// over another computer's.
    NoStorage,
    /// It takes no change: not allowed, or no room.
    Refused,
    /// Both together are more than the lists or a file may hold.
    TooLarge,
    /// What is there isn't a record, or one of a newer version that this one must leave alone.
    Unreadable,
    /// It refused the password.
    WrongPassword,
    /// Not now: no answer, no password, a certificate that isn't trusted, an error.
    NotNow,
}

/// What came of it.
#[derive(Clone, Debug, Default)]
pub struct OwnRecordDone {
    /// Both records as one. (Also where the server only let it be read.)
    pub record: Option<OwnRecord>,
    pub problem: OwnRecordProblem,
    /// How long the server asked to be left alone, in seconds.
    pub wait: u64,
}

#[cfg(test)]
#[path = "own_record_tests.rs"]
mod tests;
