// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A session that only reads, for a host with a thread to spare: what a script or an agent asks
//! that walks or searches the mailbox ([`IN_BACKGROUND`]) runs on a copy of the session taken when
//! its turn comes ([`Session::reader`]), so that the window's own thread never waits for it.
//!
//! The copy is cheap: the messages are shared (the map of them is chunks behind `Arc`s), and so
//! are the folder counts, the conversations and the word index, which it reads and never changes.
//! What a command does there is done to the copy alone, and goes with it.

use std::sync::Arc;

use mailcraft_model::{Id, Message};
use serde_json::Value;

use super::{CmdError, Session};

/// The commands a [`Reader`] runs: they read the mailbox, take longer the larger it is (or the
/// larger the message is), and leave the session as it was. A command that changes the view, the
/// selection or anything else is none of these, whatever else it only reads. What else decides
/// whether one is worth a copy: [`Session::reads_in_background`].
pub const IN_BACKGROUND: &[&str] =
    &["mail.list", "mail.get", "compose.suggest", "folder.properties", "file.exportFolder", "file.exportContacts", "file.print", "file.saveAsPdf"];

/// A message whose text is no larger than this is given where it is asked for, in bytes: it takes
/// a few milliseconds, and needn't wait for somebody's search to be done.
const SMALL_TEXT: u64 = 1024 * 1024;

/// What a command says that wrote nothing because nobody waits for it any more ([`Session::stopped`]).
/// No one is there to read it, so it isn't one for the translators.
pub(crate) const NOBODY_WAITS: &str = "nobody waits for this any more; nothing was written";

/// Whether what a reader works out is still wanted ([`Reader::stop_when`]).
pub(crate) type Stop = Arc<dyn Fn() -> bool + Send + Sync>;

/// A copy of a session to read, on any thread.
pub struct Reader {
    pub(crate) session: Session,
    /// The messages as they were when the copy was made, for [`Reader::finish`].
    bodies: Bodies,
}

/// Message bodies a reader brought into memory, for the next one ([`Reader::bring`]): a search
/// asked again goes on from what the last one read, as it does in one session.
#[derive(Default)]
pub struct Bodies(Vec<Loaded>);

struct Loaded {
    id: Id,
    /// The message as the mailbox had it: its body goes to no other.
    was: Arc<Message>,
    loaded: Arc<Message>,
    bytes: u64,
}

/// What a reader hands back once it has run ([`Reader::finish`]).
pub struct Finished {
    pub bodies: Bodies,
    /// What else it found, for [`Session::take_from_reader`].
    pub found: Found,
}

/// What a reader worked out that the session it is a copy of has a use for.
#[derive(Default)]
pub struct Found {
    /// Messages whose original couldn't be read.
    lost_originals: Vec<Id>,
    /// Who the owner wrote to, counted for suggestions, and of which mailbox.
    send_counts: SendCounts,
}

type SendCounts = Option<((u64, u64, usize), Arc<crate::cmd::compose::SendCounts>)>;

impl Session {
    /// Whether command `id` with `params` is one for a [`Reader`]: one of [`IN_BACKGROUND`]; for
    /// `mail.get`, only a message with a long text. (One that came Digitally signed or Encrypted
    /// is read in the session itself, however long: only it has the keys and what it opened.)
    pub fn reads_in_background(&self, id: &str, params: &Value) -> bool {
        if id != "mail.get" {
            return IN_BACKGROUND.contains(&id);
        }
        let named = crate::p::message_strict(params).ok().and_then(|named| named.or(self.reading()));
        named.and_then(|id| self.mailbox.message(id)).is_some_and(|m| m.body_size() > SMALL_TEXT && !m.has_original())
    }

