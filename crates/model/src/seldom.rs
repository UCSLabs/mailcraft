// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A list or a text that few messages have ([`Seldom`]), such as a Bcc or a warning dismissed: one
//! word of the message's record while there is nothing in it, not three (#2883). It reads, is
//! changed and is written as the list or the text it holds.

use std::ops::{Deref, DerefMut};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// What [`Seldom`] can hold: something that can be empty, and is most of the time.
pub trait Empty: Default + 'static {
    const EMPTY: &'static Self;
    fn is_empty(&self) -> bool;
    /// Give back the room beyond what is in it.
    fn fit(&mut self);
}

impl<T: 'static> Empty for Vec<T> {
    const EMPTY: &'static Self = &Vec::new();

    fn is_empty(&self) -> bool {
        self.is_empty()
    }

    fn fit(&mut self) {
        self.shrink_to_fit();
    }
}

impl Empty for String {
    const EMPTY: &'static Self = &String::new();

    fn is_empty(&self) -> bool {
        self.is_empty()
    }

    fn fit(&mut self) {
        self.shrink_to_fit();
    }
}

/// A `T` kept apart from the record it belongs to while there is something in it.
#[derive(Clone)]
pub struct Seldom<T: Empty>(Option<Box<T>>);

impl<T: Empty> Seldom<T> {
    pub fn into_inner(self) -> T {
        self.0.map(|kept| *kept).unwrap_or_default()
    }

    /// Give back the room beyond what is in it: all of it, when there is nothing.
    pub fn fit(&mut self) {
        match &mut self.0 {
            Some(kept) if !kept.is_empty() => kept.fit(),
            _ => self.0 = None,
        }
    }
}

impl<T: Empty> Default for Seldom<T> {
    fn default() -> Self {
        Seldom(None)
    }
}

impl<T: Empty> Deref for Seldom<T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.0.as_deref().unwrap_or(T::EMPTY)
    }
}

impl<T: Empty> DerefMut for Seldom<T> {
    fn deref_mut(&mut self) -> &mut T {
        self.0.get_or_insert_with(Box::default)
    }
}

impl<T: Empty> From<T> for Seldom<T> {
    fn from(value: T) -> Self {
        Seldom((!value.is_empty()).then(|| Box::new(value)))
    }
}

impl From<&str> for Seldom<String> {
    fn from(value: &str) -> Self {
        value.to_string().into()
    }
}

impl<T: Empty + PartialEq> PartialEq for Seldom<T> {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl<T: Empty + Eq> Eq for Seldom<T> {}

impl<T: Empty + PartialEq> PartialEq<T> for Seldom<T> {
    fn eq(&self, other: &T) -> bool {
        **self == *other
    }
}

impl PartialEq<str> for Seldom<String> {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for Seldom<String> {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl<T: PartialEq<U> + 'static, U, const N: usize> PartialEq<[U; N]> for Seldom<Vec<T>> {
    fn eq(&self, other: &[U; N]) -> bool {
        self.as_slice() == other
    }
}

impl<T: Empty + std::hash::Hash> std::hash::Hash for Seldom<T> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        (**self).hash(state);
    }
}

impl<T: Empty + std::fmt::Debug> std::fmt::Debug for Seldom<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (**self).fmt(f)
    }
}

impl std::fmt::Display for Seldom<String> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.pad(self)
    }
}

impl<T: 'static> FromIterator<T> for Seldom<Vec<T>> {
    fn from_iter<I: IntoIterator<Item = T>>(items: I) -> Self {
        items.into_iter().collect::<Vec<T>>().into()
    }
}

impl<T: 'static> IntoIterator for Seldom<Vec<T>> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;

    fn into_iter(self) -> Self::IntoIter {
        self.into_inner().into_iter()
    }
}

impl<'a, T: 'static> IntoIterator for &'a Seldom<Vec<T>> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a, T: 'static> IntoIterator for &'a mut Seldom<Vec<T>> {
    type Item = &'a mut T;
    type IntoIter = std::slice::IterMut<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        // (Nothing is made only to be gone through.)
        self.0.as_deref_mut().map(|kept| kept.as_mut_slice()).unwrap_or_default().iter_mut()
    }
}

impl<T: Empty + Serialize> Serialize for Seldom<T> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        (**self).serialize(s)
    }
}

impl<'de, T: Empty + Deserialize<'de>> Deserialize<'de> for Seldom<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        T::deserialize(d).map(Seldom::from)
    }
}
