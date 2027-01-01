// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A message as a mailbox holds it ([`Mail`]): shared between the copies of the mailbox, and
//! known again by its [`Stamp`].
//!
//! What was worked out from a message (its record in the mailbox file, its words, its place in a
//! conversation) used to know it again by where it was in memory, through a `Weak`. That kept its
//! room set aside however long it was gone, and a message put away and taken out again would have
//! looked like another. A stamp stands for one state of one message while the program runs: the
//! only way to change a message, [`Mail::make_mut`], gives it a new one.

use std::ops::Deref;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock, Weak};

use crate::{ContentRef, Message};

/// The content a message keeps outside the mailbox file, by name: what must stay on disk while
/// anything holds the message, in memory or put away.
#[derive(Clone, Copy, Debug, Default)]
pub struct Named<'a> {
    /// Its body, files and original.
    pub content: &'a [ContentRef],
    /// Its header lines, when they aren't in memory.
    pub block: Option<ContentRef>,
    /// Its server has it, to be fetched again from there.
    pub on_server: bool,
}

/// [`Named`], as it is kept: its content, then its header lines if any, lie together from `from`
/// on in `refs`, or in the list all of [`Life::many`] share.
struct Names {
    refs: Option<Box<[ContentRef]>>,
    from: u32,
    content: u32,
    block: bool,
    on_server: bool,
}

impl Names {
    /// What `m` names, its content put at the end of `refs`.
    fn put(m: &Message, refs: &mut Vec<ContentRef>) -> Option<Names> {
        let from = refs.len();
        let body = m.kept.as_deref().map(|k| [k.text, k.html, k.hidden]).into_iter().flatten().flatten();
        refs.extend(body.chain(m.attachments.iter().filter_map(|a| a.kept)).chain(m.original.as_ref().and_then(|o| o.kept)));
        let content = refs.len().saturating_sub(from);
        let block = m.header_block.kept.filter(|_| m.header_block.data.is_empty());
        refs.extend(block);
        Some(Names {
            refs: None,
            from: u32::try_from(from).ok()?,
            content: u32::try_from(content).ok()?,
            block: block.is_some(),
            on_server: m.server.as_ref().is_some_and(|s| !s.id.is_empty()) && m.moving_out.is_none(),
        })
    }

    fn read<'a>(&'a self, shared: &'a [ContentRef]) -> Named<'a> {
        let refs = self.refs.as_deref().unwrap_or(shared);
        let from = usize::try_from(self.from).unwrap_or(usize::MAX);
        let end = from.saturating_add(usize::try_from(self.content).unwrap_or(usize::MAX));
        Named { content: refs.get(from..end).unwrap_or_default(), block: refs.get(end).copied().filter(|_| self.block), on_server: self.on_server }
    }
}

/// How many hold one state of a message, and what it names once that was asked for.
#[derive(Default)]
struct One {
    holders: AtomicU32,
    named: OnceLock<Names>,
}

/// The lives of one message, or of many read together: a piece of memory for each of a mailbox's
/// messages, made while it is read, would keep the pages of all that reading it took (#2883).
enum Lives {
    One(One),
    Many { ones: Box<[One]>, refs: Box<[ContentRef]> },
}

impl Lives {
    fn one(&self, at: u32) -> Option<&One> {
        match self {
            Lives::One(one) => Some(one),
            Lives::Many { ones, .. } => ones.get(usize::try_from(at).ok()?),
        }
    }

    fn refs(&self) -> &[ContentRef] {
        match self {
            Lives::One(_) => &[],
            Lives::Many { refs, .. } => refs,
        }
    }
}

/// What every copy of one state of a message shares, whether it is in memory or put away. Each
/// is counted, as those of [`Life::many`] share their room and end one by one.
pub(crate) struct Life {
    lives: Arc<Lives>,
    at: u32,
}

impl Life {
    pub(crate) fn new() -> Life {
        Life { lives: Arc::new(Lives::One(One { holders: AtomicU32::new(1), named: OnceLock::new() })), at: 0 }
    }

    /// A new life for each of `messages`, what it names known.
    pub(crate) fn many<'a>(messages: impl Iterator<Item = &'a Message>) -> Vec<Life> {
        let mut refs = Vec::new();
        let ones: Box<[One]> =
            messages.map(|m| One { holders: AtomicU32::new(1), named: Names::put(m, &mut refs).map(OnceLock::from).unwrap_or_default() }).collect();
        let n = u32::try_from(ones.len()).unwrap_or(u32::MAX);
        let lives = Arc::new(Lives::Many { ones, refs: refs.into_boxed_slice() });
        (0..n).map(|at| Life { lives: lives.clone(), at }).collect()
    }

    pub(crate) fn same(a: &Life, b: &Life) -> bool {
        Arc::ptr_eq(&a.lives, &b.lives) && a.at == b.at
    }

    pub(crate) fn stamp(&self) -> Stamp {
        Stamp { lives: Arc::downgrade(&self.lives), at: self.at }
    }

    /// Whether what it names is known.
    pub(crate) fn is_named(&self) -> bool {
        self.lives.one(self.at).is_some_and(|one| one.named.get().is_some())
    }

    fn name(&self, m: &Message) {
        if let Some(one) = self.lives.one(self.at)
            && one.named.get().is_none()
        {
            let mut refs = Vec::new();
            if let Some(names) = Names::put(m, &mut refs) {
                let _ = one.named.set(Names { refs: Some(refs.into_boxed_slice()), ..names });
            }
        }
    }

    fn holders(&self) -> u32 {
        self.lives.one(self.at).map_or(0, |one| one.holders.load(Ordering::Acquire))
    }
}