    /// A copy of this session to read, for one command of [`IN_BACKGROUND`] with `params`.
    ///
    /// The word index is brought in step first, as for a search of the window's own, but what it
    /// lacks is left to its own thread: nothing is read here.
    pub fn reader(&mut self, params: &Value) -> Reader {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let search = match params.get("query").and_then(Value::as_str) {
                Some(query) => query.to_string(),
                None => self.view.search.clone(),
            };
            let searches = !mailcraft_model::search::Query::parse(&search).is_empty();
            self.words_in_step(searches.then_some(search.as_str()), false);
        }
        #[cfg(target_arch = "wasm32")]
        let _ = params;
        let mut s = Session::bare(self.mailbox.clone(), self.clock, self.registry.clone());
        s.view = self.view.clone();
        s.sel = self.sel.clone();
        s.prefs = self.prefs.clone();
        s.path = self.path.clone();
        s.fallback_offset = self.fallback_offset.clone();
        s.content_source = self.content_source.clone();
        s.interface_language = self.interface_language;
        s.date_region = self.date_region.clone();
        s.gmail_category_moves = self.gmail_category_moves;
        s.zimbra = self.zimbra;
        s.search_time = self.search_time;
        s.search_work = self.search_work;
        s.loaded_budget = self.loaded_budget;
        s.print_fallbacks = self.print_fallbacks.clone();
        s.send_counts = std::sync::Mutex::new(self.send_counts.lock().ok().and_then(|kept| kept.clone()));
        (s.rev, s.loads, s.openings, s.dirty) = (self.rev, self.loads, self.openings, self.dirty);
        // (Shared while they are of the mailbox as it is; else the reader works out its own.)
        s.counts_cache = self.fresh_counts().is_some().then(|| self.counts_cache.clone()).flatten();
        s.threads_cache = std::sync::Mutex::new(self.threads_to_read());
        #[cfg(not(target_arch = "wasm32"))]
        {
            s.words_read = self.words.as_ref().map(crate::words::Words::to_read);
        }
        Reader { session: s, bodies: Bodies::default() }
    }

    /// Take in what a [`Reader`] of this mailbox found: messages without the original they name
    /// are looked at again at the next command, as those this session finds itself are
    /// ([`Session::ask_for_lost_originals`]), and who the owner wrote to needn't be counted
    /// again while the mailbox is as it was.
    pub fn take_from_reader(&mut self, found: Found) {
        let lost = self.lost_originals.get_mut().unwrap_or_else(std::sync::PoisonError::into_inner);
        for id in found.lost_originals {
            if !lost.contains(&id) {
                lost.push(id);
            }
        }
        let now = (self.rev, self.openings, self.mailbox.messages.len());
        if let Some((of, counts)) = found.send_counts
            && of == now
            && let Ok(kept) = self.send_counts.get_mut()
        {
            *kept = Some((of, counts));
        }
    }

    /// Whether nobody waits any more for what this session is working out ([`Reader::stop_when`]).
    pub(crate) fn stopped(&self) -> bool {
        self.stop.as_ref().is_some_and(|stop| stop())
    }
}

impl Reader {
    /// It reads for an agent that was allowed `allow`: held to that as in the session itself
    /// ([`Session::agent`]).
    pub fn for_agent(&mut self, allow: Vec<crate::agent::Class>) {
        self.session.agent = Some(allow);
    }

    /// What it works out is given up as soon as `stop` says so (asked often, from its thread):
    /// what it answers then is of no use.
    pub fn stop_when(&mut self, stop: impl Fn() -> bool + Send + Sync + 'static) {
        self.session.stop = Some(Arc::new(stop));
    }

    /// Take over the bodies an earlier reader brought in, of the messages that are still as they
    /// were then.
    pub fn bring(&mut self, bodies: Bodies) {
        let s = &mut self.session;
        for one in bodies.0 {
            if s.mailbox.messages.get(&one.id).is_some_and(|m| Arc::ptr_eq(m, &one.was)) {
                s.mailbox.messages.insert(one.id, one.loaded.clone());
                s.resident.push_back((one.id, one.bytes));
                s.resident_bytes = s.resident_bytes.saturating_add(one.bytes);
                self.bodies.0.push(one);
            }
        }
    }

    /// Run command `id`, one of [`IN_BACKGROUND`]; any other is refused.
    pub fn run(&mut self, id: &str, params: &Value) -> Result<Value, CmdError> {
        if !IN_BACKGROUND.contains(&id) {
            return Err(CmdError::Failed(format!("`{id}` doesn't run in the background")));
        }
        // (As they are before it runs: what comes in then takes a message's place.)
        let before = self.session.mailbox.messages.clone();
        let out = self.session.run(id, params);
        let had: std::collections::HashMap<Id, Arc<Message>> = self.bodies.0.drain(..).map(|b| (b.id, b.was)).collect();
        let s = &self.session;
        for (id, bytes) in &s.resident {
            let Some(loaded) = s.mailbox.messages.get(id) else { continue };
            let Some(was) = had.get(id).or_else(|| before.get(id)) else { continue };
            if !Arc::ptr_eq(was, loaded) {
                self.bodies.0.push(Loaded { id: *id, was: was.clone(), loaded: loaded.clone(), bytes: *bytes });
            }
        }
        out
    }

    /// Done with: what it brought in, and what it found missing.
    pub fn finish(mut self) -> Finished {
        let lost_originals = self.session.lost_originals.get_mut().map(std::mem::take).unwrap_or_default();
        let send_counts = self.session.send_counts.get_mut().ok().and_then(Option::take);
        Finished { bodies: self.bodies, found: Found { lost_originals, send_counts } }
    }
}
