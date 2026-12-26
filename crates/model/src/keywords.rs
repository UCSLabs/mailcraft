// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A message's categories, and its forwarded mark, as the keywords an IMAP server keeps with it
//! (RFC 3501, section 2.3.2).
//!
//! A keyword is one word of printable ASCII, and a category's name is any text. What a keyword
//! can't hold is written as `&` and two hexadecimal digits for each byte of its UTF-8 (`Project
//! Red` is `Project&20Red`), and so are an `&` of the name itself and a `$` it begins with, which
//! keywords with a meaning of their own begin with. A server that keeps categories of other
//! protocols as keywords writes them so too. A keyword that isn't written this way is the name of
//! its category as it stands.
//!
//! A server may change the letter case of a keyword: the capitals are the list of categories'.
//! What the server last said of a message ([`ServerKeywords`]) tells a change made here from one
//! made there, as [`crate::Message::synced`] does for its flags.

use serde::{Deserialize, Serialize};

use crate::Message;
use crate::remote::category_name;
use crate::sync::same_category;

/// Longest keyword sent to a server or taken from one, in bytes.
pub const MAX_KEYWORD: usize = 128;
/// Most keywords of one message taken from a server at a time.
pub const MAX_KEYWORDS: usize = 64;
/// Most kept of one message in each list of [`ServerKeywords`]: more than a message's header can
/// bring with it (500), so that none is left out of `came_with` and sent as if the owner gave it.
const MAX_KEPT: usize = 1000;
/// The keyword of a message that was forwarded (registered by RFC 5788).
pub const FORWARDED: &str = "$Forwarded";

/// Keywords with a meaning of their own that don't begin with a `$`, as mail programs and spam
/// filters set them: never a category.
const SYSTEM: [&str; 8] = ["junk", "nonjunk", "notjunk", "junkrecorded", "forwarded", "redirected", "mdnsent", "receipt-handled"];

/// What an IMAP server last said of a message's keywords.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ServerKeywords {
    /// Those that are a category's or the forwarded mark's, as the server writes them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<String>,
    /// Those whose difference from what the message has here isn't sent: the server doesn't keep
    /// them, or won't take them off.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub kept_here: Vec<String>,
    /// Those of the categories that came with the message itself and the owner never gave it:
    /// they aren't sent, to any server.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub came_with: Vec<String>,
    /// A keyword the server doesn't list may have been lost, and wasn't taken off: the message
    /// was moved since, or the server said yes and wasn't seen to keep it.
    #[serde(skip_serializing_if = "is_false")]
    pub moved: bool,
    /// Of a message just come down: it may have more than `words` says ([`is_cut`]).
    #[serde(skip_serializing_if = "is_false")]
    pub cut: bool,
}

impl ServerKeywords {
    pub fn is_empty(&self) -> bool {
        self.lists().iter().all(|list| list.is_empty()) && !self.moved && !self.cut
    }

    fn lists(&self) -> [&Vec<String>; 3] {
        [&self.words, &self.kept_here, &self.came_with]
    }

    /// The owner puts the category `name` on the message or takes it off: the server is asked
    /// (again) to do so too.
    pub fn ask_again(&mut self, name: &str) {
        self.kept_here.retain(|word| !means(word, name));
        self.came_with.retain(|word| !means(word, name));
    }

    /// What [`ServerKeywords::ask_again`] did between `was` and `is` is undone; what the server
    /// said since stays.
    pub fn take_back(&mut self, was: &ServerKeywords, is: &ServerKeywords) {
        for (list, was, is) in [(&mut self.kept_here, &was.kept_here, &is.kept_here), (&mut self.came_with, &was.came_with, &is.came_with)] {
            list.retain(|word| has(was, word) || !has(is, word));
            for word in was.iter().filter(|word| !has(is, word) && !has(&self.words, word)) {
                if !has(list, word) {
                    list.push(word.clone());
                }
            }
        }
    }

    /// The server has the message anew (another version of a draft, say), without the keywords it
    /// had: they are put on it again, and not taken for ones taken off there.
    pub fn there_anew(&mut self) {
        // (With none known too: one given here may go up before the message is looked at again.)
        self.moved = true;
    }

    /// The message is another account's, or a copy: no server said anything of it yet. What came
    /// with it still isn't the owner's.
    pub fn elsewhere(&mut self) {
        *self = ServerKeywords { came_with: std::mem::take(&mut self.came_with), ..Default::default() };
    }

