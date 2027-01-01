// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The messages of a mailbox by id ([`Messages`]), as a map that is cheap to copy and to
//! compare with a copy: the ids are kept in chunks of [`CHUNK`] consecutive ids, each chunk
//! shared between the copies of the map until one of them changes it.
//!
//! Every command that changes the mailbox keeps a copy of it to undo to and compares the two
//! afterwards. With one map of a few hundred thousand messages, the copy, the comparisons and
//! letting go of the copy took 80 to 100 ms at each change (a flag, a move, what a
//! synchronisation brought); with chunks a copy is a few hundred shared chunks, and a
//! comparison looks only into the chunks that aren't shared.

use std::collections::BTreeMap;
use std::collections::btree_map;
use std::ops::{Bound, RangeBounds};
use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{Id, Message};

/// How many consecutive ids a chunk holds, as a power of two.
const SHIFT: u32 = 10;
/// How many consecutive ids a chunk holds.
pub const CHUNK: u64 = 1 << SHIFT;

pub use crate::chunk::{AtHand, Chunk, ChunkStamp, Known, OneAtHand, Trait, memory_damaged, name_hash};

fn chunk_of(id: Id) -> Id {
    id >> SHIFT
}

/// The messages of a mailbox by id: a `BTreeMap<Id, crate::Mail>` in what it does and how it
/// is written to a file, in chunks shared between copies. No chunk is ever empty, so two maps
/// with the same messages have the same chunks.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Messages {
    chunks: BTreeMap<Id, Arc<Chunk>>,
    len: usize,
    originals: Originals,
}

/// The bytes of originals (#30) the map holds, kept as a running total ([`Messages::originals_size`]):
/// each chunk's share, and the chunks changed since (any way of changing one marks it), whose
/// shares are worked out again when the total is next asked for. A total is thus at most a
/// chunk's work, however many messages the map holds. Not part of what the map is: two maps
/// with the same messages are equal whatever each has worked out.
#[derive(Clone, Default)]
struct Originals {
    per_chunk: BTreeMap<Id, u64>,
    stale: std::collections::BTreeSet<Id>,
    total: u64,
}

impl PartialEq for Originals {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Originals {}

/// Chunks being packed on another thread ([`Messages::to_pack`]).
#[derive(Default)]
pub struct Packing(Vec<(Id, Arc<Chunk>, Option<Arc<Chunk>>)>);

impl Packing {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Packs them. The map they are of goes on being read and changed.
    pub fn pack(&mut self) {
        for (_, chunk, packed) in &mut self.0 {
            *packed = chunk.put_away().map(Arc::new);
        }
    }
}

fn of_server_folder(m: &crate::Message, account: Id, folder: &str) -> bool {
    m.account == account && m.server.as_ref().is_some_and(|s| s.folder == *folder)
}

/// A message that differs between two maps ([`Messages::changes`]): as it was, and as it is.
/// `None` for one that isn't there.
pub type Change<'a> = (Id, Option<&'a crate::Mail>, Option<&'a crate::Mail>);

impl Messages {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.len
    }

    /// How many bytes of originals (`Message::original`, #30) the messages hold, in memory or
    /// kept outside it: a running total, brought up to date for the chunks changed since it was
    /// last asked for.
    pub fn originals_size(&mut self) -> u64 {
        let o = &mut self.originals;
        for key in std::mem::take(&mut o.stale) {
            let share = self
                .chunks
                .get(&key)
                .map_or(0, |c| c.values().filter_map(|m| m.original.as_ref()).map(crate::Original::size).fold(0u64, u64::saturating_add));
            let was = if share == 0 { o.per_chunk.remove(&key) } else { o.per_chunk.insert(key, share) };
            o.total = o.total.saturating_sub(was.unwrap_or(0)).saturating_add(share);
        }
        o.total
    }

    /// The chunks, in order: for an index of the messages that follows the map chunk by chunk
    /// (the engine's conversations, the mail whose rules wait): one that is the same allocation
    /// as before holds the same messages, and no chunk is ever empty. A new one follows them with
    /// a [`crate::chunk_follower::ChunkFollower`], as the known correspondents of the sender
    /// warnings and the word index do.
    pub fn chunks(&self) -> &BTreeMap<Id, Arc<Chunk>> {
        &self.chunks
    }

