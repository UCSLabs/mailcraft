// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The messages of one chunk of a mailbox's map ([`Chunk`]), which can be put away: packed small
//! in memory while nobody reads them, and unpacked by themselves when somebody does (#2883).
//!
//! Mail is mostly read once and kept for years, and each message's record takes a kilobyte or
//! more spread over a dozen pieces of memory. A thousand of them together, written as the mailbox
//! file writes them and compressed, take about a tenth, and are back in a few milliseconds.
//!
//! **Nothing may be lost by it.** What the file's form leaves out (where content is on disk) is
//! packed beside it, and what was packed is unpacked and compared with the messages before they
//! are let go of: one that doesn't come back the same stays in memory as it is, as does one that
//! holds the bytes of a file longer than [`SMALL_FILE`]. An unpacked message is the same state of it as before ([`Mail::stamp`]),
//! so nothing worked out from it is out of date.
//!
//! **What copies of a mailbox share stays shared.** The copies kept to undo to differ from it in
//! a few messages each: a chunk that changed little since it was packed, or since another copy of
//! it was, is that pack with its few messages beside it ([`Away::over`]), and what is unpacked for
//! one is what the others read. A pack holds none of its messages as they were: each copy holds those
//! it shows, so that one changed or taken away is let go of (its files on disk too) once no copy
//! has it, though the pack it was in is still used.

use std::collections::BTreeMap;
use std::hash::{BuildHasher, RandomState};
use std::io::{Read, Write};
use std::num::NonZeroU64;
use std::ops::Deref;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, PoisonError, Weak};

use serde::{Deserialize, Serialize};

use crate::mail_handle::Life;
use crate::sync::RemoteFlags;
use crate::time::Timestamp;
use crate::{ContentRef, FlagStatus, GmailCategory, Id, Importance, KeptBody, Mail, Message, Stamp};

/// The messages of a chunk by id.
pub type Held = BTreeMap<Id, Mail>;

/// Fewest messages worth packing: a chunk with less in it stays as it is.
const FEWEST: usize = 64;

/// How many looks in a row must find a chunk unread before it is put away: with one, it could
/// have been read a moment before.
const IDLE: u8 = 2;

/// How many looks (a longer wait between two counts for as many as it is long) a chunk stays in memory
/// whole at the most, read or not: something that goes over
/// all of the mail every few seconds has it unpacked again, and doesn't keep it so.
pub(crate) const LONGEST: u8 = 12;

/// The most looks [`LONGEST`] grows to for a chunk that is read again each time it was put away
/// though it was being read.
const LONGEST_EVER: u8 = 240;

/// A message with more than this beside its body (addresses, header lines, references, small files, its
/// signature) stays as it is, never packed: a thousand of them are packed, compared and unpacked at once,
/// whoever wrote them.
const HEAVY: usize = 16 * 1024;

/// A body this long in memory was brought in from disk to be read, and is let go of by itself: it
/// is kept beside, as one, never packed (and unpacked for every copy).
const LONG: usize = 1024;

/// A file no longer than this is packed with its message: the mailbox file keeps one as short in
/// the message's record too, and a message kept as it is for its sake takes more room.
const SMALL_FILE: usize = 1024;

/// How many messages of a chunk put away are read by themselves: opening one, or comparing one
/// with its server's, doesn't bring back the thousand around it. Each is found by unpacking what is
/// before it, so that many are read sooner by unpacking them all.
const SINGLES: usize = 4;

/// The messages of one chunk of consecutive ids ([`crate::Messages::chunks`]), read as a map.
pub struct Chunk {
    /// What the copies of the chunk share, packed or not ([`ChunkStamp`]).
    life: Arc<()>,
    /// Its messages, unless it was put away.
    held: Held,
    away: Option<Arc<Away>>,
    /// What was put away, once somebody read it again.
    unpacked: OnceLock<Open>,
    /// The messages read of it one by one: the next one unpacks it ([`Chunk::one`]).
    singles: [OnceLock<(Id, Mail)>; SINGLES],
    /// The pack `held` came from, when it changed since.
    base: Option<Base>,
    /// How many times [`Chunk::look`] found it unread since somebody last read it, up to [`IDLE`].
    unread: AtomicU8,
    /// For how many looks' time it was in memory whole, up to `longest`.
    looks: AtomicU8,
    /// How many of those it stays at the most: [`LONGEST`], and longer each time it is put away
    /// for that alone, so that what is on screen isn't unpacked every minute.
    longest: u8,
    /// Packing it was tried, and can't be done: not again until it changes.
    refused: AtomicBool,
}

/// Messages packed together.
struct Pack {
    packed: Box<[u8]>,
    /// How long it is unpacked.
    len: usize,
    /// The state of each when it was packed, in order: known again, and held by whoever shows it
    /// ([`Away::shown`]).
    lives: Vec<(Id, Stamp)>,
    /// Where each ends in what is unpacked ([`Pack::one`]).
    ends: Box<[u32]>,
    /// What was unpacked of it last, while anybody holds it.
    back: Mutex<Weak<Unpacked>>,
}

/// The messages of a pack as they were unpacked, none of them held as a state of the message.
type Unpacked = BTreeMap<Id, Arc<Message>>;

/// The messages of a chunk put away: those of a pack but for a few.
struct Away {
    pack: Arc<Pack>,
    /// The messages that can't be packed, or changed since the pack was made.
    loose: Held,
    /// The messages that are as the pack has them, in order.
    shown: Box<[(Id, Life)]>,
    about: About,
}