    /// What the server took on: `added` and `removed` are done there, and `kept_here` stay as they
    /// are on this computer.
    pub fn took(&mut self, added: &[String], removed: &[String], kept_here: &[String]) {
        self.words.retain(|word| !has(removed, word));
        for word in added {
            if !has(&self.words, word) {
                self.words.push(word.clone());
            }
        }
        for word in kept_here {
            if !has(&self.kept_here, word) {
                self.kept_here.push(word.clone());
            }
        }
        self.tidy();
    }

    /// Whether [`ServerKeywords::tidy`] would leave it as it is.
    pub fn is_tidy(&self) -> bool {
        self.lists().iter().all(|list| list.len() <= MAX_KEPT && list.iter().all(|word| meaning(word).is_some()))
    }

    /// No more, and none longer, than are kept: a file or an answer can say anything.
    pub fn tidy(&mut self) {
        for list in [&mut self.words, &mut self.kept_here, &mut self.came_with] {
            list.retain(|word| meaning(word).is_some());
            list.truncate(MAX_KEPT);
        }
    }
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// What a keyword says of a message.
enum Meaning {
    Forwarded,
    Category(String),
}

fn meaning(word: &str) -> Option<Meaning> {
    if word.eq_ignore_ascii_case(FORWARDED) { Some(Meaning::Forwarded) } else { category_of(word).map(Meaning::Category) }
}

/// Whether `list` has the keyword `word`, whatever the letter case.
fn has(list: &[String], word: &str) -> bool {
    list.iter().any(|w| w.eq_ignore_ascii_case(word))
}

/// Whether the keyword `word` is the category `name`'s.
fn means(word: &str, name: &str) -> bool {
    category_of(word).is_some_and(|category| same_category(&category, name))
}

/// Whether a keyword holds `b` as it is.
fn is_plain(b: u8) -> bool {
    b.is_ascii_graphic() && !matches!(b, b'&' | b'(' | b')' | b'{' | b'%' | b'*' | b'"' | b'\\' | b']')
}

fn is_system(word: &str) -> bool {
    word.starts_with(['$', '\\']) || SYSTEM.iter().any(|s| word.eq_ignore_ascii_case(s))
}

/// The keyword of the category `name`; `None` when it has none: the name is too long for one, or
/// means something else to mail programs (`Junk`).
pub fn keyword_of(name: &str) -> Option<String> {
    let mut word = String::new();
    for (at, b) in name.bytes().enumerate() {
        if is_plain(b) && !(at == 0 && b == b'$') {
            word.push(char::from(b));
        } else {
            word.push_str(&format!("&{b:02x}"));
        }
        if word.len() > MAX_KEYWORD {
            return None;
        }
    }
    (!word.is_empty() && !is_system(&word)).then_some(word)
}

/// The name of the category a server's keyword is, in the server's letter case; `None` for a flag
/// or a keyword with a meaning of its own, and for one that couldn't be sent back.
pub fn category_of(word: &str) -> Option<String> {
    let sendable = word.len() <= MAX_KEYWORD && word.bytes().all(|b| b == b'&' || is_plain(b));
    if word.is_empty() || !sendable || is_system(word) {
        return None;
    }
    category_name(&unescaped(word).unwrap_or_else(|| word.to_string()))
}

/// `word` with its `&hh` read; `None` when it isn't written that way.
fn unescaped(word: &str) -> Option<String> {
    let mut bytes = word.bytes();
    let mut out = Vec::with_capacity(word.len());
    while let Some(b) = bytes.next() {
        if b == b'&' {
            let mut digit = || bytes.next().and_then(|d| char::from(d).to_digit(16)).and_then(|d| u8::try_from(d).ok());
            out.push(digit()?.checked_mul(16)?.checked_add(digit()?)?);
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).ok()
}

/// Of a message's flags as its server lists them, the keywords that are a category's or the
/// forwarded mark's, each once.
pub fn known(flags: &[String]) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    for flag in flags.iter().take(MAX_KEYWORDS) {
        if meaning(flag).is_some() && !has(&words, flag) {
            words.push(flag.clone());
        }
    }
    words
}

/// Whether a message may have more flags than were read of it.
pub fn is_cut(flags: &[String]) -> bool {
    flags.len() >= MAX_KEYWORDS
}

/// The keywords to add to `m` on its server, and those to take away there: what was changed here
/// since the server last said. A category that isn't on the list (`listed`) isn't one the owner
/// gave the message, and isn't sent.
pub fn changes(m: &Message, listed: impl Fn(&str) -> bool) -> (Vec<String>, Vec<String>) {
    let (mut add, mut remove) = (Vec::new(), Vec::new());
    let there = &m.keywords;
    if m.categories.is_empty() && !m.forwarded && there.words.is_empty() {
        return (add, remove);
    }
    let sent = |word: &str| !has(&there.kept_here, word) && !has(&there.came_with, word);
    for name in &m.categories {
        if there.words.iter().any(|word| means(word, name)) {
            continue;
        }
        if let Some(word) = keyword_of(name)
            && sent(&word)
            && !has(&add, &word)
            && listed(name)
        {
            add.push(word);
        }
    }
    if m.forwarded && !has(&there.words, FORWARDED) && sent(FORWARDED) {
        add.push(FORWARDED.to_string());
    }
    for word in &there.words {
        let here = match meaning(word) {
            Some(Meaning::Forwarded) => m.forwarded,
            Some(Meaning::Category(name)) => m.has_category(&name),
            None => true,
        };
        if !here && sent(word) {
            remove.push(word.clone());
        }
    }
    (add, remove)
}

/// Take in what the server says of `m`'s keywords (`words`, as [`known`] gives them; `cut`: it may
/// have more). What came or went there since it last said comes or goes here; what was changed
/// here and hasn't gone up stays as it is here. `spelled` is how the list of categories writes a
/// name. Returns whether anything the owner sees changed.
pub fn take_in(m: &mut Message, words: &[String], cut: bool, spelled: impl Fn(&str) -> Option<String>) -> bool {
    let mut before = std::mem::take(&mut m.keywords);
    let (kept_here, came_with) = (std::mem::take(&mut before.kept_here), std::mem::take(&mut before.came_with));
    let mut there = ServerKeywords { words: words.to_vec(), kept_here, came_with, ..Default::default() };
    if cut {
        // (What isn't listed may still be there. What was known goes first, for the lists' cap.)
        let new = words.iter().filter(|word| !has(&before.words, word)).cloned();
        there.words = before.words.iter().cloned().chain(new).collect();
        there.moved = before.moved;
    }
    there.tidy();
    let mut seen = false;
    for word in &there.words {
        match meaning(word) {
            Some(Meaning::Forwarded) if !has(&before.words, FORWARDED) => {
                seen |= !m.forwarded;
                m.forwarded = true;
            }
            Some(Meaning::Category(name)) if !before.words.iter().any(|word| means(word, &name)) && !m.has_category(&name) => {
                m.categories.push(spelled(&name).unwrap_or(name));
                seen = true;
            }
            _ => {}
        }
    }
    for word in before.words.iter().filter(|word| !cut && !before.moved && !has(&there.words, word)) {
        match meaning(word) {
            Some(Meaning::Forwarded) => {
                seen |= m.forwarded;
                m.forwarded = false;
            }
            Some(Meaning::Category(name)) if !there.words.iter().any(|word| means(word, &name)) => {
                let had = m.categories.len();
                m.categories.retain(|c| !same_category(c, &name));
                seen |= had != m.categories.len();
            }
            _ => {}
        }
    }
    // What is the same on both sides again isn't kept apart any more.
    for list in [&mut there.kept_here, &mut there.came_with] {
        list.retain(|word| differs(m, word, &there.words));
    }
    m.keywords = there;
    seen
}

/// Whether the message has what `word` says and its server (`there`) doesn't, or the other way
/// round.
fn differs(m: &Message, word: &str, there: &[String]) -> bool {
    let here = match meaning(word) {
        Some(Meaning::Forwarded) => m.forwarded,
        Some(Meaning::Category(name)) => m.has_category(&name),
        None => return false,
    };
    here != has(there, word)
}

/// Whether [`take_in`] would leave `m` as it is, the server's letter case aside.
pub fn as_known(m: &Message, words: &[String]) -> bool {
    let there = &m.keywords;
    !there.moved
        && there.words.len() == words.len()
        && words.iter().all(|word| has(&there.words, word))
        && there.kept_here.iter().chain(&there.came_with).all(|word| differs(m, word, words))
}

/// A message just come down with the keywords `words`: it has their categories too, and what else
/// it came with (its sender can write categories into its header) stays on this computer.
pub fn arrived(m: &mut Message, words: &[String], spelled: impl Fn(&str) -> Option<String>) {
    let came_with = m.categories.iter().filter_map(|name| keyword_of(name)).collect();
    m.keywords = ServerKeywords { came_with, ..Default::default() };
    take_in(m, words, false, spelled);
}

/// Whether `m` has a category its server doesn't have for it, or may not have, that it would lose
/// were it to come down again (one of the list, not one it came with).
pub fn only_here(m: &Message, listed: impl Fn(&str) -> bool) -> bool {
    let there = &m.keywords;
    let any = |list: &[String], name: &str| list.iter().any(|word| means(word, name));
    m.categories.iter().any(|name| (there.moved || !any(&there.words, name)) && !any(&there.came_with, name) && listed(name))
}
