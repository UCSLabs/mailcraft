// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Words that many messages say alike ([`Shared`]), such as the server's id of the folder a message
//! is in, or the name and address of who wrote it. Each is kept in memory once, however many
//! messages have it (#2883).

use std::collections::HashSet;
use std::ops::Deref;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Most words known at once. They come from a server or from a mailbox file somebody made, so
/// there is an end to them: past it a word is kept by the message alone.
const MAX_WORDS: usize = 65_536;
/// Most bytes of a word that is looked for among the others.
const MAX_WORD: usize = 512;
/// Words there are at least before those no message has any more are looked for.
const FEW: usize = 1024;
/// How many words are turned away between two looks for those no message has any more.
const LOOK_AGAIN: usize = 4096;

/// A text that doesn't change, kept once for all that have it. It reads as a `&str`.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Shared(Arc<str>);

#[derive(Default)]
struct Pool {
    words: HashSet<Arc<str>>,
    /// How many words there may be before those nobody has are let go of.
    look_at: usize,
    turned_away: usize,
}

impl Pool {
    fn word(&mut self, text: &str) -> Arc<str> {
        if let Some(word) = self.words.get(text) {
            return word.clone();
        }
        let word: Arc<str> = text.into();
        if self.words.len() >= MAX_WORDS {
            if self.turned_away == 0 {
                self.forget_unused();
            }
            self.turned_away = (self.turned_away + 1) % LOOK_AGAIN;
        }
        if self.words.len() >= self.look_at.max(FEW) {
            self.forget_unused();
        }
        if self.words.len() < MAX_WORDS {
            self.words.insert(word.clone());
        }
        word
    }

    fn forget_unused(&mut self) {
        self.words.retain(|w| Arc::strong_count(w) > 1);
        self.look_at = self.words.len().saturating_mul(2);
    }
}

fn pool() -> std::sync::MutexGuard<'static, Pool> {
    static POOL: OnceLock<Mutex<Pool>> = OnceLock::new();
    POOL.get_or_init(Mutex::default).lock().unwrap_or_else(PoisonError::into_inner)
}

/// Lets go of the words nothing has any more: what a message or an account that is gone said
/// doesn't stay in memory for its sake.
pub fn forget_unused() {
    pool().forget_unused();
}

impl Shared {
    pub fn new(text: &str) -> Shared {
        if text.is_empty() || text.len() > MAX_WORD {
            return Shared(text.into());
        }
        Shared(pool().word(text))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Default for Shared {
    fn default() -> Self {
        Shared::new("")
    }
}

impl Deref for Shared {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for Shared {
    fn as_ref(&self) -> &str {
        self
    }
}

impl std::borrow::Borrow<str> for Shared {
    fn borrow(&self) -> &str {
        self
    }
}

impl From<&str> for Shared {
    fn from(text: &str) -> Self {
        Shared::new(text)
    }
}

impl From<String> for Shared {
    fn from(text: String) -> Self {
        Shared::new(&text)
    }
}

impl From<&String> for Shared {
    fn from(text: &String) -> Self {
        Shared::new(text)
    }
}

impl From<Shared> for String {
    fn from(text: Shared) -> Self {
        text.to_string()
    }
}

impl PartialEq<str> for Shared {
    fn eq(&self, other: &str) -> bool {
        **self == *other
    }
}

impl PartialEq<&str> for Shared {
    fn eq(&self, other: &&str) -> bool {
        **self == **other
    }
}

impl PartialEq<String> for Shared {
    fn eq(&self, other: &String) -> bool {
        **self == **other
    }
}

impl PartialEq<Shared> for String {
    fn eq(&self, other: &Shared) -> bool {
        **self == **other
    }
}

impl PartialEq<Shared> for str {
    fn eq(&self, other: &Shared) -> bool {
        *self == **other
    }
}

impl PartialEq<Shared> for &str {
    fn eq(&self, other: &Shared) -> bool {
        **self == **other
    }
}

impl std::fmt::Display for Shared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.pad(self)
    }
}

impl std::fmt::Debug for Shared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (**self).fmt(f)
    }
}

impl Serialize for Shared {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self)
    }
}

impl<'de> Deserialize<'de> for Shared {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d).map(Shared::from)
    }
}

#[cfg(test)]
#[path = "shared_tests.rs"]
mod tests;