/// A pack, and what was unpacked of it: held so that every copy of the chunk reads the same.
#[derive(Clone)]
struct Base {
    pack: Arc<Pack>,
    #[expect(dead_code, reason = "held for the copies that read the pack after this one: `Pack::back`")]
    back: Arc<Unpacked>,
}

/// A chunk put away, read again.
struct Open {
    held: Held,
    back: Arc<Unpacked>,
}

/// Something a message may have that is asked of all mail over and over, though few have it: a
/// chunk put away knows whether any of its messages does ([`crate::Messages::with`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trait {
    /// A reminder.
    FollowUp = 1,
    /// A snooze, waiting or come back.
    Snooze = 2,
    /// It is being sent.
    Sending = 4,
    /// It is being moved to another account.
    MovingOut = 8,
    /// Its server no longer has it, or it came back from there.
    Gone = 16,
    /// It is a draft, or is kept on a server as one.
    Draft = 32,
    /// It is to be fetched again.
    Refetch = 64,
    /// Rules wait for it, or its content was found out of date.
    Waiting = 128,
    /// It is read, flagged or answered here otherwise than its IMAP server last said.
    Flags = 256,
    /// Its server gave no conversation for it, and is still to be asked.
    Threadless = 512,
    /// It was moved to another of Gmail's categories, which Gmail hasn't heard of.
    GmailMove = 1024,
    /// It is, or is to be, in a mailbox of its IMAP server's, whose number for it isn't known.
    Unnumbered = 2048,
    /// It is flagged, or was and is complete.
    Flagged = 4096,
    /// It was sent as MIME, and the server's copy hasn't come down.
    SentClear = 8192,
    /// The bytes it came as are asked for.
    Original = 16_384,
    /// It is read, flagged, answered or forwarded here otherwise than its server last said.
    Marks = 32_768,
    /// It is kept with the bytes it came as.
    AsItCame = 65_536,
    /// It is, or isn't, forwarded here otherwise than the keywords of its IMAP server say.
    ForwardedMark = 131_072,
    /// It has categories here its IMAP server wasn't told of, or lost some the server has: whatever
    /// the owner said of keeping them there, and whether or not they are listed.
    Categories = 262_144,
    /// Sent from Drafts here, it may be yet to be listed among what was sent (#1175).
    Filing = 524_288,
    /// Its marks, its flag's dates, its categories or its importance are other here than its
    /// Microsoft 365 or Exchange server last said (at the least: one asked may have nothing to say).
    Edited = 1_048_576,
    /// It was downloaded with characters that couldn't be read, and not again yet
    /// ([`Message::holds_unreadable`]).
    Unreadable = 2_097_152,
    /// It has categories.
    Categorized = 4_194_304,
}

impl Trait {
    /// Whether `m` has it.
    pub fn of(self, m: &Message) -> bool {
        match self {
            Trait::FollowUp => m.follow_up.is_some(),
            Trait::Snooze => m.snooze.is_some(),
            Trait::Sending => m.sending,
            Trait::MovingOut => m.moving_out.is_some(),
            Trait::Gone => m.returned > 0 || m.server.as_ref().is_some_and(|s| s.gone),
            Trait::Draft => m.draft || m.server_draft.is_some(),
            Trait::Refetch => m.refetch,
            Trait::Waiting => m.stale || m.rules_waiting.is_some(),
            Trait::Flags => m.synced.is_some_and(|base| RemoteFlags { draft: base.draft, ..RemoteFlags::of(m, base.uid) } != base),
            Trait::Threadless => m.server.as_ref().is_some_and(|s| s.thread.is_empty() && !s.thread_asked),
            Trait::GmailMove => m.gmail_move_waiting().is_some(),
            Trait::Flagged => m.flag != FlagStatus::None,
            Trait::SentClear => m.sent_clear && m.server.is_none(),
            Trait::Original => m.original_wanted,
            Trait::AsItCame => m.has_original(),
            Trait::ForwardedMark => m.synced.is_some() && differ(&crate::keywords::forwarded_change(m)),
            Trait::Categories => m.synced.is_some() && crate::keywords::category_waits(m, |_| true),
            Trait::Filing => m.server.as_ref().is_some_and(|s| s.filing.is_some()),
            Trait::Marks => m.server.as_ref().is_some_and(|s| {
                let flagged = |flag| flag == FlagStatus::Flagged;
                (m.read, flagged(m.flag), m.answered, m.forwarded) != (s.read.unwrap_or(false), flagged(s.flag), s.answered, s.forwarded)
            }),
            Trait::Edited => m.server.as_ref().is_some_and(|s| {
                m.read != s.read.unwrap_or(false)
                    || (m.flag, m.importance) != (s.flag, s.importance)
                    || (m.flag == FlagStatus::Flagged && m.flag_due != s.flag_due)
                    || m.categories[..] != s.categories[..]
            }),
            Trait::Unreadable => m.uid != 0 && !m.refetch && !m.refetched && m.holds_unreadable(),
            Trait::Categorized => !m.categories.is_empty(),
            Trait::Unnumbered => m.uid == 0 && (m.synced.is_some() || !m.placed.is_empty()),
        }
    }

    const ALL: [Trait; 23] = [
        Trait::FollowUp,
        Trait::Snooze,
        Trait::Sending,
        Trait::MovingOut,
        Trait::Gone,
        Trait::Draft,
        Trait::Refetch,
        Trait::Waiting,
        Trait::Flags,
        Trait::Threadless,
        Trait::GmailMove,
        Trait::Unnumbered,
        Trait::Flagged,
        Trait::SentClear,
        Trait::Original,
        Trait::Marks,
        Trait::AsItCame,
        Trait::ForwardedMark,
        Trait::Categories,
        Trait::Filing,
        Trait::Edited,
        Trait::Unreadable,
        Trait::Categorized,
    ];
}

