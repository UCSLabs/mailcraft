// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The header lines that stay on a message ([`HeaderLines`]): a list of `(name, value)` in what
//! it does and how it is written, held as one piece of text: a mailbox keeps them for every
//! message (#2883).

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Header lines, in order.
///
/// Each line is its name and its value, each after its length ([`put_len`]); a name that is one
/// of [`crate::headers::WORKING`], written as it is there, is only its place in that list. The
/// text is made here alone and never read from outside; read back, a length that doesn't fit ends
/// the list.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct HeaderLines(Option<Box<str>>);

/// Write `n` as characters of six bits each, the lowest first, all but the last with bit 6 set:
/// one byte each in the text, so that every piece begins where a character does.
fn put_len(out: &mut String, mut n: usize) {
    while n > 63 {
        out.push(char::from(64 | (n & 63) as u8));
        n >>= 6;
    }
    out.push(char::from(n as u8));
}

/// Read what [`put_len`] wrote off the front of `text`.
fn take_len(text: &mut &str) -> Option<usize> {
    let (mut n, mut shift) = (0usize, 0u32);
    for (at, b) in text.bytes().enumerate() {
        n |= usize::from(b & 63).checked_shl(shift)?;
        if b & 64 == 0 {
            *text = text.get(at.checked_add(1)?..)?;
            return Some(n);
        }
        shift = shift.checked_add(6)?;
    }
    None
}

/// Take `n` bytes off the front of `text`.
fn take<'a>(text: &mut &'a str, n: usize) -> Option<&'a str> {
    let (head, rest) = text.split_at_checked(n)?;
    *text = rest;
    Some(head)
}

fn put(out: &mut String, name: &str, value: &str) {
    match crate::headers::WORKING.iter().position(|w| *w == name) {
        // (0: a name of its own follows.)
        Some(at) => put_len(out, at.saturating_add(1)),
        None => {
            put_len(out, 0);
            put_len(out, name.len());
            out.push_str(name);
        }
    }
    put_len(out, value.len());
    out.push_str(value);
}

/// The lines of a [`HeaderLines`], in order.
#[derive(Clone)]
pub struct Iter<'a>(&'a str);

impl<'a> Iterator for Iter<'a> {
    type Item = (&'a str, &'a str);

    fn next(&mut self) -> Option<Self::Item> {
        let name = match take_len(&mut self.0)?.checked_sub(1) {
            Some(at) => crate::headers::WORKING.get(at).copied()?,
            None => {
                let n = take_len(&mut self.0)?;
                take(&mut self.0, n)?
            }
        };
        let n = take_len(&mut self.0)?;
        Some((name, take(&mut self.0, n)?))
    }
}

impl HeaderLines {
    pub fn iter(&self) -> Iter<'_> {
        Iter(self.0.as_deref().unwrap_or(""))
    }

    /// About how much they take in memory.
    pub(crate) fn text_len(&self) -> usize {
        self.0.as_deref().map_or(0, str::len)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    pub fn len(&self) -> usize {
        self.iter().count()
    }

    /// Put a line after the others.
    pub fn push(&mut self, (name, value): (String, String)) {
        let mut text = self.0.take().map_or_else(String::new, String::from);
        put(&mut text, &name, &value);
        self.0 = Some(text.into_boxed_str());
    }

    /// Take every line away.
    pub fn clear(&mut self) {
        self.0 = None;
    }

    /// Keep the lines `keep` says yes to.
    pub fn retain(&mut self, mut keep: impl FnMut((&str, &str)) -> bool) {
        if self.iter().all(&mut keep) {
            return;
        }
        *self = self.iter().filter(|line| keep(*line)).collect();
    }

    /// The lines as a list of their own.
    pub fn to_vec(&self) -> Vec<(String, String)> {
        self.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect()
    }

    /// The bytes they take in memory.
    pub fn bytes(&self) -> usize {
        self.0.as_ref().map_or(0, |text| text.len())
    }
}

impl<'a> FromIterator<(&'a str, &'a str)> for HeaderLines {
    fn from_iter<I: IntoIterator<Item = (&'a str, &'a str)>>(lines: I) -> Self {
        let mut text = String::new();
        lines.into_iter().for_each(|(name, value)| put(&mut text, name, value));
        HeaderLines((!text.is_empty()).then(|| text.into_boxed_str()))
    }
}

impl FromIterator<(String, String)> for HeaderLines {
    fn from_iter<I: IntoIterator<Item = (String, String)>>(lines: I) -> Self {
        lines.into_iter().collect::<Vec<_>>().into()
    }
}

impl From<Vec<(String, String)>> for HeaderLines {
    fn from(lines: Vec<(String, String)>) -> Self {
        lines.iter().map(|(name, value)| (name.as_str(), value.as_str())).collect()
    }
}

impl Extend<(String, String)> for HeaderLines {
    fn extend<I: IntoIterator<Item = (String, String)>>(&mut self, lines: I) {
        lines.into_iter().for_each(|line| self.push(line));
    }
}

impl PartialEq<HeaderLines> for Vec<(String, String)> {
    fn eq(&self, other: &HeaderLines) -> bool {
        self.iter().map(|(name, value)| (name.as_str(), value.as_str())).eq(other)
    }
}

impl<'a> IntoIterator for &'a HeaderLines {
    type Item = (&'a str, &'a str);
    type IntoIter = Iter<'a>;

    fn into_iter(self) -> Iter<'a> {
        self.iter()
    }
}

impl std::fmt::Debug for HeaderLines {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self).finish()
    }
}

impl Serialize for HeaderLines {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self)
    }
}

impl<'de> Deserialize<'de> for HeaderLines {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Vec::<(String, String)>::deserialize(deserializer).map(Into::into)
    }
}