    /// The key in [`Messages::chunks`] of the chunk that holds message `id`, when it is there.
    pub fn chunk_key(id: Id) -> Id {
        chunk_of(id)
    }

    /// The messages that have `what`, in order of id: chunks put away with none are passed over.
    pub fn with(&self, what: Trait) -> impl Iterator<Item = &crate::Mail> {
        self.chunks.values().filter(move |c| c.may_have(what)).flat_map(|c| c.asked().values()).filter(move |m| what.of(m))
    }

    /// The messages that have one of `what`, in order of id, each once.
    pub fn with_any<'a>(&'a self, what: &'a [Trait]) -> impl Iterator<Item = &'a crate::Mail> {
        let has = move |m: &&'a crate::Mail| what.iter().any(|t| t.of(m));
        self.chunks.values().filter(move |c| what.iter().any(|t| c.may_have(*t))).flat_map(|c| c.asked().values()).filter(has)
    }

    /// The messages that have `what`, to change: chunks with none stay as they are, and put away.
    pub fn with_mut(&mut self, what: Trait) -> impl Iterator<Item = &mut crate::Mail> {
        self.values_mut_if(move |c| c.may_have(what) && (c.asked().values().any(|m| what.of(m)))).filter(move |m| what.of(m))
    }

    /// The messages of `account` its server has in its folder `server_folder`, to change: chunks
    /// with none stay as they are, and put away.
    pub fn in_server_folder_mut<'a>(&'a mut self, account: Id, server_folder: &'a str) -> impl Iterator<Item = &'a mut crate::Mail> {
        let name = Some(name_hash(server_folder));
        self.values_mut_if(move |c| match c.at_hand() {
            AtHand::Known(known) => known.iter().any(|k| k.account == account && k.server_folder == name),
            AtHand::Whole(held) => held.values().any(|m| of_server_folder(m, account, server_folder)),
        })
        .filter(move |m| of_server_folder(m, account, server_folder))
    }

    /// Every message of the chunks `wanted` says yes to, to change.
    fn values_mut_if(&mut self, wanted: impl Fn(&Chunk) -> bool) -> impl Iterator<Item = &mut crate::Mail> {
        let stale = &mut self.originals.stale;
        self.chunks
            .iter_mut()
            .filter(move |(key, c)| {
                let wanted = wanted(c);
                if wanted {
                    stale.insert(**key);
                }
                wanted
            })
            .flat_map(|(_, c)| Chunk::make_mut(c).values_mut())
    }

    /// Takes away the messages that have `what` and that `gone` says yes to: chunks put away with
    /// none aren't unpacked.
    pub fn remove_with(&mut self, what: Trait, gone: impl Fn(&crate::Mail) -> bool) {
        let gone: Vec<Id> = self.with(what).filter(|m| gone(m)).map(|m| m.id).collect();
        for id in gone {
            self.remove(&id);
        }
    }

    /// Takes away the messages of the accounts `gone` says yes to: chunks with none aren't unpacked.
    pub fn remove_of(&mut self, gone: impl Fn(Id) -> bool) {
        let gone: Vec<Id> = self.all_at_hand().filter(|m| gone(m.account())).map(|m| m.id()).collect();
        for id in gone {
            self.remove(&id);
        }
    }