/// Whether there are keywords to add or to take away.
fn differ((add, remove): &(Vec<String>, Vec<String>)) -> bool {
    !add.is_empty() || !remove.is_empty()
}

/// What is asked of every message over and over, known without unpacking it ([`Chunk::known`]): what
/// new mail is matched to it by, and whether it is one to fetch.
#[derive(Clone, Copy, Debug)]
pub struct Known {
    pub id: Id,
    pub account: Id,
    pub folder: Id,
    /// Its server's id for it and its `Message-ID`, by [`name_hash`].
    pub server: Option<NonZeroU64>,
    pub message_id: Option<NonZeroU64>,
    /// The folder its server has it in, by [`name_hash`].
    pub server_folder: Option<NonZeroU64>,
    /// How large its server says it is.
    pub size: u64,
    /// When it was received, or else sent ([`Known::received`]).
    pub age: Timestamp,
    pub gmail_category: Option<GmailCategory>,
    pub flag: FlagStatus,
    pub importance: Importance,
    pub pinned: bool,
    pub read: bool,
    /// It was snoozed, came back and hasn't been read since ([`Message::came_back`]).
    pub came_back: bool,
    pub draft: bool,
    /// It has no received date: `age` is when it was sent.
    unreceived: bool,
    /// Only its headers are here.
    pub unfetched: bool,
    /// So, and it may be fetched ([`Message::never_coming`], a draft's change waiting to go up).
    pub to_fetch: bool,
    /// Its server no longer has it.
    pub gone: bool,
    /// Its number in its folder's mailbox (0: none).
    pub uid: u32,
    /// Something of it is only here, or not settled: it is kept whole whatever its age
    /// ([`Message::kept_whole`]).
    pub kept_whole: bool,
}

impl Known {
    fn of(m: &Message) -> Known {
        Known {
            id: m.id,
            account: m.account,
            folder: m.folder,
            server: m.server.as_ref().map(|s| name_hash(&s.id)),
            server_folder: m.server.as_ref().map(|s| name_hash(&s.folder)),
            size: m.server.as_ref().map_or(0, |s| s.size),
            age: if m.received != 0 { m.received } else { m.date },
            unreceived: m.received == 0,
            unfetched: m.unfetched,
            to_fetch: m.unfetched && !m.never_coming() && !m.change_waits(),
            gone: m.server.as_ref().is_some_and(|s| s.gone),
            uid: m.uid,
            kept_whole: m.kept_whole(),
            message_id: (!m.message_id.is_empty()).then(|| name_hash(&m.message_id)),
            gmail_category: m.gmail_category,
            flag: m.flag,
            importance: m.importance,
            pinned: m.pinned,
            read: m.read,
            came_back: m.came_back(),
            draft: m.draft,
        }
    }

    /// When it was received (0: it doesn't say).
    pub fn received(&self) -> Timestamp {
        if self.unreceived { 0 } else { self.age }
    }
}

/// A chunk's messages as they are at hand ([`Chunk::at_hand`]).
pub enum AtHand<'a> {
    /// Put away: what is known of each.
    Known(&'a [Known]),
    Whole(&'a Held),
}

/// One message as it is at hand ([`Chunk::one_at_hand`]).
pub enum OneAtHand<'a> {
    Known(&'a Known),
    Whole(&'a Mail),
}

impl OneAtHand<'_> {
    pub fn id(&self) -> Id {
        match self {
            OneAtHand::Known(k) => k.id,
            OneAtHand::Whole(m) => m.id,
        }
    }

    pub fn account(&self) -> Id {
        match self {
            OneAtHand::Known(k) => k.account,
            OneAtHand::Whole(m) => m.account,
        }
    }

    pub fn folder(&self) -> Id {
        match self {
            OneAtHand::Known(k) => k.folder,
            OneAtHand::Whole(m) => m.folder,
        }
    }

    pub fn read(&self) -> bool {
        match self {
            OneAtHand::Known(k) => k.read,
            OneAtHand::Whole(m) => m.read,
        }
    }

    pub fn draft(&self) -> bool {
        match self {
            OneAtHand::Known(k) => k.draft,
            OneAtHand::Whole(m) => m.draft,
        }
    }

    /// Whether its server has it, or had it.
    pub fn on_server(&self) -> bool {
        match self {
            OneAtHand::Known(k) => k.server.is_some(),
            OneAtHand::Whole(m) => m.server.is_some(),
        }
    }

    /// Whether its `Message-ID` is `name`, whose [`name_hash`] is `hash`.
    pub fn has_message_id(&self, name: &str, hash: NonZeroU64) -> bool {
        match self {
            OneAtHand::Known(k) if name.is_empty() => k.message_id.is_none(),
            OneAtHand::Known(k) => k.message_id == Some(hash),
            OneAtHand::Whole(m) => m.message_id == name,
        }
    }
}

/// `name` as a number that stands for it while the program runs. (Its key is made anew at each
/// start: nobody who writes a message can make its name come out as another's.)
pub fn name_hash(name: &str) -> NonZeroU64 {
    static KEY: LazyLock<RandomState> = LazyLock::new(RandomState::new);
    NonZeroU64::new(KEY.hash_one(name)).unwrap_or(NonZeroU64::MIN)
}

/// What is known of a chunk's messages without unpacking them.
#[derive(Default)]
struct About {
    traits: u32,
    /// In order.
    folders: Box<[Id]>,
    accounts: Box<[Id]>,
    /// Of each message, in order of id.
    known: Box<[Known]>,
}

impl About {
    fn of(held: &Held) -> About {
        let sorted = |of: fn(&Message) -> Id| held.values().map(|m| of(m)).collect::<std::collections::BTreeSet<Id>>().into_iter().collect();
        About {
            traits: Trait::ALL.into_iter().filter(|t| held.values().any(|m| t.of(m))).fold(0, |all, t| all | t as u32),
            folders: sorted(|m| m.folder),
            accounts: sorted(|m| m.account),
            known: held.values().map(|m| Known::of(m)).collect(),
        }
    }
}

/// One state of a chunk, without holding it: every way of changing a chunk gives it another.
#[derive(Clone, Debug, Default)]
pub struct ChunkStamp(Weak<()>);

impl ChunkStamp {
    pub fn is(&self, chunk: &Chunk) -> bool {
        std::ptr::eq(self.0.as_ptr(), Arc::as_ptr(&chunk.life))
    }
}

/// What a message keeps outside memory, which its written form leaves out.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Outside {
    #[serde(skip_serializing_if = "Option::is_none")]
    body: Option<Names>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    files: Vec<Option<Name>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    original: Option<Name>,
    #[serde(skip_serializing_if = "Option::is_none")]
    block: Option<Name>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    alert: bool,
}

