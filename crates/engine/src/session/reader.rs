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
/// As a rule no one is there to read it, but it is an error like any other, so the catalogues have it.
pub(crate) const NOBODY_WAITS: &str = "nobody waits for this any more; nothing was written";

/// Whether what a reader works out is still wanted ([`Reader::stop_when`]).
pub(crate) type Stop = Arc<dyn Fn() -> bool + Send + Sync>;

/// A copy of a session to read, on any thread.
pub struct Reader {
    pub(crate) session: Session,
    /// The messages as they were when the copy was made, for [`Reader::finish`].
    bodies: Bodies,
    read_from: ReadFrom,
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
    /// What its answer was made from.
    pub read_from: ReadFrom,
    /// The files its command was asked to write: it writes none itself. The host does once it
    /// takes the answer, and else nobody does.
    pub files: Vec<crate::cmd::ToWrite>,
}

/// What of the mailbox a reader's answer was made from, by id.
#[derive(Default)]
pub struct ReadFrom {
    messages: Vec<Id>,
    contacts: Vec<Id>,
    events: Vec<Id>,
    tasks: Vec<Id>,
}

impl ReadFrom {
    /// What command `id` with `params` read in `s` to answer `answer`.
    fn of(s: &Session, id: &str, params: &Value, answer: Option<&Value>) -> ReadFrom {
        use crate::print::What;
        let mb = &s.mailbox;
        let mut out = ReadFrom::default();
        let named = |v: &Value| v.get("id").and_then(Value::as_u64);
        match id {
            "mail.get" => {
                out.messages = crate::p::ids_strict(params).ok().flatten().unwrap_or_default();
                out.messages.extend(answer.and_then(named));
            }
            "mail.list" => out.messages = answer.map(listed).unwrap_or_default(),
            "compose.suggest" => out.suggested(mb, answer),
            "file.exportFolder" => {
                let folder = crate::p::id_strict(params, "id").ok().flatten().unwrap_or(s.view.folder);
                out.messages.extend(mb.messages_in(folder).map(|m| m.id));
            }
            "file.exportContacts" => match crate::p::ids_strict(params) {
                Ok(Some(ids)) => out.contacts = ids,
                _ => out.contacts.extend(mb.contacts.keys()),
            },
            "file.print" | "file.saveAsPdf" => {
                let Ok(request) = crate::cmd::file::print_request(s, params) else { return out };
                let all = request.ids.is_empty();
                match request.what {
                    What::Messages => out.messages = s.print_targets(&request.ids).unwrap_or_default(),
                    What::Contacts if all => out.contacts.extend(mb.contacts.keys()),
                    What::Contacts => out.contacts = request.ids,
                    What::Tasks if all => out.tasks.extend(mb.tasks.keys()),
                    What::Tasks => out.tasks = request.ids,
                    What::Calendar { .. } => out.events.extend(mb.events.keys()),
                }
            }
            _ => {}
        }
        // (One that wasn't there then hasn't gone since.)
        out.messages.retain(|id| mb.message(*id).is_some());
        out.contacts.retain(|id| mb.contact(*id).is_some());
        out.tasks.retain(|id| mb.task(*id).is_some());
        out
    }

    /// The contacts the people suggested in `answer` are, and the messages those are known from
    /// who are no contact.
    fn suggested(&mut self, mb: &mailcraft_model::Mailbox, answer: Option<&Value>) {
        let people = answer.and_then(|a| a.get("suggestions")).and_then(Value::as_array);
        let mut people: Vec<&str> = people.into_iter().flatten().filter_map(|p| p.get("email")).filter_map(Value::as_str).collect();
        let is = |a: &str, b: &str| a.trim().to_lowercase() == b.to_lowercase();
        let mut of_contacts: Vec<&str> = Vec::new();
        for c in mb.contacts.values() {
            for person in &people {
                if c.emails.iter().any(|e| is(&e.value, person)) {
                    self.contacts.push(c.id);
                    of_contacts.push(person);
                }
            }
        }
        people.retain(|p| !of_contacts.contains(p));
        if people.is_empty() {
            return;
        }
        // (Compared as the suggestions put one person's mail together.)
        let people: Vec<String> = people.iter().map(|p| p.to_lowercase()).collect();
        let is = |email: &str, p: &str| if email.is_ascii() { email.eq_ignore_ascii_case(p) } else { email.to_lowercase() == p };
        let from = |m: &Message| {
            let mut all = std::iter::once(&m.from).chain(&m.to).chain(&m.cc).chain(&m.bcc);
            all.any(|a| people.iter().any(|p| is(a.email.trim(), p)))
        };
        self.messages.extend(mb.messages.values().filter(|m| from(m)).map(|m| m.id));
    }