    /// Every message as it is at hand, in order of id: no chunk is unpacked for it, nor taken for
    /// read.
    pub fn all_at_hand(&self) -> impl Iterator<Item = OneAtHand<'_>> {
        self.chunks.values().flat_map(|c| c.each_of_them())
    }

    /// What is known of every message, in order of id, no chunk unpacked for it.
    pub fn known(&self) -> impl Iterator<Item = Known> {
        self.chunks.values().flat_map(|c| c.known())
    }

    /// The messages of `account` that its server has as `name`, in order of id: only their chunks
    /// are unpacked.
    pub fn on_server<'a>(&'a self, account: Id, name: &'a str) -> impl Iterator<Item = &'a crate::Mail> {
        let hash = Some(name_hash(name));
        let has = move |m: &crate::Mail| m.account == account && m.server.as_ref().is_some_and(|s| s.id == name);
        self.all_at_hand()
            .filter_map(move |m| match m {
                OneAtHand::Known(k) => (k.account == account && k.server == hash).then(|| self.get(&k.id)).flatten(),
                OneAtHand::Whole(m) => Some(m),
            })
            .filter(move |m| has(m))
    }

    /// The messages of the chunks `wanted` says yes to, in order of id: for a question asked of all
    /// the mail again and again.
    pub fn asked_of(&self, wanted: impl Fn(&Chunk) -> bool) -> impl Iterator<Item = &crate::Mail> {
        self.chunks.values().filter(move |c| wanted(c)).flat_map(|c| c.asked().values())
    }

    /// The messages in `folder`, in order of id: chunks put away with none are passed over.
    pub fn in_folder(&self, folder: Id) -> impl Iterator<Item = &crate::Mail> {
        self.chunks.values().filter(move |c| c.may_be_in(folder)).flat_map(|c| c.asked().values()).filter(move |m| m.folder == folder)
    }

    /// The messages of `account`, in order of id: chunks put away with none are passed over.
    pub fn of_account(&self, account: Id) -> impl Iterator<Item = &crate::Mail> {
        self.chunks.values().filter(move |c| c.may_be_of(account)).flat_map(|c| c.asked().values()).filter(move |m| m.account == account)
    }

    /// The messages after `from` (all: `None`) that can hold content brought into memory, in order
    /// of id: of the chunks put away, those kept beside the packed ones.
    pub fn with_content(&self, from: Option<Id>) -> impl Iterator<Item = (&Id, &crate::Mail)> {
        let first = from.map_or(Bound::Unbounded, |id| Bound::Included(chunk_of(id)));
        let after = from.map_or(Bound::Unbounded, Bound::Excluded);
        self.chunks.range((first, Bound::Unbounded)).flat_map(move |(_, c)| c.beside().range((after, Bound::Unbounded)))
    }

    /// The ids in order, no chunk unpacked for them.
    pub fn ids(&self) -> impl DoubleEndedIterator<Item = Id> {
        self.chunks.values().flat_map(|c| c.ids())
    }

    /// Unpacks the chunks put away that hold one of `ids` (`None`: all of them), on several threads
    /// where there are enough of them, for one about to go over many.
    pub fn wake(&self, ids: Option<&[Id]>) {
        const EACH: usize = 4;
        let asleep: Vec<&Arc<Chunk>> = match ids {
            None => self.chunks.values().filter(|c| c.is_away()).collect(),
            Some(ids) => {
                let keys: std::collections::BTreeSet<Id> = ids.iter().map(|id| chunk_of(*id)).collect();
                keys.iter().filter_map(|k| self.chunks.get(k)).filter(|c| c.is_away()).collect()
            }
        };
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8).min(asleep.len() / EACH);
        if threads < 2 {
            // (What reads them unpacks them.)
            return;
        }
        let next = std::sync::atomic::AtomicUsize::new(0);
        let work = || {
            while let Some(c) = asleep.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                c.wake();
            }
        };
        std::thread::scope(|scope| {
            for _ in 1..threads {
                // (One that can't be started leaves its share to the others.)
                let _ = std::thread::Builder::new().name("mail".into()).spawn_scoped(scope, work);
            }
            work();
        });
    }

    /// Puts away at once, on a few threads, the messages just read from a file, which nobody has a
    /// stamp of yet. What is known of each from then on is made as the rest goes, and lies together.
    pub fn settle(&mut self) {
        const EACH: usize = 4;
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8).min(self.chunks.len() / EACH);
        let next = std::sync::Mutex::new(self.chunks.values_mut());
        let work = || {
            loop {
                let one = next.lock().unwrap_or_else(std::sync::PoisonError::into_inner).next();
                let Some(chunk) = one else { return };
                // (A copy of the map that shares it keeps it as it is.)
                if let Some(own) = Arc::get_mut(chunk) {
                    let settled = std::mem::replace(own, Chunk::new(Default::default())).settled();
                    *own = settled;
                }
            }
        };
        std::thread::scope(|scope| {
            for _ in 1..threads {
                // (One that can't be started leaves its share to the others.)
                let _ = std::thread::Builder::new().name("mail".into()).spawn_scoped(scope, work);
            }
            work();
        });
    }

    /// The stamp of every message with what it names ([`crate::Mail::stamp_named`]), in order of id.
    pub fn stamps_named(&self) -> impl Iterator<Item = (Id, crate::Stamp)> {
        self.chunks.values().flat_map(|c| c.stamps_named())
    }

    /// Notes which chunks were read since the last look, for [`Messages::put_away`].
    pub fn look(&self) {
        self.look_after(1);
    }

    /// [`Messages::look`], after a wait `waited` times the shortest: what was in memory all along
    /// counts as looked at so many times.
    pub fn look_after(&self, waited: u8) {
        self.chunks.values().for_each(|c| c.look(waited));
    }

    /// How many chunks are in memory whole that may be put away, now or later.
    pub fn left_open(&self) -> usize {
        self.chunks.values().filter(|c| c.is_left_open()).count()
    }

    /// [`Messages::look_after`] at the chunks that aren't those of `other` too.
    pub fn look_apart_from(&self, other: &Messages, waited: u8) {
        for (key, chunk) in &self.chunks {
            if !other.chunks.get(key).is_some_and(|c| Arc::ptr_eq(c, chunk)) {
                chunk.look(waited);
            }
        }
    }

    /// Up to `most` chunks to be put away, for another thread to pack ([`Packing::pack`]) and
    /// [`Messages::adopt`] to put in their place.
    pub fn to_pack(&self, most: usize) -> Packing {
        Packing(self.chunks.iter().filter(|(_, c)| c.is_to_put_away()).take(most).map(|(key, c)| (*key, c.clone(), None)).collect())
    }

    /// Puts in place the chunks another thread packed, those that didn't change meanwhile. What was
    /// put away, for the copies of the map ([`Messages::follow`]).
    pub fn adopt(&mut self, packing: &Packing) -> PutAway {
        let mut out = PutAway::default();
        for (key, was, packed) in &packing.0 {
            let (Some(chunk), Some(packed)) = (self.chunks.get_mut(key), packed) else { continue };
            // (One read since it was looked at last is read by somebody now: it waits.)
            if Chunk::same(chunk, was) && chunk.is_to_put_away() {
                *chunk = packed.clone();
                out.0.insert(*key, packed.clone());
            }
        }
        out
    }

    /// Puts away the chunks nobody read between the last two looks, `most` of them at the most
    /// ([`Chunk`]). What was put away, for the copies of the map kept to undo to
    /// ([`Messages::follow`]).
    pub fn put_away(&mut self, most: usize) -> PutAway {
        let mut out = PutAway::default();
        for (key, chunk) in self.chunks.iter_mut().filter(|(_, c)| c.is_to_put_away()).take(most) {
            if let Some(packed) = chunk.put_away() {
                *chunk = Arc::new(packed);
                out.0.insert(*key, chunk.clone());
            }
        }
        out
    }

    /// Puts away in this copy of the map what was in another, where the two share it or differ
    /// little.
    pub fn follow(&mut self, away: &PutAway) {
        for (key, packed) in &away.0 {
            let Some(chunk) = self.chunks.get_mut(key) else { continue };
            if Chunk::same(chunk, packed) {
                *chunk = packed.clone();
            } else if let Some(beside) = chunk.put_away_beside(packed) {
                *chunk = Arc::new(beside);
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn get(&self, id: &Id) -> Option<&crate::Mail> {
        self.chunks.get(&chunk_of(*id)).and_then(|c| c.one(*id))
    }

    /// The message `id` as it is at hand, without unpacking it or counting as reading it.
    pub fn one_at_hand(&self, id: Id) -> Option<OneAtHand<'_>> {
        self.chunks.get(&chunk_of(id)).and_then(|c| c.one_at_hand(id))
    }

    /// [`Messages::one_at_hand`] of each of `ids`, in their order (in order of id, each chunk is
    /// looked for once).
    pub fn each_at_hand(&self, ids: &[Id], mut each: impl FnMut(OneAtHand<'_>)) {
        for of_chunk in ids.chunk_by(|a, b| chunk_of(*a) == chunk_of(*b)) {
            if let Some(chunk) = of_chunk.first().and_then(|id| self.chunks.get(&chunk_of(*id))) {
                chunk.each_at_hand(of_chunk, &mut each);
            }
        }
    }

    pub fn contains_key(&self, id: &Id) -> bool {
        self.chunks.get(&chunk_of(*id)).is_some_and(|c| c.has(*id))
    }

    /// The message `id` to change: its chunk is this map's own from then on (a copy, while
    /// another map shares it).
    pub fn get_mut(&mut self, id: &Id) -> Option<&mut crate::Mail> {
        let chunk = self.chunks.get_mut(&chunk_of(*id))?;
        if !chunk.has(*id) {
            return None;
        }
        self.originals.stale.insert(chunk_of(*id));
        Chunk::make_mut(chunk).get_mut(id)
    }

    /// [`Messages::get_mut`], to take from the message what it holds: how it was isn't kept to pack
    /// its chunk with, so that its files on disk can go with the next save.
    pub fn get_to_empty(&mut self, id: &Id) -> Option<&mut crate::Mail> {
        let key = chunk_of(*id);
        let chunk = self.chunks.get_mut(&key).filter(|c| c.has(*id))?;
        self.originals.stale.insert(key);
        Chunk::make_less(chunk).get_mut(id)
    }

    pub fn insert(&mut self, id: Id, message: crate::Mail) -> Option<crate::Mail> {
        self.originals.stale.insert(chunk_of(id));
        let chunk = Chunk::make_mut(self.chunks.entry(chunk_of(id)).or_insert_with(|| Arc::new(Chunk::new(Default::default()))));
        let was = chunk.insert(id, message);
        if was.is_none() {
            self.len = self.len.saturating_add(1);
        }
        was
    }

    pub fn remove(&mut self, id: &Id) -> Option<crate::Mail> {
        let key = chunk_of(*id);
        let chunk = self.chunks.get_mut(&key)?;
        if !chunk.has(*id) {
            return None;
        }
        self.originals.stale.insert(key);
        let shared = Chunk::make_less(chunk);
        let was = shared.remove(id);
        if shared.is_empty() {
            self.chunks.remove(&key);
        }
        if was.is_some() {
            self.len = self.len.saturating_sub(1);
        }
        was
    }

    pub fn clear(&mut self) {
        self.chunks.clear();
        self.len = 0;
        self.originals = Originals::default();
    }

    pub fn iter(&self) -> Iter<'_> {
        self.into_iter()
    }

    pub fn keys(&self) -> Keys<'_> {
        fn each(c: &Arc<Chunk>) -> btree_map::Keys<'_, Id, crate::Mail> {
            c.keys()
        }
        self.chunks.values().flat_map(each)
    }

    pub fn values(&self) -> Values<'_> {
        fn each(c: &Arc<Chunk>) -> btree_map::Values<'_, Id, crate::Mail> {
            c.values()
        }
        self.chunks.values().flat_map(each)
    }

    /// Every message, to change: every chunk becomes this map's own (a copy of those shared).
    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut crate::Mail> {
        self.originals.stale.extend(self.chunks.keys().copied());
        self.chunks.values_mut().flat_map(|c| Chunk::make_mut(c).values_mut())
    }

    /// [`Messages::values_mut`] with the ids.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&Id, &mut crate::Mail)> {
        self.originals.stale.extend(self.chunks.keys().copied());
        self.chunks.values_mut().flat_map(|c| Chunk::make_mut(c).iter_mut())
    }

    /// Keeps the messages `keep` says yes to. Only the chunks that lose one become this map's
    /// own.
    pub fn retain(&mut self, mut keep: impl FnMut(&Id, &crate::Mail) -> bool) {
        let mut emptied = Vec::new();
        for (key, chunk) in &mut self.chunks {
            let gone: Vec<Id> = chunk.iter().filter(|(id, m)| !keep(id, m)).map(|(id, _)| *id).collect();
            if gone.is_empty() {
                continue;
            }
            self.originals.stale.insert(*key);
            let own = Chunk::make_less(chunk);
            for id in &gone {
                own.remove(id);
            }
            self.len = self.len.saturating_sub(gone.len());
            if own.is_empty() {
                emptied.push(*key);
            }
        }
        for key in emptied {
            self.chunks.remove(&key);
        }
    }

    /// The messages whose ids are in `range`, in order of id.
    pub fn range<R: RangeBounds<Id> + Clone>(&self, range: R) -> impl DoubleEndedIterator<Item = (&Id, &crate::Mail)> {
        let low = match range.start_bound() {
            Bound::Included(id) | Bound::Excluded(id) => Bound::Included(chunk_of(*id)),
            Bound::Unbounded => Bound::Unbounded,
        };
        let high = match range.end_bound() {
            Bound::Included(id) | Bound::Excluded(id) => Bound::Included(chunk_of(*id)),
            Bound::Unbounded => Bound::Unbounded,
        };
        // (An empty range of chunks for bounds the wrong way round, as `BTreeMap::range` would
        // panic on them.)
        let ordered = match (low, high) {
            (Bound::Included(a), Bound::Included(b)) => a <= b,
            _ => true,
        };
        let chunks = if ordered { Some(self.chunks.range((low, high))) } else { None };
        chunks.into_iter().flatten().flat_map(move |(_, c)| in_range(c, range.clone()))
    }

    /// The messages of `ids`, which are in order of id (a folder's list), as [`Messages::get`]
    /// finds each, in that order: one walk through the chunks and through each of them, rather
    /// than a search from the top for each one. Ids out of order are looked up one by one.
    pub fn get_sorted<'a, 'b>(&'a self, ids: &'b [Id]) -> impl Iterator<Item = &'a crate::Mail> + use<'a, 'b> {
        let mut chunk: Option<(Id, std::iter::Peekable<btree_map::Iter<'a, Id, crate::Mail>>)> = None;
        let mut last: Option<Id> = None;
        ids.iter().filter_map(move |id| {
            if last.is_some_and(|l| l >= *id) {
                last = Some(*id);
                chunk = None;
                return self.get(id);
            }
            last = Some(*id);
            let key = chunk_of(*id);
            if chunk.as_ref().is_none_or(|(k, _)| *k != key) {
                chunk = self.chunks.get(&key).map(|c| (key, c.iter().peekable()));
            }
            let (_, it) = chunk.as_mut()?;
            while it.next_if(|(x, _)| *x < id).is_some() {}
            it.next_if(|(x, _)| *x == id).map(|(_, m)| m)
        })
    }

    /// The highest id, no chunk unpacked for it.
    pub fn last_id(&self) -> Option<Id> {
        self.chunks.values().next_back().and_then(|c| c.ids().last().copied())
    }

    pub fn last_key_value(&self) -> Option<(&Id, &crate::Mail)> {
        self.chunks.values().next_back().and_then(|c| c.last_key_value())
    }

    /// Put `new` in place of message `id` where this map has `old` itself (the same allocation),
    /// as another copy of the map (`live`) already did: a message let go of from memory there,
    /// that a copy kept to undo to holds too. The chunk becomes `live`'s own when it then holds
    /// what `live`'s holds, and copies that shared the chunk before share the new one after
    /// (`done`, kept across the copies given it). Whether it was put in place.
    pub fn put_in_place_of(&mut self, id: Id, old: &crate::Mail, new: &crate::Mail, live: &Messages, done: &mut Replaced) -> bool {
        let key = chunk_of(id);
        let Some(chunk) = self.chunks.get_mut(&key) else { return false };
        if let Some((_, _, after)) = done.chunks.iter().find(|(was, before, _)| *was == id && Chunk::same(before, chunk)) {
            *chunk = after.clone();
            self.originals.stale.insert(key);
            return true;
        }
        if !chunk.one(id).is_some_and(|m| crate::Mail::same(m, old)) {
            return false;
        }
        let mut own = crate::chunk::Held::clone(chunk);
        own.insert(id, new.clone());
        let after = match live.chunks.get(&key) {
            Some(theirs) if same_chunk(&own, theirs) => theirs.clone(),
            _ => Arc::new(chunk.changed(own)),
        };
        done.chunks.push((id, chunk.clone(), after.clone()));
        *chunk = after;
        self.originals.stale.insert(key);
        true
    }

    /// The messages that differ between `before` and this map, in order of id: in only one of
    /// them, or not the same allocation in both (which may hold the same message: a caller
    /// that cares compares them). The chunks the two share aren't looked into.
    pub fn changes<'a>(&'a self, before: &'a Messages) -> Vec<Change<'a>> {
        let mut out = Vec::new();
        let mut was = before.chunks.iter().peekable();
        let mut is = self.chunks.iter().peekable();
        loop {
            match (was.peek(), is.peek()) {
                (None, None) => break,
                (Some((a, then)), Some((b, now))) if a == b => {
                    if !Chunk::same(then, now) {
                        diff_chunks(then, now, &mut out);
                    }
                    was.next();
                    is.next();
                }
                (Some((a, then)), Some((b, _))) if a < b => {
                    out.extend(then.iter().map(|(id, m)| (*id, Some(m), None)));
                    was.next();
                }
                (Some((_, then)), None) => {
                    out.extend(then.iter().map(|(id, m)| (*id, Some(m), None)));
                    was.next();
                }
                (_, Some((_, now))) => {
                    out.extend(now.iter().map(|(id, m)| (*id, None, Some(m))));
                    is.next();
                }
            }
        }
        out
    }
}