type Name = ([u8; 32], u64);

#[derive(Default, Serialize, Deserialize)]
struct Names {
    names: [Option<Name>; 3],
    failed: bool,
    text_hash: u64,
}

fn name(r: ContentRef) -> Name {
    (r.sha256, r.len)
}

fn content((sha256, len): Name) -> ContentRef {
    ContentRef { sha256, len }
}

impl Outside {
    fn of(m: &Message) -> Outside {
        let files =
            if m.attachments.iter().any(|a| a.kept.is_some()) { m.attachments.iter().map(|a| a.kept.map(name)).collect() } else { Vec::new() };
        Outside {
            body: m.kept.as_deref().map(|k| Names {
                names: [k.text, k.html, k.hidden].map(|r| r.map(name)),
                failed: k.failed,
                text_hash: k.text_hash,
            }),
            files,
            original: m.original.as_ref().and_then(|o| o.kept).map(name),
            block: m.header_block.kept.map(name),
            alert: m.rule_alert,
        }
    }

    fn put(self, m: &mut Message) {
        m.kept = self.body.map(|b| {
            let [text, html, hidden] = b.names.map(|n| n.map(content));
            Box::new(KeptBody { text, html, hidden, failed: b.failed, text_hash: b.text_hash })
        });
        for (a, kept) in m.attachments.iter_mut().zip(self.files) {
            a.kept = kept.map(content);
        }
        if let (Some(o), Some(kept)) = (m.original.as_mut(), self.original) {
            o.kept = Some(content(kept));
        }
        m.header_block.kept = self.block.map(content);
        m.rule_alert = self.alert;
    }
}

/// Whether `m` holds nothing that packing would make a second copy of, or lose sight of: the
/// bytes of a file (but a short one), or the place the host hands an Encrypted message back in.
fn packs(m: &Message) -> bool {
    m.attachments.iter().all(|a| a.data.len() <= SMALL_FILE)
        && !m.original_bytes().is_some()
        && !m.sending
        && m.encrypt_with.is_none()
        && m.encrypt != Some(true)
        && !m.sealed_draft
        && m.blind_copies.is_empty()
        && !long(m)
        && beside_texts(m) <= HEAVY
}

/// About how much `m` holds beside its texts.
fn beside_texts(m: &Message) -> usize {
    let people = [&m.to, &m.cc, &m.bcc, &m.reply_to].into_iter().map(|list| list.len()).fold(0, usize::saturating_add);
    let lines = m.headers.text_len();
    // (Any number of small files, each with its names.)
    let file = |a: &crate::Attachment| [a.data.len(), a.name.len(), a.mime.len(), a.content_id.len(), 64].into_iter().fold(0, usize::saturating_add);
    let files = m.attachments.iter().map(file).fold(0, usize::saturating_add);
    let references = m.references.iter().map(|r| r.len().saturating_add(24)).fold(0, usize::saturating_add);
    files
        .saturating_add(references)
        .saturating_add(m.signature.as_ref().map_or(0, |s| s.html.len()))
        .saturating_add(people.saturating_mul(64))
        .saturating_add(lines)
        .saturating_add(m.header_block.data.len())
        .saturating_add(m.read_header.len())
}

fn long(m: &Message) -> bool {
    m.body.text.len().max(m.body.html.as_ref().map_or(0, |h| h.len())).max(m.hidden_text.len()) > LONG
}

#[cfg(test)]
thread_local! {
    /// A message that comes back from a pack otherwise than it was.
    pub(crate) static TEST_ODD: std::cell::Cell<Id> = const { std::cell::Cell::new(0) };
}

static DAMAGED: AtomicBool = AtomicBool::new(false);

/// Whether messages put away couldn't be read back, which only memory gone bad explains: what is
/// in memory is then less than the mailbox, and is never written over its file.
pub fn memory_damaged() -> bool {
    DAMAGED.load(Ordering::Relaxed)
}