    /// Whether `mb` still has all of it.
    pub fn all_in(&self, mb: &mailcraft_model::Mailbox) -> bool {
        self.messages.iter().all(|id| mb.message(*id).is_some())
            && self.contacts.iter().all(|id| mb.contact(*id).is_some())
            && self.events.iter().all(|id| mb.event(*id).is_some())
            && self.tasks.iter().all(|id| mb.task(*id).is_some())
    }
}

/// Every message the rows of a list `answer` name: their own, and those of the conversation or
/// the closed group a row stands for, those elsewhere, and the one it is listed under.
pub(crate) fn listed(answer: &Value) -> Vec<Id> {
    let mut out = Vec::new();
    for row in answer.get("messages").and_then(Value::as_array).into_iter().flatten() {
        for key in ["id", "under", "conversation", "collapsed", "elsewhere"] {
            match row.get(key) {
                Some(Value::Array(ids)) => out.extend(ids.iter().filter_map(Value::as_u64)),
                Some(id) => out.extend(id.as_u64()),
                None => {}
            }
        }
    }
    out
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

    /// `params` of command `id`, one for a [`Reader`], with the messages it would take from the
    /// window named in them: the selected ones, as the list in view shows them. The copy has no
    /// list yet to tell them by.
    pub fn naming_selected(&self, id: &str, mut params: Value) -> Value {
        let unnamed = matches!(crate::p::ids_strict(&params), Ok(None));
        let (key, named) = match id {
            "mail.get" if unnamed => ("id", self.reading().map(Value::from)),
            _ if unnamed && crate::print::prints(id) => ("ids", crate::print::printed(self, id, &params).map(Value::from)),
            _ => return params,
        };
        if params.is_null() {
            params = Value::Object(serde_json::Map::new());
        }
        if let (Some(named), Some(map)) = (named, params.as_object_mut()) {
            map.insert(key.into(), named);
        }
        params
    }

    /// A copy of this session to read, for one command of [`IN_BACKGROUND`] with `params`
    /// ([`Session::naming_selected`]).
    ///
    /// The word index is brought in step first, as for a search of the window's own, but what it
    /// lacks is left to its own thread: nothing is read here.
    ///
    /// What isn't copied stands at [`Session::bare`]'s, since no command of [`IN_BACKGROUND`] asks
    /// for it: what is being written, undone or synchronised, and `mailbox_keys`, which open
    /// another mailbox file (this one's content is read through `content_source`).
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
        s.to_write = Some(Vec::new());
        Reader { session: s, bodies: Bodies::default(), read_from: ReadFrom::default() }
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

    /// Asked before each step that takes long: an error once nobody waits ([`Session::stopped`]).
    pub(crate) fn still_waited_for(&self) -> Result<(), CmdError> {
        if self.stopped() { Err(CmdError::Failed(NOBODY_WAITS.into())) } else { Ok(()) }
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

    /// Run `command`, one of [`IN_BACKGROUND`]; any other is refused. It writes no file
    /// ([`Finished::files`]).
    pub fn run(&mut self, command: &str, params: &Value) -> Result<Value, CmdError> {
        if !IN_BACKGROUND.contains(&command) {
            return Err(CmdError::Failed(format!("`{command}` doesn't run in the background")));
        }
        // (As they are before it runs: what comes in then takes a message's place.)
        let before = self.session.mailbox.messages.clone();
        let out = self.session.run(command, params);
        let had: std::collections::HashMap<Id, Arc<Message>> = self.bodies.0.drain(..).map(|b| (b.id, b.was)).collect();
        let s = &self.session;
        for (id, bytes) in &s.resident {
            let Some(loaded) = s.mailbox.messages.get(id) else { continue };
            let Some(was) = had.get(id).or_else(|| before.get(id)) else { continue };
            if !Arc::ptr_eq(was, loaded) {
                self.bodies.0.push(Loaded { id: *id, was: was.clone(), loaded: loaded.clone(), bytes: *bytes });
            }
        }
        self.read_from = ReadFrom::of(s, command, params, out.as_ref().ok());
        out
    }

    /// Done with: what it brought in, what it found missing, what it read and what is to be written.
    pub fn finish(mut self) -> Finished {
        let lost_originals = self.session.lost_originals.get_mut().map(std::mem::take).unwrap_or_default();
        let send_counts = self.session.send_counts.get_mut().ok().and_then(Option::take);
        let files = self.session.to_write.take().unwrap_or_default();
        Finished { bodies: self.bodies, found: Found { lost_originals, send_counts }, read_from: self.read_from, files }
    }
}