/// The chunks [`Messages::put_in_place_of`] has replaced in the copies it was given, each with the
/// message put in place and as the chunk was and became, so that copies sharing one share its
/// replacement. (One is for one message: the same chunk with another message put in it is
/// another replacement.)
#[derive(Default)]
pub struct Replaced {
    chunks: Vec<(Id, Arc<Chunk>, Arc<Chunk>)>,
}

/// The chunks [`Messages::put_away`] put away.
#[derive(Default)]
pub struct PutAway(BTreeMap<Id, Arc<Chunk>>);

impl PutAway {
    /// How many chunks.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Whether two chunks hold the same messages, each the same allocation.
fn same_chunk(a: &crate::chunk::Held, b: &crate::chunk::Held) -> bool {
    a.len() == b.len() && a.iter().zip(b.iter()).all(|((x, m), (y, n))| x == y && crate::Mail::same(m, n))
}

/// The messages of `chunk` in `range`: none for bounds the wrong way round, as
/// `BTreeMap::range` would panic on them.
fn in_range<R: RangeBounds<Id>>(chunk: &Chunk, range: R) -> impl DoubleEndedIterator<Item = (&Id, &crate::Mail)> {
    let ordered = match (range.start_bound(), range.end_bound()) {
        (Bound::Included(a), Bound::Included(b)) => a <= b,
        (Bound::Included(a) | Bound::Excluded(a), Bound::Excluded(b)) | (Bound::Excluded(a), Bound::Included(b)) => a < b,
        _ => true,
    };
    ordered.then(|| chunk.range(range)).into_iter().flatten()
}

/// The messages that differ between two chunks of the same ids, in order of id.
fn diff_chunks<'a>(then: &'a Chunk, now: &'a Chunk, out: &mut Vec<Change<'a>>) {
    let mut was = then.iter().peekable();
    let mut is = now.iter().peekable();
    loop {
        match (was.peek(), is.peek()) {
            (None, None) => break,
            (Some((a, x)), Some((b, y))) if a == b => {
                if !crate::Mail::same(x, y) {
                    out.push((**a, Some(*x), Some(*y)));
                }
                was.next();
                is.next();
            }
            (Some((a, x)), Some((b, _))) if a < b => {
                out.push((**a, Some(*x), None));
                was.next();
            }
            (Some((a, x)), None) => {
                out.push((**a, Some(*x), None));
                was.next();
            }
            (_, Some((b, y))) => {
                out.push((**b, None, Some(*y)));
                is.next();
            }
        }
    }
}