impl Pack {
    /// Its messages again. (The very bytes that were unpacked and compared when it was made: there
    /// is no reason left for it to fail.)
    fn back(&self) -> Arc<Unpacked> {
        let mut last = self.back.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(back) = last.upgrade() {
            return back;
        }
        let back = Arc::new(self.unpack().unwrap_or_else(|| {
            // Its messages are in the mailbox's file, which is written no more ([`memory_damaged`]).
            DAMAGED.store(true, Ordering::Relaxed);
            Unpacked::new()
        }));
        *last = Arc::downgrade(&back);
        back
    }

    /// Whether somebody holds its messages unpacked.
    fn is_back(&self) -> bool {
        self.back.lock().unwrap_or_else(PoisonError::into_inner).strong_count() > 0
    }

    fn unpack(&self) -> Option<Unpacked> {
        let mut json = Vec::with_capacity(self.len);
        flate2::read::DeflateDecoder::new(&*self.packed).take(self.len as u64).read_to_end(&mut json).ok()?;
        let messages: Vec<(Message, Outside)> = serde_json::from_slice(&json).ok()?;
        if messages.len() != self.lives.len() {
            return None;
        }
        Some(messages.into_iter().zip(&self.lives).map(|((m, outside), (id, _))| (*id, Arc::new(Self::again(m, outside)))).collect())
    }

    fn again(mut m: Message, outside: Outside) -> Message {
        outside.put(&mut m);
        m.fit();
        #[cfg(test)]
        if TEST_ODD.get() == m.id {
            m.subject = "odd".into();
        }
        m
    }

    /// The message `id` alone, unpacked no further than where it ends.
    fn one(&self, id: Id) -> Option<Message> {
        let at = self.lives.binary_search_by_key(&id, |(id, _)| *id).ok()?;
        let end = usize::try_from(*self.ends.get(at)?).ok()?;
        // (Past the `[` or the `,` before it.)
        let start = match at.checked_sub(1) {
            Some(before) => usize::try_from(*self.ends.get(before)?).ok()?.checked_add(1)?,
            None => 1,
        };
        let mut json = Vec::with_capacity(end.min(self.len));
        flate2::read::DeflateDecoder::new(&*self.packed).take(end as u64).read_to_end(&mut json).ok()?;
        let (m, outside): (Message, Outside) = serde_json::from_slice(json.get(start..end)?).ok()?;
        Some(Self::again(m, outside))
    }

    /// The state message `id` was packed in.
    fn stamp(&self, id: Id) -> Option<&Stamp> {
        self.lives.binary_search_by_key(&id, |(id, _)| *id).ok().and_then(|at| self.lives.get(at)).map(|(_, stamp)| stamp)
    }
}

impl Away {
    /// `held` as `pack` with what differs from it beside, when that is little.
    fn over(held: &Held, pack: &Arc<Pack>) -> Option<Away> {
        let most = pack.lives.len() / 8;
        let mut loose = Held::new();
        let mut shown = Vec::with_capacity(held.len());
        let mut changed = 0usize;
        for (id, m) in held {
            if pack.stamp(*id).is_some_and(|stamp| stamp.is(m)) {
                shown.push((*id, m.life()));
                continue;
            }
            changed = changed.saturating_add(usize::from(packs(m)));
            if changed > most {
                return None;
            }
            loose.insert(*id, m.clone());
        }
        let gone = pack.lives.iter().filter(|(id, _)| !held.contains_key(id)).count();
        (gone.saturating_add(changed) <= most).then(|| Away { pack: pack.clone(), about: About::of(held), loose, shown: shown.into_boxed_slice() })
    }

    fn of(held: &Held) -> Option<Away> {
        let (go, stay): (Vec<_>, Vec<_>) = held.iter().partition(|(_, m)| packs(m));
        if go.len() < FEWEST {
            return None;
        }
        // (A list, of which each can be read by itself.)
        let mut json = Vec::new();
        let mut ends = Vec::with_capacity(go.len());
        for (_, m) in &go {
            json.push(if ends.is_empty() { b'[' } else { b',' });
            serde_json::to_writer(&mut json, &(m.as_ref(), Outside::of(m))).ok()?;
            ends.push(u32::try_from(json.len()).ok()?);
        }
        json.push(b']');
        let mut packer = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::new(3));
        packer.write_all(&json).ok()?;
        let mut pack = Pack {
            packed: packer.finish().ok()?.into_boxed_slice(),
            len: json.len(),
            lives: go.iter().map(|(id, m)| (**id, m.stamp())).collect(),
            ends: ends.into_boxed_slice(),
            back: Mutex::default(),
        };
        let back = pack.unpack()?;
        let odd: Vec<Id> = go.iter().filter(|(id, m)| back.get(*id).is_none_or(|b| **b != ***m)).map(|(id, _)| **id).collect();
        if odd.len() > go.len() / 8 {
            return None;
        }
        // Those that don't come back the same are kept beside, over what the packed ones say; and
        // the pack isn't of them as they are, so that it is never taken for them, now or once the
        // chunk is packed again over it ([`Away::over`]).
        for (_, stamp) in pack.lives.iter_mut().filter(|(id, _)| odd.contains(id)) {
            *stamp = Stamp::default();
        }
        let shown = go.iter().filter(|(id, _)| !odd.contains(id)).map(|(id, m)| (**id, m.life())).collect();
        // (Copied: where they are they lie among those let go of, and a few in each page would keep
        // the room of all of them.)
        let mut loose: Held = stay.into_iter().map(|(id, m)| (*id, m.moved())).collect();
        loose.extend(odd.iter().filter_map(|id| held.get(id).map(|m| (*id, m.moved()))));
        Some(Away { pack: Arc::new(pack), about: About::of(held), loose, shown })
    }

    fn open(&self) -> Open {
        let back = self.pack.back();
        let mut held: Held = self.shown.iter().filter_map(|(id, life)| back.get(id).map(|m| (*id, Mail::sharing(life.clone(), m.clone())))).collect();
        held.extend(self.loose.iter().map(|(id, m)| (*id, m.clone())));
        Open { held, back }
    }

    /// The message `id` as the chunk holds it, when it is as the pack has it.
    fn life(&self, id: Id) -> Option<&Life> {
        self.shown.binary_search_by_key(&id, |(id, _)| *id).ok().and_then(|at| self.shown.get(at)).map(|(_, life)| life)
    }

    /// The message `id` alone, read by itself ([`Pack::one`]).
    fn one(&self, id: Id) -> Option<Mail> {
        let life = self.life(id)?;
        self.pack.one(id).map(|m| Mail::again(life.clone(), m))
    }
}

