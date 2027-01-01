// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Something few messages have ([`Rare`]): an `Option<T>` in what it does and how it is written,
//! that takes one word of the message without it, however large `T` is. A mailbox keeps every
//! message's record in memory (#2883), and the room for a snooze, a draft's marker or a key to
//! sign with was set aside in each of them.

use std::ops::{Deref, DerefMut};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// An `Option<T>` kept apart from the record it belongs to while there is something in it.
#[derive(Clone)]
pub struct Rare<T: 'static>(Option<Box<Option<T>>>);

impl<T> Rare<T> {
    const NOTHING: &'static Option<T> = &None;

    /// What is there, leaving nothing (`Option::take`, without making room for what isn't there).
    pub fn take(&mut self) -> Option<T> {
        self.0.take().and_then(|kept| *kept)
    }

    /// What is there, to change it (`Option::as_mut`, without making room for what isn't there).
    pub fn as_mut(&mut self) -> Option<&mut T> {
        self.0.as_deref_mut().and_then(Option::as_mut)
    }

    /// What is there.
    pub fn into_option(self) -> Option<T> {
        self.0.and_then(|kept| *kept)
    }
}

impl<T> Default for Rare<T> {
    fn default() -> Self {
        Rare(None)
    }
}

impl<T> Deref for Rare<T> {
    type Target = Option<T>;

    fn deref(&self) -> &Option<T> {
        self.0.as_deref().unwrap_or(Self::NOTHING)
    }
}

impl<T> DerefMut for Rare<T> {
    fn deref_mut(&mut self) -> &mut Option<T> {
        self.0.get_or_insert_with(Box::default)
    }
}

impl<T> From<Option<T>> for Rare<T> {
    fn from(value: Option<T>) -> Self {
        Rare(value.map(|v| Box::new(Some(v))))
    }
}

impl<T> From<T> for Rare<T> {
    fn from(value: T) -> Self {
        Some(value).into()
    }
}

impl<T: PartialEq> PartialEq for Rare<T> {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl<T: Eq> Eq for Rare<T> {}

impl<T: PartialEq> PartialEq<Option<T>> for Rare<T> {
    fn eq(&self, other: &Option<T>) -> bool {
        **self == *other
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for Rare<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (**self).fmt(f)
    }
}

impl<T: Serialize> Serialize for Rare<T> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        (**self).serialize(s)
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Rare<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Option::<T>::deserialize(d).map(Rare::from)
    }
}