impl std::fmt::Debug for Messages {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

impl FromIterator<(Id, crate::Mail)> for Messages {
    fn from_iter<I: IntoIterator<Item = (Id, crate::Mail)>>(iter: I) -> Self {
        let mut out = Messages::new();
        out.extend(iter);
        out
    }
}

impl Extend<(Id, crate::Mail)> for Messages {
    fn extend<I: IntoIterator<Item = (Id, crate::Mail)>>(&mut self, iter: I) {
        for (id, m) in iter {
            self.insert(id, m);
        }
    }
}

impl From<BTreeMap<Id, crate::Mail>> for Messages {
    fn from(map: BTreeMap<Id, crate::Mail>) -> Self {
        map.into_iter().collect()
    }
}

/// The messages of a map in order of id, with their ids ([`Messages::iter`]).
pub type Iter<'a> = std::iter::FlatMap<
    btree_map::Values<'a, Id, Arc<Chunk>>,
    btree_map::Iter<'a, Id, crate::Mail>,
    fn(&'a Arc<Chunk>) -> btree_map::Iter<'a, Id, crate::Mail>,
>;
/// The ids of a map in order ([`Messages::keys`]).
pub type Keys<'a> = std::iter::FlatMap<
    btree_map::Values<'a, Id, Arc<Chunk>>,
    btree_map::Keys<'a, Id, crate::Mail>,
    fn(&'a Arc<Chunk>) -> btree_map::Keys<'a, Id, crate::Mail>,
>;
/// The messages of a map in order of id ([`Messages::values`]).
pub type Values<'a> = std::iter::FlatMap<
    btree_map::Values<'a, Id, Arc<Chunk>>,
    btree_map::Values<'a, Id, crate::Mail>,
    fn(&'a Arc<Chunk>) -> btree_map::Values<'a, Id, crate::Mail>,
>;

impl<'a> IntoIterator for &'a Messages {
    type Item = (&'a Id, &'a crate::Mail);
    type IntoIter = Iter<'a>;
    fn into_iter(self) -> Self::IntoIter {
        fn each(c: &Arc<Chunk>) -> btree_map::Iter<'_, Id, crate::Mail> {
            c.iter()
        }
        self.chunks.values().flat_map(each)
    }
}

impl IntoIterator for Messages {
    type Item = (Id, crate::Mail);
    type IntoIter = std::iter::FlatMap<
        btree_map::IntoValues<Id, Arc<Chunk>>,
        btree_map::IntoIter<Id, crate::Mail>,
        fn(Arc<Chunk>) -> btree_map::IntoIter<Id, crate::Mail>,
    >;
    fn into_iter(self) -> Self::IntoIter {
        fn each(c: Arc<Chunk>) -> btree_map::IntoIter<Id, crate::Mail> {
            let mut c = c;
            std::mem::take(Chunk::make_mut(&mut c)).into_iter()
        }
        self.chunks.into_values().flat_map(each as fn(Arc<Chunk>) -> btree_map::IntoIter<Id, crate::Mail>)
    }
}

/// Each message with every header line it kept in its `headers`, and no header block: as a
/// MailCraft from before the two were kept apart reads a mailbox file (`crate::headers`). One
/// message is copied at a time.
impl Serialize for Messages {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.iter().map(|(id, m)| (id, as_written(m))))
    }
}

/// One message in the same compatible form as a whole mailbox: header blocks are joined into
/// `headers` and removed header placeholders are omitted, without changing the source message.
pub fn as_written(message: &Message) -> impl Serialize + '_ {
    Whole(message)
}

/// A message as [`Messages`] writes it.
struct Whole<'a>(&'a Message);

impl Serialize for Whole<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // (A line taken off while the block was kept outside left an empty one: not written.)
        if self.0.header_block.data.is_empty() && self.0.headers.iter().all(|(name, _)| !name.is_empty()) {
            return self.0.serialize(serializer);
        }
        let mut whole = self.0.clone();
        whole.join_headers();
        whole.serialize(serializer)
    }
}

/// The header lines nothing reads by name go to each message's block ([`Message::split_headers`]).
impl<'de> Deserialize<'de> for Messages {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        BTreeMap::<Id, crate::Mail>::deserialize(deserializer).map(Messages::read)
    }
}

impl Messages {
    /// The messages of a file, read: the header lines nothing reads by name go to each one's
    /// block ([`Message::split_headers`]).
    pub(crate) fn read(mut map: BTreeMap<Id, crate::Mail>) -> Messages {
        for m in map.values_mut() {
            if !crate::headers::stay_as_split(&m.headers) {
                crate::Mail::make_mut(m).split_headers();
            }
        }
        Messages::from(map)
    }
}