impl Chunk {
    pub(crate) fn new(held: Held) -> Chunk {
        Chunk {
            life: Arc::default(),
            held,
            away: None,
            unpacked: OnceLock::new(),
            singles: Default::default(),
            base: None,
            unread: AtomicU8::new(0),
            looks: AtomicU8::new(0),
            longest: LONGEST,
            refused: AtomicBool::new(false),
        }
    }

    /// The chunk of messages just read, put away at once where it can be: nobody has a stamp of
    /// them yet.
    pub(crate) fn settled(self) -> Chunk {
        if self.away.is_some() {
            return self;
        }
        let lives = Life::many(self.held.values().map(AsRef::as_ref));
        // (As many as there are messages.)
        let held: Held = self.held.into_iter().zip(lives).map(|((id, m), life)| (id, m.with_life(life))).collect();
        match Away::of(&held) {
            Some(away) => Chunk { away: Some(Arc::new(away)), unread: AtomicU8::new(IDLE), ..Chunk::new(Held::new()) },
            None => Chunk::new(held),
        }
    }

    /// The stamp of each of its messages, with what it names, in order of id. It is unpacked only
    /// for those whose names aren't known.
    pub(crate) fn stamps_named(&self) -> Vec<(Id, Stamp)> {
        if let Some(away) = self.away.as_ref().filter(|a| self.is_away() && a.shown.iter().all(|(_, life)| life.is_named())) {
            let packed = away.shown.iter().map(|(id, life)| (*id, life.stamp()));
            let mut all: Vec<(Id, Stamp)> = packed.chain(away.loose.iter().map(|(id, m)| (*id, m.stamp_named()))).collect();
            all.sort_unstable_by_key(|(id, _)| *id);
            return all;
        }
        self.iter().map(|(id, m)| (*id, m.stamp_named())).collect()
    }

    /// To know this state of the chunk again, put away meanwhile or not.
    pub fn stamp(&self) -> ChunkStamp {
        ChunkStamp(Arc::downgrade(&self.life))
    }

    /// Whether the two are the same state of the same chunk.
    pub fn same(a: &Chunk, b: &Chunk) -> bool {
        Arc::ptr_eq(&a.life, &b.life)
    }

    /// Its messages, to change: another state of the chunk, in memory whole.
    pub(crate) fn make_mut(this: &mut Arc<Chunk>) -> &mut Held {
        &mut Chunk::own(this).held
    }

    /// [`Chunk::make_mut`], to take messages away, or what they hold: what was packed or read of them
    /// isn't kept to pack the others with, or their bytes would stay in memory with it.
    pub(crate) fn make_less(this: &mut Arc<Chunk>) -> &mut Held {
        let own = Chunk::own(this);
        own.base = None;
        &mut own.held
    }

    fn own(this: &mut Arc<Chunk>) -> &mut Chunk {
        let own = Arc::make_mut(this);
        own.singles = Default::default();
        own.life = Arc::default();
        (*own.unread.get_mut(), *own.looks.get_mut(), *own.refused.get_mut()) = (0, 0, false);
        if let Some(away) = own.away.take() {
            let open = own.unpacked.take().unwrap_or_else(|| away.open());
            own.held = open.held;
            own.base = Some(Base { pack: away.pack.clone(), back: open.back });
        }
        own
    }

    /// Another state of the chunk, of the messages `held`.
    pub(crate) fn changed(&self, held: Held) -> Chunk {
        Chunk { base: self.base(), ..Chunk::new(held) }
    }

    /// The pack its messages in memory came from, with them.
    fn base(&self) -> Option<Base> {
        match (&self.away, self.unpacked.get()) {
            (Some(away), Some(open)) => Some(Base { pack: away.pack.clone(), back: open.back.clone() }),
            _ => self.base.clone(),
        }
    }

    /// Whether its messages are packed, and not in memory besides.
    pub fn is_away(&self) -> bool {
        self.away.is_some() && self.unpacked.get().is_none()
    }

    /// Whether one of its messages may have `what`, asked without unpacking it.
    pub fn may_have(&self, what: Trait) -> bool {
        self.away.as_ref().is_none_or(|a| a.about.traits & what as u32 != 0)
    }

    /// Whether one of its messages may be in `folder`, asked without unpacking it.
    pub fn may_be_in(&self, folder: Id) -> bool {
        self.away.as_ref().is_none_or(|a| a.about.folders.binary_search(&folder).is_ok())
    }

    /// Whether one of its messages may be of `account`, asked without unpacking it.
    pub fn may_be_of(&self, account: Id) -> bool {
        self.away.as_ref().is_none_or(|a| a.about.accounts.binary_search(&account).is_ok())
    }

