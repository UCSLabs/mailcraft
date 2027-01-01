// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Something kept for every message of a mailbox, by id ([`ById`]), in a few large pieces of
//! memory: a map's many small ones, made as a mailbox is opened, each hold on to the room of what
//! opening it took (#2883).

use std::collections::BTreeMap;

use mailcraft_model::Id;

/// Ids next to each other that lie together: 2 to the power of this.
const TOGETHER: u32 = 10;

/// A map by id.
pub(super) struct ById<T>(BTreeMap<Id, Vec<(Id, T)>>);

impl<T> Default for ById<T> {
    fn default() -> Self {
        ById(BTreeMap::new())
    }
}

impl<T> ById<T> {
    fn at(&self, id: Id) -> Option<(&Vec<(Id, T)>, usize)> {
        let part = self.0.get(&(id >> TOGETHER))?;
        part.binary_search_by_key(&id, |(id, _)| *id).ok().map(|at| (part, at))
    }

    pub fn get(&self, id: &Id) -> Option<&T> {
        self.at(*id).and_then(|(part, at)| part.get(at)).map(|(_, t)| t)
    }

    pub fn get_mut(&mut self, id: &Id) -> Option<&mut T> {
        let part = self.0.get_mut(&(*id >> TOGETHER))?;
        let at = part.binary_search_by_key(id, |(id, _)| *id).ok()?;
        part.get_mut(at).map(|(_, t)| t)
    }

    /// Puts `t` in place of what `id` had, if anything.
    pub fn insert(&mut self, id: Id, t: T) -> Option<T> {
        let part = self.0.entry(id >> TOGETHER).or_default();
        match part.binary_search_by_key(&id, |(id, _)| *id) {
            Ok(at) => part.get_mut(at).map(|(_, was)| std::mem::replace(was, t)),
            Err(at) => {
                part.insert(at, (id, t));
                None
            }
        }
    }

    pub fn remove(&mut self, id: &Id) -> Option<T> {
        let key = *id >> TOGETHER;
        let part = self.0.get_mut(&key)?;
        let at = part.binary_search_by_key(id, |(id, _)| *id).ok()?;
        let (_, was) = part.remove(at);
        if part.is_empty() {
            self.0.remove(&key);
        }
        Some(was)
    }

    /// Each in order of id.
    pub fn iter(&self) -> impl Iterator<Item = (&Id, &T)> {
        self.0.values().flatten().map(|(id, t)| (id, t))
    }

    pub fn keys(&self) -> impl Iterator<Item = Id> {
        self.iter().map(|(id, _)| *id)
    }

    pub fn values(&self) -> impl Iterator<Item = &T> {
        self.iter().map(|(_, t)| t)
    }
}

impl<T> FromIterator<(Id, T)> for ById<T> {
    fn from_iter<I: IntoIterator<Item = (Id, T)>>(all: I) -> Self {
        let mut map = ById::default();
        for (id, t) in all {
            map.insert(id, t);
        }
        map.0.values_mut().for_each(Vec::shrink_to_fit);
        map
    }
}

#[cfg(test)]
#[path = "store_by_id_tests.rs"]
mod tests;
