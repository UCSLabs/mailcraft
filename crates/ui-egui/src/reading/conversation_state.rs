// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What is open in a conversation stacked in the reading pane (#1778), and every change to it,
//! apart from how the column is drawn ([`super::conversation`]).
//!
//! The rules, all here:
//!
//! - **Starting again.** The state is of one selected message. Another selection of another
//!   message, or the same one after the column was off screen, starts afresh ([`Open::for_frame`]).
//! - **Shown whole.** A message is shown whole when the owner didn't close it and it is the
//!   selected one, one the owner opened, or one not read yet ([`Open::would_show`]). Of those, the
//!   selected one always, and at most [`MAX_OPEN`] others: those the owner opened last first, then
//!   the newest ([`Open::shown_whole`]); the others are rows.
//! - **Opening and closing.** A row opens its message, a click on an open one's header closes it,
//!   Expand All opens every message listed (the newest last, so they come first), Collapse All
//!   closes all but the selected one ([`Open::open`], [`Open::close`], [`Open::expand_all`],
//!   [`Open::collapse_all`]).
//! - **Read.** Selecting reads the selected message alone, as it does read alone (`mail.select`),
//!   so a selection that only passes over a conversation (the arrow keys down the list) leaves
//!   the rest of it as it was. Another message of the column is read when the owner opens it (its
//!   row, Expand All), or when it is in view once the owner has scrolled the column
//!   ([`Open::note_offset`], [`Open::scrolled_by_owner`]); one read so stays open
//!   (`super::conversation`).
//! - **Quoted text.** Each message's quoted earlier messages are hidden until the owner asks for
//!   them ([`Open::toggle_quoted`]).
//!
//! Nothing here changes the mailbox or the selection.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Weak};

use mailcraft_model::{Id, Message};

/// Most messages listed in the column (the selected one and the newest).
pub(crate) const MAX_STACKED: usize = mailcraft_engine::stack::LISTED;
/// Most messages shown whole at once besides the selected one.
pub(crate) const MAX_OPEN: usize = mailcraft_engine::stack::WHOLE;
pub(crate) use mailcraft_engine::stack::listed;

/// What is open in the column, for the message it was shown for.
#[derive(Clone, Default)]
pub(crate) struct Open {
    focus: Id,
    /// The frame it was last shown in.
    frame: u64,
    /// Opened by the owner, or read in the column, the last last; at most [`MAX_STACKED`].
    opened: Vec<Id>,
    /// Closed by the owner, though not read yet, or selected.
    closed: BTreeSet<Id>,
    /// Messages whose quoted earlier messages the owner asked to see.
    quoted: BTreeSet<Id>,
    /// The column was scrolled to the selected message once.
    pub(crate) scrolled: bool,
    /// Where the column was scrolled to at the end of the last frame, once it was scrolled to the
    /// selected message ([`Open::note_offset`]).
    offset: Option<f32>,
    /// The owner scrolled the column since ([`Open::scrolled_by_owner`]).
    by_owner: bool,
    /// The beginnings of the closed messages' text, by the message they were made of.
    pub(crate) previews: HashMap<Id, (Weak<Message>, Arc<str>)>,
}

impl Open {
    /// The state for frame `frame` of the column of `focus`, from what was kept (`kept`): kept
    /// when it is of the same message, shown in the frame before; else afresh.
    pub(crate) fn for_frame(kept: Option<Open>, focus: Id, frame: u64) -> Open {
        let mut open = match kept {
            Some(kept) if kept.focus == focus && kept.frame.saturating_add(1) >= frame => kept,
            _ => Open { focus, ..Open::default() },
        };
        open.frame = frame;
        open
    }

    /// Where the column is scrolled to at the end of a frame after the one that scrolled it to the
    /// selected message (`offset`, in points from its top). The column scrolls itself only to the
    /// selected message, at once, so a later change is the owner's: the wheel, its scroll bar, the
    /// keys that scroll it.
    pub(crate) fn note_offset(&mut self, offset: f32) {
        if self.offset.is_some_and(|before| (before - offset).abs() > 0.5) {
            self.by_owner = true;
        }
        self.offset = Some(offset);
    }

    /// Whether the owner scrolled the column since it was scrolled to the selected message: what
    /// is in view then is read ([`super::conversation`]).
    pub(crate) fn scrolled_by_owner(&self) -> bool {
        self.by_owner
    }

    /// `id` is opened (last), and no longer closed.
    pub(crate) fn open(&mut self, id: Id) {
        self.closed.remove(&id);
        self.opened.retain(|x| *x != id);
        self.opened.push(id);
        if self.opened.len() > MAX_STACKED {
            self.opened.remove(0);
        }
    }

    /// `id` is closed.
    pub(crate) fn close(&mut self, id: Id) {
        self.opened.retain(|x| *x != id);
        self.closed.insert(id);
    }

    /// Every message of `listed` is opened, the newest last.
    pub(crate) fn expand_all(&mut self, listed: &[Id]) {
        self.closed.clear();
        for id in listed {
            self.open(*id);
        }
    }

    /// Every message of `listed` but the selected one is closed.
    pub(crate) fn collapse_all(&mut self, listed: &[Id]) {
        self.opened.clear();
        self.closed = listed.iter().copied().filter(|id| *id != self.focus).collect();
    }

    /// Whether `m` would be shown whole, room aside.
    pub(crate) fn would_show(&self, m: &Message) -> bool {
        !self.closed.contains(&m.id) && (m.id == self.focus || self.opened.contains(&m.id) || !m.read)
    }

    /// Of `listed`, those shown whole: the selected one unless the owner closed it, and at most
    /// [`MAX_OPEN`] others that would be, those the owner opened last first, then the newest.
    /// `message` looks a message up.
    pub(crate) fn shown_whole<'a>(&self, listed: &[Id], message: impl Fn(Id) -> Option<&'a Message>) -> HashSet<Id> {
        let would = |id: &Id| *id != self.focus && message(*id).is_some_and(|m| self.would_show(m));
        let mut whole: HashSet<Id> = HashSet::new();
        let by_owner = self.opened.iter().rev().filter(|id| listed.contains(id) && would(id));
        let newest = listed.iter().rev().filter(|id| would(id));
        for id in by_owner.chain(newest) {
            if whole.len() >= MAX_OPEN {
                break;
            }
            whole.insert(*id);
        }
        if !self.closed.contains(&self.focus) {
            whole.insert(self.focus);
        }
        whole
    }

    /// Whether the owner asked to see the quoted earlier messages of `id`.
    pub(crate) fn quoted(&self, id: Id) -> bool {
        self.quoted.contains(&id)
    }

    /// The quoted earlier messages of `id` are shown, or hidden again.
    pub(crate) fn toggle_quoted(&mut self, id: Id) {
        if !self.quoted.remove(&id) {
            self.quoted.insert(id);
        }
    }
}