    /// Its messages, or those kept beside the packed ones when it is put away: the only ones that
    /// can hold a long body or a file's bytes ([`LONG`]). It isn't unpacked.
    pub fn beside(&self) -> &Held {
        match &self.away {
            Some(away) if self.is_away() => &away.loose,
            _ => self,
        }
    }

    /// How many messages it holds, asked without unpacking it.
    pub fn count(&self) -> usize {
        match &self.away {
            Some(away) => away.shown.len().saturating_add(away.loose.len()),
            None => self.held.len(),
        }
    }

    /// Its first id, asked without unpacking it.
    pub fn first_id(&self) -> Option<Id> {
        self.each_of_them().next().map(|m| m.id())
    }

    /// Its ids in order, asked without unpacking it.
    pub fn ids(&self) -> Vec<Id> {
        match &self.away {
            Some(away) if self.is_away() => {
                let mut ids: Vec<Id> = away.shown.iter().map(|(id, _)| *id).chain(away.loose.keys().copied()).collect();
                ids.sort_unstable();
                ids
            }
            _ => self.keys().copied().collect(),
        }
    }

    /// Whether it is put away with every message in the state `of` has the stamp of, asked without
    /// unpacking it.
    pub fn is_away_as<'a>(&self, of: impl Fn(Id) -> Option<&'a Stamp>) -> bool {
        self.is_away()
            && self.away.as_ref().is_some_and(|a| {
                a.shown.iter().all(|(id, life)| of(*id).is_some_and(|s| s.is_of(life)))
                    && a.loose.iter().all(|(id, m)| of(*id).is_some_and(|s| s.is(m)))
            })
    }

    /// Its messages, for one that goes over all the mail once: put away, they are unpacked for it
    /// alone and let go of with what this gives, and it isn't taken for read.
    pub fn passing(&self) -> Passing<'_> {
        match (&self.away, self.unpacked.get()) {
            (None, _) => Passing::Held(&self.held),
            (Some(_), Some(open)) => Passing::Held(&open.held),
            (Some(away), None) => Passing::Unpacked(away.open().held),
        }
    }

    /// Unpacks it, for one about to read it: on another thread than the one that waits.
    pub fn wake(&self) {
        let _ = self.len();
    }

    /// The message `id`. The first few asked of a chunk put away are read by themselves.
    pub fn one(&self, id: Id) -> Option<&Mail> {
        let Some(away) = self.away.as_ref().filter(|_| self.is_away()) else { return self.get(&id) };
        if let Some(m) = away.loose.get(&id) {
            return Some(m);
        }
        if !self.has(id) {
            return None;
        }
        for single in &self.singles {
            let (its, m) = match single.get() {
                Some(read) => read,
                None => {
                    // (Unpacked for a copy of the chunk already: it is read there. One that can't be
                    // read by itself is read with the others, which says so when they can't either.)
                    if away.pack.is_back() {
                        break;
                    }
                    let Some(m) = away.one(id) else { break };
                    single.get_or_init(|| (id, m))
                }
            };
            if *its == id {
                return Some(m);
            }
        }
        self.get(&id)
    }

    /// Whether message `id` is in it, asked without unpacking it.
    pub fn has(&self, id: Id) -> bool {
        match &self.away {
            Some(away) => away.loose.contains_key(&id) || away.life(id).is_some(),
            None => self.held.contains_key(&id),
        }
    }

    /// Its messages, for a question asked of all the mail again and again (what waits to go, what is
    /// in the Outbox): one never packed isn't taken for read by it, or it would never be put away.
    /// Packed, only a chunk that may hold an answer is asked, which is read as any other.
    pub fn asked(&self) -> &Held {
        if self.away.is_none() { &self.held } else { self }
    }

    /// What new mail is matched to its messages by, in order of id. It isn't unpacked.
    pub fn known(&self) -> impl Iterator<Item = Known> {
        let (packed, held) = match &self.away {
            Some(away) => (Some(&away.about.known), None),
            None => (None, Some(&self.held)),
        };
        packed.into_iter().flat_map(|k| k.iter().copied()).chain(held.into_iter().flat_map(|h| h.values().map(|m| Known::of(m))))
    }

    /// Its messages, or what is known of them when it was put away, for a question asked of all the
    /// mail again and again: it isn't unpacked, nor taken for read.
    pub fn at_hand(&self) -> AtHand<'_> {
        match &self.away {
            Some(away) => AtHand::Known(&away.about.known),
            None => AtHand::Whole(&self.held),
        }
    }

    /// [`Chunk::at_hand`], one message after another, in order of id.
    pub fn each_of_them(&self) -> impl Iterator<Item = OneAtHand<'_>> {
        let (known, held) = match self.at_hand() {
            AtHand::Known(known) => (Some(known), None),
            AtHand::Whole(held) => (None, Some(held)),
        };
        let known = known.into_iter().flatten().map(OneAtHand::Known);
        known.chain(held.into_iter().flat_map(|h| h.values()).map(OneAtHand::Whole))
    }

    /// [`Chunk::at_hand`], of the message `id`.
    pub fn one_at_hand(&self, id: Id) -> Option<OneAtHand<'_>> {
        match self.at_hand() {
            AtHand::Known(known) => known.binary_search_by_key(&id, |k| k.id).ok().and_then(|at| known.get(at)).map(OneAtHand::Known),
            AtHand::Whole(held) => held.get(&id).map(OneAtHand::Whole),
        }
    }

    /// [`Chunk::one_at_hand`] of each of `ids`, one walk through it when they are in order of id.
    pub fn each_at_hand<'a>(&'a self, ids: &[Id], each: &mut impl FnMut(OneAtHand<'a>)) {
        let mut rest = match self.at_hand() {
            AtHand::Known(known) => known.iter().peekable(),
            AtHand::Whole(held) => {
                let mut rest = held.iter().peekable();
                for id in ids {
                    while rest.next_if(|(x, _)| *x < id).is_some() {}
                    match rest.next_if(|(x, _)| *x == id) {
                        Some((_, m)) => each(OneAtHand::Whole(m)),
                        None => held.get(id).into_iter().for_each(|m| each(OneAtHand::Whole(m))),
                    }
                }
                return;
            }
        };
        for id in ids {
            while rest.next_if(|k| k.id < *id).is_some() {}
            match rest.next_if(|k| k.id == *id) {
                Some(k) => each(OneAtHand::Known(k)),
                None => self.one_at_hand(*id).into_iter().for_each(&mut *each),
            }
        }
    }

    /// Notes whether it was read since the last look, `waited` times the shortest wait between two
    /// ago.
    pub(crate) fn look(&self, waited: u8) {
        let more = |count: &AtomicU8, by: u8, most: u8| {
            let _ = count.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| (n < most).then(|| n.saturating_add(by).min(most)));
        };
        more(&self.unread, 1, IDLE);
        if !self.is_away() {
            // (It may have been unpacked a moment ago: the first look counts for one, however long the
            // wait before it was.)
            let waited = if self.looks.load(Ordering::Relaxed) == 0 { 1 } else { waited.max(1) };
            more(&self.looks, waited, self.longest);
        }
    }

    /// Whether it is to be put away: nobody read it between the last two looks, or it was in
    /// memory long enough.
    fn is_due(&self) -> bool {
        !self.refused.load(Ordering::Relaxed) && (self.is_idle() || self.looks.load(Ordering::Relaxed) >= self.longest)
    }

    fn is_idle(&self) -> bool {
        self.unread.load(Ordering::Relaxed) >= IDLE
    }

    /// Whether it is in memory whole and may be put away once nobody reads it.
    pub(crate) fn is_left_open(&self) -> bool {
        !self.is_away() && !self.refused.load(Ordering::Relaxed)
    }

    /// Whether [`Chunk::put_away`] has something to do.
    pub(crate) fn is_to_put_away(&self) -> bool {
        self.is_due() && !self.is_away()
    }

    /// The same chunk with its messages packed, when nobody read it between the last two looks,
    /// and they can be.
    pub(crate) fn put_away(&self) -> Option<Chunk> {
        if !self.is_to_put_away() {
            return None;
        }
        let away = match &self.away {
            Some(away) => away.clone(),
            None => {
                let little = self.base.as_ref().and_then(|b| Away::over(&self.held, &b.pack));
                let Some(away) = little.or_else(|| Away::of(&self.held)) else {
                    self.refused.store(true, Ordering::Relaxed);
                    return None;
                };
                Arc::new(away)
            }
        };
        Some(self.as_away(away))
    }

    fn as_away(&self, away: Arc<Away>) -> Chunk {
        let longest = if self.is_idle() { LONGEST } else { self.longest.saturating_mul(4).min(LONGEST_EVER) };
        Chunk { life: self.life.clone(), away: Some(away), unread: AtomicU8::new(IDLE), longest, ..Chunk::new(Held::new()) }
    }

    /// The same chunk put away as what differs from `other`, another state of it put away, when
    /// that is little and nobody read it between the last two looks.
    pub(crate) fn put_away_beside(&self, other: &Chunk) -> Option<Chunk> {
        if !self.is_due() || self.away.is_some() {
            return None;
        }
        let pack = &other.away.as_ref()?.pack;
        Some(self.as_away(Arc::new(Away::over(&self.held, pack)?)))
    }

    /// The bytes it takes packed (0: it isn't).
    #[cfg(test)]
    pub fn packed_len(&self) -> usize {
        self.away.as_ref().map_or(0, |a| a.pack.packed.len())
    }
}