impl Clone for Life {
    fn clone(&self) -> Life {
        if let Some(one) = self.lives.one(self.at) {
            // (Whoever makes the copy holds one, so it is alive; the count can't pass the number of
            // copies memory has room for.)
            one.holders.fetch_add(1, Ordering::Relaxed);
        }
        Life { lives: self.lives.clone(), at: self.at }
    }
}

impl Drop for Life {
    fn drop(&mut self) {
        if let Some(one) = self.lives.one(self.at) {
            one.holders.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

/// One state of one message, while this program runs, without holding it. Never written to a
/// file. (A `Weak`: while it is there the allocation can't be used again, so no other state is
/// ever taken for this one.)
#[derive(Clone, Default)]
pub struct Stamp {
    lives: Weak<Lives>,
    at: u32,
}

impl Stamp {
    /// Whether anything still holds the message as it was.
    pub fn alive(&self) -> bool {
        self.lives.upgrade().is_some_and(|lives| lives.one(self.at).is_some_and(|one| one.holders.load(Ordering::Acquire) > 0))
    }

    /// Whether this is the stamp of `mail` as it is now.
    pub fn is(&self, mail: &Mail) -> bool {
        self.is_of(&mail.life)
    }

    pub(crate) fn is_of(&self, life: &Life) -> bool {
        self.at == life.at && std::ptr::eq(self.lives.as_ptr(), Arc::as_ptr(&life.lives))
    }

    /// `read` done with what the message names, while anything holds it and it is known
    /// ([`Mail::stamp_named`]).
    pub fn with_named<R>(&self, read: impl FnOnce(&Named<'_>) -> R) -> Option<R> {
        let lives = self.lives.upgrade()?;
        let one = lives.one(self.at).filter(|one| one.holders.load(Ordering::Acquire) > 0)?;
        one.named.get().map(|names| read(&names.read(lives.refs())))
    }
}

impl PartialEq for Stamp {
    fn eq(&self, other: &Stamp) -> bool {
        self.at == other.at && Weak::ptr_eq(&self.lives, &other.lives)
    }
}

impl Eq for Stamp {}

impl std::fmt::Debug for Stamp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Stamp({:p}, {})", self.lives.as_ptr(), self.at)
    }
}

/// A message, shared: a copy is the same state of it and has the same stamp.
#[derive(Clone)]
pub struct Mail {
    life: Life,
    message: Arc<Message>,
}

impl Mail {
    pub fn new(message: Message) -> Mail {
        Mail { life: Life::new(), message: Arc::new(message) }
    }

    /// To know this state of the message again.
    pub fn stamp(&self) -> Stamp {
        self.life.stamp()
    }

    /// [`Mail::stamp`], for one who will ask what content the message names
    /// ([`Stamp::with_named`]).
    pub fn stamp_named(&self) -> Stamp {
        self.life.name(&self.message);
        self.stamp()
    }

    /// Whether the two are the same state of the same message. Two that aren't may still say the
    /// same (one changed and changed back): a caller that cares compares them.
    pub fn same(a: &Mail, b: &Mail) -> bool {
        Life::same(&a.life, &b.life)
    }

    /// The message, to change: this one's own from then on, and another state of it.
    pub fn make_mut(this: &mut Mail) -> &mut Message {
        this.life = Life::new();
        Arc::make_mut(&mut this.message)
    }

    /// The message itself, copied when something else holds it too.
    pub fn into_message(this: Mail) -> Message {
        Arc::unwrap_or_clone(this.message)
    }

    /// What the copies of this state share, to give it back to the message taken out again.
    pub(crate) fn life(&self) -> Life {
        self.life.clone()
    }

    /// The message as it was when `life` was taken from it.
    pub(crate) fn again(life: Life, message: Message) -> Mail {
        Mail { life, message: Arc::new(message) }
    }

    /// [`Mail::again`], in the memory `message` is in already.
    pub(crate) fn sharing(life: Life, message: Arc<Message>) -> Mail {
        Mail { life, message }
    }

    /// The same state of the message, in memory of its own.
    pub(crate) fn moved(&self) -> Mail {
        Mail::again(self.life(), Message::clone(self))
    }

    /// The same message with `life`, one made for it: for one that nobody has a stamp of yet.
    pub(crate) fn with_life(self, life: Life) -> Mail {
        Mail { life, message: self.message }
    }

    /// Whether something else holds this state of the message.
    pub fn shared(this: &Mail) -> bool {
        this.life.holders() > 1
    }
}

impl Deref for Mail {
    type Target = Message;

    fn deref(&self) -> &Message {
        &self.message
    }
}

impl AsRef<Message> for Mail {
    fn as_ref(&self) -> &Message {
        &self.message
    }
}

impl From<Message> for Mail {
    fn from(message: Message) -> Mail {
        Mail::new(message)
    }
}

impl PartialEq for Mail {
    fn eq(&self, other: &Mail) -> bool {
        Mail::same(self, other) || self.message == other.message
    }
}

impl Eq for Mail {}

impl Default for Mail {
    fn default() -> Mail {
        Mail::new(Message::default())
    }
}

impl serde::Serialize for Mail {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.message.serialize(serializer)
    }
}

impl<'de> serde::Deserialize<'de> for Mail {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Mail, D::Error> {
        Message::deserialize(deserializer).map(Mail::new)
    }
}

impl std::fmt::Debug for Mail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.message.fmt(f)
    }
}