/// The messages of a chunk while somebody goes over them ([`Chunk::passing`]).
pub enum Passing<'a> {
    Held(&'a Held),
    Unpacked(Held),
}

impl Deref for Passing<'_> {
    type Target = Held;

    fn deref(&self) -> &Held {
        match self {
            Passing::Held(held) => held,
            Passing::Unpacked(held) => held,
        }
    }
}

impl Deref for Chunk {
    type Target = Held;

    fn deref(&self) -> &Held {
        // (Written only when it says otherwise: many threads read a chunk at once.)
        if self.unread.load(Ordering::Relaxed) != 0 {
            self.unread.store(0, Ordering::Relaxed);
        }
        match &self.away {
            Some(away) => &self.unpacked.get_or_init(|| away.open()).held,
            None => &self.held,
        }
    }
}

/// A copy to change: in memory whole, and not yet another state ([`Chunk::make_mut`]).
impl Clone for Chunk {
    fn clone(&self) -> Chunk {
        // (One put away is unpacked for the copy alone: whoever holds it still doesn't read it.)
        let (held, base) = match &self.away {
            Some(away) if self.is_away() => {
                let open = away.open();
                (open.held, Some(Base { pack: away.pack.clone(), back: open.back }))
            }
            _ => (Held::clone(self), self.base()),
        };
        Chunk { life: self.life.clone(), base, longest: self.longest, ..Chunk::new(held) }
    }
}

impl PartialEq for Chunk {
    fn eq(&self, other: &Chunk) -> bool {
        Chunk::same(self, other) || **self == **other
    }
}

impl Eq for Chunk {}
