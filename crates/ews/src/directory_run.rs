// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A directory run for an Exchange server account: the calendar and contacts changes made here
//! go up, then the account's calendars and address books come down ([MS-OXWSCORE], [MS-OXWSCAL],
//! [MS-OXWSCONT]).
//!
//! It speaks through a [`Client`] over any [`HttpExchange`] and reads no clock and starts no
//! thread. A busy server is waited for as in a mail run ([`crate::run::sync_mail`]).
//!
//! **The calendar** is read as a `CalendarView` for the stretch asked for: a recurring series
//! comes as its occurrences, and the series itself is read beside them in a second pass so that
//! a rule the mailbox can keep is kept.
//!
//! **The address book** is read folder by folder: a `FindItem` of the contacts class lists which
//! contacts a folder has, and each is then read whole. Changes go up one at a time, each to the
//! version of the contact it was made to, as the calendar's do.
//!
//! **A shared mailbox open under the account** has its calendars read with the owner's sign-in by
//! putting its address in every folder request (`t:Mailbox`, [MS-OXWSFOLD]), never by an
//! administrator's right: the server answers only what the owner was given access to.

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;

use mailcraft_model::contact_sync::{
    ContactChangeKind, ContactField, ContactOp, ContactOutcome, ContactResult, ContactsUploaded, FolderOwner, MAIN_FOLDER_NAME, RemoteContactFolder,
};
use mailcraft_model::remote::{
    CalendarsDownload, ContactsDownload, EventChangeKind, EventOp, EventOutcome, EventResult, EventsDownload, EventsUploaded, RemoteCalendar,
    RemoteContact, RemoteEvent, RemoteEventKind,
};

use crate::client::Client;
use crate::directory::{self, Answer};
use crate::error::ResponseCode;
use crate::folder::{DistinguishedFolder, FindFolder, FolderId, FolderInfo, GetFolder};
use crate::http::HttpExchange;
use crate::public_run::take_confirmed_gone;
use crate::run::{Asked, Run, Stop};
use crate::soap::Element;

/// How many pages of one listing are followed.
const MAX_PAGES: usize = 200;
/// Most calendar folders a listing keeps, and most series one calendar's read keeps.
const MAX_FOLDERS_LISTED: usize = 1_000;
const MAX_SERIES: usize = 5_000;
/// Most `GetItem` requests one calendar's read makes ([`Run::read_whole`]): every event a read
/// keeps, and no more.
const MAX_GET_BATCHES: usize = mailcraft_model::remote::MAX_EVENTS.div_ceil(directory::GET_BATCH);
/// Most `GetItem` requests one contacts folder's read makes ([`Run::read_contacts_whole_reporting`]):
/// every contact a read keeps, and no more.
const MAX_CONTACT_BATCHES: usize = mailcraft_model::remote::MAX_CONTACTS.div_ceil(directory::GET_BATCH);

/// How many of a read's window positions stand answered from the front on: the standing prefix
/// of positions whose answers came, batch row or lookup of their own. The first position never
/// asked stops it — the window head may walk over positions with a word, never over ones the
/// allowance couldn't afford (#1270 review round 39).
fn walked_prefix(answered_at: &std::collections::HashSet<usize>) -> u32 {
    let mut front = 0usize;
    while answered_at.contains(&front) {
        front = front.saturating_add(1);
    }
    u32::try_from(front).unwrap_or(u32::MAX)
}

/// What one run may hold of the contacts it reads: their number across all its folders, and
/// the bytes of everything kept of them together. What a broken or hostile server can make a run read, it
/// would otherwise make it hold; a person's own address books stay far below this. Once a
/// budget is spent, what is left is not read and no folder's list is taken as whole.
const MAX_CONTACTS_RUN: usize = 10_000;
const MAX_CONTACT_BYTES_RUN: usize = 32 * 1024 * 1024;
/// (Id/key pairs of first-pass listings the run may hold for its continuation pass; a listing
/// past what's left keeps its book incomplete rather than costing the run its memory.)
const MAX_LISTING_RETAIN: usize = 10_000;
/// Most contacts a listing of several pages confirms one by one: the contacts it leaves out
/// while the first pass saw them, the run brought them, or the mailbox is said to hold them. A
/// stable book names none; a server that moved more than this between the reads waits for the
/// next run (#1270 review).
pub(crate) const MAX_GONE_CONFIRMED: usize = 1_000;
/// The bytes of raw listed ids one book's walk may keep for its seam checks: pages whose rows
/// all carry a maximal id would otherwise have the walk hold a hundred MiB of strings while it
/// keeps no contact at all. Past the budget the walk goes on reading within the other caps, but
/// its word about the listing's steadiness is withheld and the book stays incomplete
/// (#1270 review round 32).
pub(crate) const MAX_RAW_LISTING_BYTES: usize = 1 << 20;

/// The contacts this run created, by the book they were pushed into (empty: the run's main
/// book): a create the server confirmed names an id the mailbox holds now, though its snapshot
/// at request time held nothing of it — the omission checks ask about it like about a held
/// contact (#1270 review round 26).
fn created_contacts(out: &mailcraft_model::sync::EwsDirectoryResult) -> Vec<(String, String)> {
    let Some(uploaded) = &out.contacts_uploaded else { return Vec::new() };
    uploaded
        .outcomes
        .iter()
        .filter(|o| o.op.kind == ContactChangeKind::Create && o.result == ContactResult::Done && !o.remote.trim().is_empty())
        .map(|o| (o.op.folder.trim().to_owned(), o.remote.trim().to_owned()))
        .collect()
}

/// Ids a fetch's rows brought as contacts cancel an older "no longer there" for the same id:
/// the server has it now, and the older word must not have the merge remove a copy whose new
/// one the byte budget merely couldn't keep. Standing is not read — a capacity-cut read stays
/// cut short — and a "no longer there" a later fetch confirms anew stays removed (#1270 review
/// round 33).
pub(crate) fn cancel_confirmed_stood(book: &mut ContactsDownload, stood: &[String]) {
    if stood.is_empty() {
        return;
    }
    book.gone.retain(|said| !stood.iter().any(|named| named == said));
}

/// What a run still has room for, spent as contacts come in.
#[derive(Clone, Copy)]
pub(crate) struct ContactsRoom {
    contacts: usize,
    bytes: usize,
    /// What the account's own books leave standing for the public ones the owner picked: each
    /// pick gets its first read even when the own books are large (#1270 review).
    reserve_contacts: usize,
    reserve_bytes: usize,
}

impl ContactsRoom {
    /// The run's room for contacts; `public_books` address books the owner picked share half of
    /// it between them, kept back from the account's own books.
    pub(crate) fn new(public_books: usize) -> ContactsRoom {
        let (reserve_contacts, reserve_bytes) = if public_books == 0 { (0, 0) } else { (MAX_CONTACTS_RUN / 2, MAX_CONTACT_BYTES_RUN / 2) };
        ContactsRoom { contacts: MAX_CONTACTS_RUN, bytes: MAX_CONTACT_BYTES_RUN, reserve_contacts, reserve_bytes }
    }

    /// A room of exact parts, for tests that need the run to run out at a known contact.
    #[cfg(test)]
    pub(crate) fn sized(contacts: usize, bytes: usize) -> ContactsRoom {
        ContactsRoom { contacts, bytes, reserve_contacts: 0, reserve_bytes: 0 }
    }

    /// Take one contact's room: false when the run has read enough — then the room is spent
    /// whole, so that nothing more is read in this run — or when this one copy outgrows the
    /// bytes left, which only stops this read from keeping more of them. The account's own
    /// reads (`own`) stop where the picked public books' share begins.
    pub(crate) fn spend(&mut self, contact: &RemoteContact, own: bool) -> bool {
        let bytes = kept_bytes(contact);
        if self.contacts == 0 {
            return false;
        }
        if bytes > self.bytes {
            // (A copy bigger than the bytes left says nothing about the room itself: this read
            // stops keeping here, but the slots stay. A later confirmation that carries a
            // contact gone frees bytes and its slot, and the next book is to find them — not a
            // slot count erased by a refusal that erased nothing (#1270 review round 36).)
            return false;
        }
        if own && (self.contacts.saturating_sub(1) < self.reserve_contacts || self.bytes.saturating_sub(bytes) < self.reserve_bytes) {
            return false;
        }
        self.contacts = self.contacts.saturating_sub(1);
        self.bytes = self.bytes.saturating_sub(bytes);
        true
    }

    /// The room one of `books` reads may take: each picked book gets a share, so a large one
    /// can't leave the later picks empty (#1270 review).
    pub(crate) fn share(&self, books: usize) -> (usize, usize) {
        let books = books.max(1);
        (self.contacts.checked_div(books).unwrap_or(0), self.bytes.checked_div(books).unwrap_or(0))
    }

    /// A contact kept is not kept after all: its place and bytes are free again.
    pub(crate) fn free(&mut self, contact: &RemoteContact) {
        self.contacts = self.contacts.saturating_add(1);
        self.bytes = self.bytes.saturating_add(kept_bytes(contact));
    }

    /// Room to read the contacts `old` (id and bytes held) again: their own places and no other,
    /// with their bytes and those still free.
    fn places_of(&self, old: &std::collections::HashMap<String, usize>) -> ContactsRoom {
        let bytes = old.values().fold(self.bytes, |sum, bytes| sum.saturating_add(*bytes));
        ContactsRoom { contacts: old.len(), bytes, reserve_contacts: 0, reserve_bytes: 0 }
    }

    /// Put what was read again in the old copies' place and count the difference; one that
    /// doesn't fit leaves the old copy, with its room. With the read `whole`, one that didn't
    /// come is gone from the server. Answers whether everything is now as the server has it.
    pub(crate) fn adopt(
        &mut self,
        kept: &mut Vec<RemoteContact>,
        old: &std::collections::HashMap<String, usize>,
        fresh: Vec<RemoteContact>,
        whole: bool,
    ) -> bool {
        let came: std::collections::HashSet<String> = fresh.iter().map(|c| c.id.clone()).collect();
        if whole {
            kept.retain(|c| {
                let gone = old.contains_key(&c.id) && !came.contains(&c.id);
                if gone {
                    self.free(c);
                }
                !gone
            });
        }
        let at: std::collections::HashMap<String, usize> = kept.iter().enumerate().map(|(i, c)| (c.id.clone(), i)).collect();
        let mut fitted = true;
        // (Those that shrink first: what they free is there for those that grow.)
        let mut fresh = fresh;
        let grows = |c: &RemoteContact| kept_bytes(c) > old.get(&c.id).copied().unwrap_or(0);
        fresh.sort_by_key(grows);
        for contact in fresh {
            let Some(held) = at.get(&contact.id).and_then(|i| kept.get_mut(*i)) else { continue };
            let before = kept_bytes(held);
            let after = kept_bytes(&contact);
            if after > self.bytes.saturating_add(before) {
                fitted = false;
                continue;
            }
            self.bytes = self.bytes.saturating_add(before).saturating_sub(after);
            *held = contact;
        }
        whole && fitted
    }

    /// What the room still holds: an increase of this over a round is room a replacement or a
    /// confirmed deletion handed back — progress even when no contact came in (#1270 review).
    pub(crate) fn spare(&self) -> (usize, usize) {
        (self.contacts, self.bytes)
    }

    /// Whether no contact at all fits any more: none may be taken, or no room is left for the
    /// smallest one.
    pub(crate) fn spent(&self) -> bool {
        self.contacts == 0 || self.bytes < kept_bytes(&RemoteContact::default())
    }

    /// The picked public books have had their turn: what was kept back for them comes back to
    /// the account's own reads (#1270 review).
    pub(crate) fn release(&mut self) {
        self.reserve_contacts = 0;
        self.reserve_bytes = 0;
    }

    /// Whether the account's own reads have taken all their books may take: what the run holds
    /// now belongs to the picked public books, and listing another own book would only ask for
    /// contacts it can't keep (#1270 review).
    pub(crate) fn own_spent(&self) -> bool {
        self.contacts <= self.reserve_contacts || self.bytes.saturating_sub(self.reserve_bytes) < kept_bytes(&RemoteContact::default())
    }
}
/// The bytes a contact holds: every string kept of it, each with what a string itself takes.
pub(crate) fn kept_bytes(c: &RemoteContact) -> usize {
    let names = [&c.id, &c.change_key, &c.display_name, &c.first, &c.middle, &c.last, &c.nickname, &c.company, &c.title, &c.department, &c.notes];
    let labeled = c.emails.iter().chain(&c.phones).flat_map(|e| [&e.label, &e.value]);
    let addresses = c.addresses.iter().flat_map(|a| [&a.label, &a.street, &a.city, &a.region, &a.postal_code, &a.country]);
    let lists = c.websites.iter().chain(c.categories.iter().flatten());
    names.into_iter().chain(labeled).chain(addresses).chain(lists).fold(0, |sum, s| sum.saturating_add(s.len()).saturating_add(size_of::<String>()))
}
/// What one run may hold of the events it reads: their number across all its calendars, and the
/// bytes of everything kept of them together. Each calendar is bounded on its own
/// ([`mailcraft_model::remote::MAX_EVENTS`], and each event's text and lists by the reader), but
/// a broken or hostile server listing many full calendars would make one run hold them all at
/// once. A person's own calendars stay far below this. Once the budget is spent, what is left is
/// not read, and neither the calendar list nor any download cut short is taken as whole.
const MAX_EVENTS_RUN: usize = 50_000;
const MAX_EVENT_BYTES_RUN: usize = 64 * 1024 * 1024;

/// What a run still has room for, spent as events come in.
#[derive(Clone, Copy)]
pub(crate) struct EventsRoom {
    events: usize,
    bytes: usize,
    /// What the account's own calendars leave for the picked public ones.
    reserve_events: usize,
    reserve_bytes: usize,
    /// An event didn't fit: nothing more is taken until room is handed back. (What is left is
    /// still counted, for the reads that come after.)
    full: bool,
}

impl EventsRoom {
    pub(crate) fn new() -> EventsRoom {
        EventsRoom { events: MAX_EVENTS_RUN, bytes: MAX_EVENT_BYTES_RUN, reserve_events: 0, reserve_bytes: 0, full: false }
    }

    /// The tests' room: exactly `events` events and `bytes` bytes, nothing kept back.
    #[cfg(test)]
    pub(crate) fn for_tests(events: usize, bytes: usize) -> EventsRoom {
        EventsRoom { events, bytes, ..EventsRoom::new() }
    }

    /// The run's room with a quarter kept back for the picked public calendars: own calendars
    /// are read first on every run, and full ones would otherwise leave the picks unread for
    /// good (#1365 review). [`EventsRoom::release`] hands it over.
    pub(crate) fn keeping_back(public_calendars: usize) -> EventsRoom {
        let (reserve_events, reserve_bytes) = if public_calendars == 0 { (0, 0) } else { (MAX_EVENTS_RUN / 4, MAX_EVENT_BYTES_RUN / 4) };
        EventsRoom { reserve_events, reserve_bytes, ..EventsRoom::new() }
    }

    /// Give back the room of events that aren't kept any more — read again, or dropped. The
    /// room comes back for what comes after; a run cut short by the budget says so by staying
    /// full, which the caller restores when the cut was the reason (#1365 review).
    pub(crate) fn give_back(&mut self, events: &[RemoteEvent]) {
        self.events = self.events.saturating_add(events.len());
        self.bytes = events.iter().map(event_bytes).fold(self.bytes, usize::saturating_add);
        self.full = false;
    }

    /// What one of `calendars` reads may take of what is left.
    pub(crate) fn share(&self, calendars: usize) -> EventsRoom {
        let calendars = calendars.max(1);
        EventsRoom {
            events: self.events.checked_div(calendars).unwrap_or(0),
            bytes: self.bytes.checked_div(calendars).unwrap_or(0),
            ..EventsRoom::new()
        }
    }

    /// Take the room of events read with a share of this one.
    pub(crate) fn take(&mut self, events: &[RemoteEvent]) {
        self.events = self.events.saturating_sub(events.len());
        self.bytes = events.iter().map(event_bytes).fold(self.bytes, usize::saturating_sub);
    }

    /// The own calendars are read: what was kept back is the public calendars' now.
    pub(crate) fn release(&mut self) {
        self.reserve_events = 0;
        self.reserve_bytes = 0;
        self.full = false;
    }

    /// Take one event's room: false when the run has read enough, and then the room is spent
    /// whole, so that nothing more is read in this run.
    fn spend(&mut self, event: &RemoteEvent) -> bool {
        if self.full || self.events <= self.reserve_events || !self.spend_bytes(event_bytes(event)) {
            self.full = true;
            return false;
        }
        self.events = self.events.saturating_sub(1);
        true
    }

    /// Take `bytes` more of what is kept of events already taken: false when they don't fit,
    /// and then the room is spent whole.
    fn spend_bytes(&mut self, bytes: usize) -> bool {
        if bytes > self.bytes.saturating_sub(self.reserve_bytes) {
            self.full = true;
            return false;
        }
        self.bytes = self.bytes.saturating_sub(bytes);
        true
    }

    /// Take the room of an event back that stepped aside for its copy: the capacity decides
    /// here, not the stop flag - the room the step aside freed is real room, and a copy that
    /// failed for the byte budget must not cost the master its place. The stop flag stays for
    /// what comes after; the caller keeps saying the read isn't whole when the copy failed
    /// (#1270 review).
    fn restore(&mut self, event: &RemoteEvent) -> bool {
        let bytes = event_bytes(event);
        if self.events <= self.reserve_events || bytes > self.bytes.saturating_sub(self.reserve_bytes) {
            return false;
        }
        self.events = self.events.saturating_sub(1);
        self.bytes = self.bytes.saturating_sub(bytes);
        true
    }

    /// Whether no event at all fits any more: none may be taken, or no room is left for the
    /// smallest one.
    pub(crate) fn spent(&self) -> bool {
        self.full || self.events <= self.reserve_events || self.bytes.saturating_sub(self.reserve_bytes) < event_bytes(&RemoteEvent::default())
    }
}

/// A calendar a share of the run's room cut short or left unread: what it takes to read it again.
pub(crate) struct CutCalendar {
    pub(crate) folder: FolderInfo,
    /// The id its events go by.
    pub(crate) calendar: String,
    /// The group of its download (empty: the account's own).
    pub(crate) group: String,
    pub(crate) from: i64,
    pub(crate) to: i64,
    pub(crate) plain: bool,
}

/// Whether one cut calendar's read came whole: the download of the cut's own group answers for
/// it. Ordinary retries carry the group their ask came in under, and a check on the empty group
/// would leave a finished retry unseen — the list incomplete, and the calendars the server no
/// longer lists beyond removal (#1270 review round 22).
pub(crate) fn cut_read_whole(out: &mailcraft_model::sync::EwsDirectoryResult, cut: &CutCalendar) -> bool {
    out.events.iter().any(|d| d.group == cut.group && d.calendar == cut.calendar && d.complete)
}

/// The bytes an event holds: the event itself, and every string and list kept of it.
fn event_bytes(e: &RemoteEvent) -> usize {
    let text = |s: &String| s.len().saturating_add(size_of::<String>());
    let address = |a: &mailcraft_model::Address| text(&a.name).saturating_add(text(&a.email));
    let strings = [&e.id, &e.change_key, &e.uid, &e.title, &e.location, &e.description, &e.start_zone, &e.end_zone, &e.series, &e.token];
    let own = strings
        .into_iter()
        .chain(&e.categories)
        .chain(e.online.iter().map(|o| &o.join_url))
        .fold(size_of::<RemoteEvent>(), |sum, s| sum.saturating_add(text(s)));
    let people = e.attendees.iter().map(|a| address(&a.address).saturating_add(size_of::<mailcraft_model::Attendee>()));
    let proposals = e.proposals.iter().map(|p| address(&p.from).saturating_add(size_of::<mailcraft_model::remote::RemoteProposal>()));
    let rule = e.recurrence.iter().map(|r| r.by_day.len().saturating_mul(size_of::<mailcraft_time::Weekday>()));
    people.chain(proposals).chain(rule).chain(e.organizer.iter().map(address)).fold(own, usize::saturating_add)
}
/// Most changes one run carries of each kind.
const MAX_CHANGES: usize = 5_000;

/// Read the directory of `request`: the changes first, then the folders and what they hold.
pub async fn sync_directory<E: HttpExchange>(
    client: &Client,
    exchange: &E,
    request: &mailcraft_model::sync::EwsDirectoryRequest,
    cancel: &AtomicBool,
    wait: &mut dyn FnMut(u32) -> bool,
) -> mailcraft_model::sync::EwsDirectoryResult {
    let mut run = Run {
        client,
        exchange,
        cancel,
        wait,
        shape: crate::items::Shape::Full,
        flag_lacking: false,
        preview_lacking: false,
        read_unsaid: false,
        own: Default::default(),
        reread_folders: false,
        needs_change_key: false,
        recipients_unsaid: false,
        one_at_a_time: crate::run::ONE_AT_A_TIME,
        confirm_at_a_time: crate::run::CONFIRM_ONE_AT_A_TIME,
        sends: 0,
        send_cap: usize::MAX,
        route: None,
        routes: Default::default(),
        page: crate::run::PAGE,
        page_said: false,
        store: crate::folder::Store::Primary,
        on_screen: &crate::run::no_folder,
    };
    let mut out = mailcraft_model::sync::EwsDirectoryResult {
        account: request.account,
        email: request.email.clone(),
        url: request.url.clone(),
        username: request.username.clone(),
        ..Default::default()
    };
    if let Err(stop) = run.directory(request, &mut out).await {
        // (A run stopped part way lists only some of the calendars: none is taken for gone.)
        if let Some(list) = out.calendars.as_mut() {
            list.complete = false;
        }
        match stop {
            Asked::Stop(why) => stop_line(why, &mut out),
            Asked::Code(_) | Asked::Bad | Asked::TooLarge | Asked::Lost | Asked::Unreadable => {
                out.errors.push("The server's answer for the directory couldn't be used".to_owned());
            }
        }
    }
    // (A listing asked for that the run never came to is one that couldn't be made, not one
    // still on its way.)
    if request.browse_public {
        out.public_browsed = true;
        out.public_browse_token = request.browse_token;
    }
    out.errors.truncate(mailcraft_model::sync::MAX_EWS_ERRORS);
    out
}

/// What a stop says, in words that name nothing of the server.
fn stop_line(stop: Stop, out: &mut mailcraft_model::sync::EwsDirectoryResult) {
    match stop {
        Stop::Cancelled => {}
        Stop::Auth => out.auth_refused = true,
        Stop::Busy(seconds) => out.busy_for = Some(seconds.max(1)),
        Stop::Tls => out.errors.push("Couldn't set up a secure connection with the server".to_owned()),
        Stop::Unreachable => out.errors.push("Couldn't reach the server".to_owned()),
        Stop::Line(text) => out.errors.push(text.to_owned()),
    }
}

impl<E: HttpExchange> Run<'_, E> {
    async fn directory(
        &mut self,
        request: &mailcraft_model::sync::EwsDirectoryRequest,
        out: &mut mailcraft_model::sync::EwsDirectoryResult,
    ) -> Result<(), Asked> {
        let mailbox = request.mailbox.trim();
        let mailbox = (!mailbox.is_empty()).then_some(mailbox);
        // What was changed here goes first, as mail does.
        if let Some(upload) = &request.changes {
            let mut uploaded = EventsUploaded { account: request.account, email: request.email.clone(), ..Default::default() };
            let owner = mailcraft_model::Address::new(&request.name, &request.email);
            let mut pushing =
                Pushing { zone: &upload.zone, owner: &owner, mailbox: mailbox.unwrap_or(""), before: Default::default(), after: Default::default() };
            let mut stopped: Option<Stop> = None;
            for op in upload.ops.iter().take(MAX_CHANGES) {
                if let Some(stop) = &stopped {
                    // (The run stopped: the rest are not tried, and wait for the next.)
                    uploaded.outcomes.push(refusal(EventOutcome { op: op.clone(), ..Default::default() }, Asked::Stop(stop.clone())));
                    continue;
                }
                let (outcome, stop) = self.push_event(op, &mut pushing).await;
                uploaded.outcomes.push(outcome);
                stopped = stop;
            }
            out.uploaded = Some(uploaded);
            if let Some(stop) = stopped {
                return Err(Asked::Stop(stop));
            }
        }
        if let Some(upload) = &request.contact_changes {
            let mut uploaded = ContactsUploaded { account: request.account, email: request.email.clone(), ..Default::default() };
            let mut stopped: Option<Stop> = None;
            for op in upload.ops.iter().take(MAX_CHANGES) {
                if let Some(stop) = &stopped {
                    // (The run stopped: the rest are not tried, and wait for the next.) A create
                    // never sent must not take the unnamed Done meant for one whose connection
                    // died after the request went out: it waits in the queue like the rest.
                    let outcome = if matches!(op.kind, ContactChangeKind::Create) && matches!(stop, Stop::Unreachable | Stop::Tls) {
                        ContactOutcome {
                            op: op.clone(),
                            result: ContactResult::Failed,
                            error: "the server couldn't be reached".to_owned(),
                            ..Default::default()
                        }
                    } else {
                        refusal_contact(ContactOutcome { op: op.clone(), ..Default::default() }, Asked::Stop(stop.clone()))
                    };
                    uploaded.outcomes.push(outcome);
                    continue;
                }
                let (outcome, stop) = self.push_contact(op, mailbox.unwrap_or("")).await;
                uploaded.outcomes.push(outcome);
                stopped = stop;
            }
            out.contacts_uploaded = Some(uploaded);
            if let Some(stop) = stopped {
                return Err(Asked::Stop(stop));
            }
        }
        // (What one run may hold of events, shared by the account's own calendars and the picked
        // public ones: two budgets would let one run hold twice what one run may (#1270 review).)
        let public_calendars = picked_calendars(request);
        let mut events_room = EventsRoom::keeping_back(public_calendars);
        let mut cut_calendars: Vec<CutCalendar> = Vec::new();
        // (The account's own calendars the capped list couldn't hold, by their ids: a picked
        // public folder may not stand for one of them either, listed here or not (#1270 review).)
        let mut own_unlisted: Vec<String> = Vec::new();
        // (Whether nothing but the room left the calendar list short of whole.)
        let mut only_room = false;
        // The account's calendars: a refused or changed item is then read as the server has it.
        if request.calendars {
            match self.read_calendars(request, mailbox, out, &mut events_room, &mut cut_calendars, &mut own_unlisted).await {
                Ok(room_alone) => only_room = room_alone,
                Err(Asked::Stop(stop)) => return Err(Asked::Stop(stop)),
                Err(_) => out.errors.push("Couldn't read the calendars from the server".to_owned()),
            }
        }
        events_room.release();
        // The account's address books, the same way. (What one run holds of contacts: the account's
        // own books and the picked public ones share one room, as the account's own books do.)
        let public_books = if request.contacts {
            request.public.iter().take(mailcraft_model::MAX_PUBLIC_FOLDERS).filter(|p| p.kind == mailcraft_model::PublicFolderKind::Contacts).count()
        } else {
            0
        };
        // (The reservation only stands for picks that can still take a result place: the mailbox
        // refuses a new mirror at the storage cap, and a place held back for a pick that can
        // never be stored locks one of the account's own books out of every refresh (#1270
        // review).)
        let placeable = if request.contacts { public_books.min(request.public_book_room.unwrap_or(public_books)) } else { 0 };
        let mut room = ContactsRoom::new(placeable);
        let mut main_remote: Option<String> = None;
        let mut first_listed: std::collections::HashMap<String, Option<Vec<(String, String)>>> = std::collections::HashMap::new();
        if request.contacts {
            match self.read_contacts(request, mailbox, out, &mut room, placeable > 0, placeable).await {
                Ok((main, listed)) => {
                    main_remote = main;
                    first_listed = listed;
                }
                Err(Asked::Stop(stop)) => return Err(Asked::Stop(stop)),
                Err(_) => out.errors.push("Couldn't read the contacts from the server".to_owned()),
            }
        }
        // The public folders' calendars and books the owner picked, and their listing when asked.
        if mailbox.is_none() {
            // (Only the calendars the public phase left short keep the list short of whole for
            // the retry: the books' troubles are said, but say nothing about the calendar
            // inventory (#1365 review).)
            let cal_short = self.public_folders(request, out, &mut room, &mut events_room, &own_unlisted).await?;
            only_room &= !cal_short;
        }
        // (The share of events kept for the public calendars is no longer needed: what they left
        // goes to the own calendars it cut short. A room the public phase filled is no reason to
        // skip the retries: each one first credits the download its read would replace and only
        // then asks for room - a smaller copy on the server can fit in the old charge's place
        // (#1365 review).)
        if public_calendars > 0 && !cut_calendars.is_empty() {
            if let Err(Asked::Stop(stop)) = self.read_calendars_again(request, out, &mut events_room, &cut_calendars).await {
                return Err(Asked::Stop(stop));
            }
            if only_room
                && cut_calendars.iter().all(|cut| cut_read_whole(out, cut))
                && let Some(list) = &mut out.calendars
            {
                list.complete = true;
            }
        }
        // (The reservation did its work: what the picked books left standing comes back to the
        // account's own books, so an empty pick no longer keeps the last of every run's contacts
        // unread. Only a run that kept a reservation back has anything to give back — with no
        // picks the own books held the whole room from the start, and re-listing their short
        // books would only ask the server again for what the room couldn't keep (#1270 review).)
        if request.contacts && placeable > 0 && !room.spent() {
            let short: Vec<String> = out
                .contacts
                .iter()
                .filter(|d| d.account == request.account && !d.complete)
                .filter_map(|d| d.folder.as_ref().filter(|f| f.owner == mailcraft_model::contact_sync::FolderOwner::Own).map(|f| f.id.clone()))
                .collect();
            if !short.is_empty() {
                room.release();
                if let Err(Asked::Stop(stop)) =
                    self.read_own_continuation(request, mailbox, out, &mut room, &short, main_remote.as_deref(), &first_listed).await
                {
                    return Err(Asked::Stop(stop));
                }
            }
        }
        Ok(())
    }

    /// The folders of one class: the default one (`well_known`) first, then every other folder of
    /// `class` below the top of the mailbox, and whether that list is whole. One in Deleted Items
    /// (a calendar the owner deleted elsewhere goes there, and stays until it is emptied) is not
    /// live, and is left out; when which those are can't be told, the list isn't whole, so nothing
    /// here goes for not being in it.
    async fn folders_of(
        &mut self,
        well_known: DistinguishedFolder,
        class: &str,
        mailbox: Option<&str>,
    ) -> Result<(Option<FolderInfo>, Vec<FolderInfo>, bool), Asked> {
        let mut get = GetFolder::new(&[well_known]).full();
        if let Some(address) = mailbox {
            get = get.in_mailbox(address);
        }
        let default = match self
            .ask(&get.element(), &|reply| {
                let mut answers = get.answer(reply)?;
                if answers.len() != 1 {
                    return Err(crate::Error::Unexpected);
                }
                answers.pop().ok_or(crate::Error::Unexpected)?
            })
            .await
        {
            Ok(folder) => Some(folder),
            Err(Asked::Code(ResponseCode::FolderNotFound | ResponseCode::NonExistentMailbox)) => None,
            Err(other) => return Err(other),
        };
        let (deleted, deleted_told) = self.deleted_of(class, mailbox).await?;
        let mut all: Vec<FolderInfo> = Vec::new();
        let mut complete = false;
        let mut whole_so_far = deleted_told;
        let mut offset = 0u32;
        for _ in 0..MAX_PAGES {
            let mut find = FindFolder::new(DistinguishedFolder::MessageRoot, true, offset, 512);
            if let Some(address) = mailbox {
                find = find.in_mailbox(address);
            }
            let page = match self.ask(&find.element(), &|reply| find.answer(reply)).await {
                Ok(page) => page,
                // (A server that lets the owner into the folder it is given but not list the
                // mailbox — Grommunio does — still has that folder.)
                Err(Asked::Code(ResponseCode::AccessDenied | ResponseCode::FolderNotFound | ResponseCode::NonExistentMailbox))
                    if mailbox.is_some() && default.is_some() =>
                {
                    let default = default.clone().into_iter().collect::<Vec<_>>();
                    return Ok((default.first().cloned(), default, false));
                }
                Err(other) => return Err(other),
            };
            let before = page.listed;
            // (One the server listed that couldn't be read: the list isn't whole.)
            let unread = page.folders.len() < page.listed;
            all.extend(page.folders.into_iter().filter(|folder| folder.class.eq_ignore_ascii_case(class) && !deleted.contains(&folder.id)));
            if all.len() > MAX_FOLDERS_LISTED {
                // (A mailbox with more calendars than are kept: what was listed is not the whole.)
                all.truncate(MAX_FOLDERS_LISTED);
                break;
            }
            if page.last || before == 0 {
                complete = page.last && !unread && whole_so_far;
                break;
            }
            whole_so_far &= !unread;
            offset = offset.saturating_add(u32::try_from(before).unwrap_or(u32::MAX));
        }
        // The default calendar first, wherever the listing put it: it is never the one left out
        // when there are more calendars than are kept (CodeRabbit on #962).
        if let Some(default) = &default {
            all.retain(|folder| folder.id != default.id);
            all.insert(0, default.clone());
        }
        Ok((default, all, complete))
    }

    /// The folders of `class` anywhere in Deleted Items, and whether that is all of them.
    async fn deleted_of(&mut self, class: &str, mailbox: Option<&str>) -> Result<(HashSet<FolderId>, bool), Asked> {
        let mut deleted = HashSet::new();
        let mut offset = 0u32;
        for _ in 0..MAX_PAGES {
            let mut find = FindFolder::new(DistinguishedFolder::DeletedItems, true, offset, 512);
            if let Some(address) = mailbox {
                find = find.in_mailbox(address);
            }
            let page = match self.ask(&find.element(), &|reply| find.answer(reply)).await {
                Ok(page) => page,
                Err(Asked::Stop(stop)) => return Err(Asked::Stop(stop)),
                Err(_) => {
                    log::info!("ews: the folders in Deleted Items couldn't be listed; the folder list is not taken as whole");
                    return Ok((deleted, false));
                }
            };
            // (One listed that couldn't be read may be one of them.)
            let whole = page.folders.len() >= page.listed;
            for folder in page.folders.into_iter().filter(|folder| folder.class.eq_ignore_ascii_case(class)) {
                if deleted.len() >= MAX_FOLDERS_LISTED {
                    return Ok((deleted, false));
                }
                deleted.insert(folder.id);
            }
            if !whole {
                return Ok((deleted, false));
            }
            if page.last || page.listed == 0 {
                return Ok((deleted, page.last));
            }
            offset = offset.saturating_add(u32::try_from(page.listed).unwrap_or(u32::MAX));
        }
        Ok((deleted, false))
    }

    /// The account's calendars and their events in `request.from..request.to`, into `out`. A
    /// calendar whose events can't be read is said and left as it is here; the others are read.
    async fn read_calendars(
        &mut self,
        request: &mailcraft_model::sync::EwsDirectoryRequest,
        mailbox: Option<&str>,
        out: &mut mailcraft_model::sync::EwsDirectoryResult,
        room: &mut EventsRoom,
        // The calendars the room cut short or left unread.
        cut: &mut Vec<CutCalendar>,
        // The calendars the capped list leaves out, by their ids: a public pick may not stand
        // for one of them either (#1270 review).
        unlisted: &mut Vec<String>,
        // Answers whether nothing but the room left the list short of whole.
    ) -> Result<bool, Asked> {
        let (default, folders, complete) = self.folders_of(DistinguishedFolder::Calendar, directory::CALENDAR_CLASS, mailbox).await?;
        // (The picked public calendars go into the same list after these: their places are kept,
        // or an account with as many calendars of its own would never show them.)
        let places = mailcraft_model::remote::MAX_REMOTE_CALENDARS.saturating_sub(picked_calendars(request));
        unlisted.extend(folders.iter().skip(places).map(|folder| folder.id.as_str().to_owned()));
        let mut list = CalendarsDownload {
            account: request.account,
            email: request.email.clone(),
            complete: complete && folders.len() <= places,
            ..Default::default()
        };
        let mut room_alone = list.complete;
        // (The stretch as asked for: a request's own check keeps it ordered and bounded.)
        let (from, to) = (request.from, request.to.max(request.from.saturating_add(1)));
        let plain = mailbox.is_some();
        // (The ordinary group, the same label the list above gives these calendars' rows: the
        // engine answers an ordinary ask under it, and a cut read that asks again has to name
        // the group its ask came in under (#1270 review round 21).)
        let short = |folder: &FolderInfo, calendar: String| CutCalendar {
            folder: folder.clone(),
            calendar,
            group: "My Calendars".to_owned(),
            from,
            to,
            plain,
        };
        for folder in folders.iter().take(places) {
            let main = default.as_ref().is_some_and(|default| default.id == folder.id);
            // (The main calendar's events come with no calendar id, as a Microsoft account's do;
            // the list names it by its real id, and `apply_calendars` makes its origin empty.)
            let remote_id = if main { String::new() } else { folder.id.as_str().to_owned() };
            list.calendars.push(RemoteCalendar {
                id: folder.id.as_str().to_owned(),
                name: if main { String::new() } else { clean_name(&folder.display_name) },
                group: "My Calendars".to_owned(),
                rights: folder.rights,
                main,
                ..Default::default()
            });
            if room.spent() {
                // (The run holds as many events as one run may: this calendar is left unread, and
                // no list is taken as whole, so nothing here is removed for not being read.)
                list.complete = false;
                cut.push(short(folder, remote_id));
                continue;
            }
            // (Only an ordinary row's ask: a public mirror answering to the same server id
            // keeps its own series, and this read must not ask them against its days (#1270
            // review). The mirror is recognized as the merge recognizes one - a padded label
            // names the same group (#1270 review round 33).)
            let known: &[String] = request
                .series
                .iter()
                .find(|ask| ask.calendar == remote_id && !mailcraft_model::is_public_group(&ask.group))
                .map(|ask| ask.series.as_slice())
                .unwrap_or_default();
            // (Read against a copy of the room, committed only when the download is kept: what a
            // read asked for and then lost — a series read, a view refused — must not leave the
            // later calendars of this run short (#1365 review).)
            let mut trial = *room;
            match self.read_events(folder, &remote_id, from, to, mailbox.is_some(), known, &mut trial).await {
                Ok(mut download) => {
                    *room = trial;
                    download.account = request.account;
                    download.email = request.email.clone();
                    // (The list above files these calendars' rows under the ordinary group, and
                    // the engine resolves a download by the group it names: an unlabelled one
                    // whose server id also stands under a picked public folder would join the
                    // read-only mirror (#1270 review round 21).)
                    download.group = "My Calendars".to_owned();
                    if !download.complete && room.spent() {
                        // (Cut short: the list is not whole until this calendar's read is.)
                        cut.push(short(folder, remote_id));
                        list.complete = false;
                    } else {
                        room_alone &= download.complete;
                    }
                    out.events.push(download);
                }
                Err(Asked::Stop(stop)) => {
                    out.calendars = Some(list);
                    return Err(Asked::Stop(stop));
                }
                // (One calendar that can't be read keeps what is here of it; the others are read.)
                Err(_) => {
                    list.complete = false;
                    room_alone = false;
                    out.errors.push("Couldn't read a calendar from the server".to_owned());
                }
            }
        }
        // (The list of calendars is short of whole when one was left unread or its download cut
        // short, both said above: a last read that spent the room whole changes nothing — every
        // calendar is listed, and its events keep their own flag (#1365 review).)
        out.calendars = Some(list);
        Ok(room_alone)
    }

    /// The account's contacts, folder by folder, into `out`. A folder whose contacts can't be
    /// read is said and left as it is here; the others are read. No list says the whole mailbox
    /// was read — when the folders or a folder's contacts aren't whole, its downloads say so.
    /// The account's own books: what each brought, whether each is whole, and — for the short
    /// ones and only when `keep_listings` — the ids its listing named, which the continuation
    /// merges against (#1270 review). Without picked public books no continuation can run, and
    /// the listings would only be held to nothing.
    async fn read_contacts(
        &mut self,
        request: &mailcraft_model::sync::EwsDirectoryRequest,
        mailbox: Option<&str>,
        out: &mut mailcraft_model::sync::EwsDirectoryResult,
        room: &mut ContactsRoom,
        keep_listings: bool,
        // How many places of the account's lists of folders the picked public books keep back:
        // the own books are read first and would otherwise fill every one of them, and a picked
        // book would be skipped on every run for as long as the own books still fit — the same
        // reserve the calendar pass makes (#1270 review).
        reserved: usize,
    ) -> Result<(Option<String>, std::collections::HashMap<String, Option<Vec<(String, String)>>>), Asked> {
        let (default, folders, listed) = self.folders_of(DistinguishedFolder::Contacts, directory::CONTACTS_CLASS, mailbox).await?;
        // (Which folder physically stood under the Contacts name in this lookup: the one the
        // main book, named by nothing of its own, stands for.)
        let main_remote = default.as_ref().map(|f| f.id.as_str().to_owned());
        // (More folders than one read keeps: which are missing is not known, so no folder's list
        // may remove contacts here.)
        let own_places = mailcraft_model::contact_sync::MAX_CONTACT_FOLDERS.saturating_sub(reserved);
        let whole_books = listed && folders.len() <= own_places;
        let mut listed_books: Vec<String> = Vec::new();
        // (What the continuation pass may check books against: `Some` is a walked listing, `None`
        // a book whose listing the run couldn't retain. A hostile server names tens of thousands
        // of ids per book and fails every item read, and the run would otherwise hold every
        // listing it walked while keeping no contact at all (#1270 review).)
        let mut first_listed: std::collections::HashMap<String, Option<Vec<(String, String)>>> = std::collections::HashMap::new();
        let mut retain = MAX_LISTING_RETAIN;
        // (Contacts this run made, by the book they went into: the mailbox holds them now,
        // though the request's snapshot predates them — they join each book's held ids for the
        // omission checks (#1270 review round 26).)
        let created = created_contacts(out);
        for folder in folders.iter().take(own_places) {
            let main = default.as_ref().is_some_and(|default| default.id == folder.id);
            // (The main folder is named by nothing of its own, as a Microsoft account's contacts
            // are; the list still carries the name the server gives it.)
            let book = RemoteContactFolder {
                id: if main { String::new() } else { folder.id.as_str().to_owned() },
                name: clean_book_name(&folder.display_name),
                parent: String::new(),
                owner: FolderOwner::Own,
                writable: folder.rights.can_edit(),
            };
            // (Listed is listed: a book the server names counts as present even when its
            // contacts can't be read — a failed read must not remove a book.)
            listed_books.push(book.id.clone());
            if room.spent() {
                // (The run holds as many contacts as one run may: this folder is left unread,
                // and an unread list removes nothing here.)
                out.contacts.push(ContactsDownload {
                    account: request.account,
                    email: request.email.clone(),
                    complete: false,
                    contacts: Vec::new(),
                    folder: Some(book),
                    read_at: request.read_at,
                    ..Default::default()
                });
                continue;
            }
            // (What the mailbox holds in this book, if the caller said: a listing of several
            // pages only gets its deletions confirmed against it (#1270 review) — and what this
            // run made counts as held from the moment the server named it (#1270 review
            // round 26).)
            let held: Option<Vec<String>> = request.contact_held.as_ref().map(|books| {
                // (Only the books of this run's own owner answer here: an ordinary folder and a
                // picked public one can carry the same remote id (#1270 review round 35).)
                let mut ids: Vec<String> = books.iter().find(|b| b.book == book.id && !b.public).map(|b| b.ids.clone()).unwrap_or_default();
                for (made_book, id) in &created {
                    if made_book == &book.id && !ids.iter().any(|h| h == id) {
                        ids.push(id.clone());
                    }
                }
                ids
            });
            // (What a stop mid-book leaves behind: the fetches and removal words of this book,
            // published as an incomplete read before the stop goes on (#1270 review round 34).)
            let mut on_stop = Option::<(Vec<RemoteContact>, Vec<String>)>::None;
            match self.read_book(folder, mailbox, &mut *room, held.as_deref(), &mut on_stop).await {
                Ok((contacts, complete, listed, gone)) => {
                    if keep_listings && !complete && !listed.is_empty() {
                        if listed.len() <= retain {
                            retain = retain.saturating_sub(listed.len());
                            first_listed.insert(book.id.clone(), Some(listed));
                        } else {
                            // (Out of the run's metadata budget: the continuation can't check
                            // this book against its first listing, and won't claim it whole.)
                            first_listed.insert(book.id.clone(), None);
                        }
                    }
                    out.contacts.push(ContactsDownload {
                        account: request.account,
                        email: request.email.clone(),
                        // (A book's own read says whether the book is whole, and the account's
                        // inventory of books says which books there are: a capped inventory
                        // withholds the removal of a book (`contact_listed`, above), not the
                        // deletions of a book that was read to its end (#1270 review).)
                        complete,
                        contacts,
                        // (Removals a confirmation read vouched for one by one: the merge takes
                        // these even while the book says it isn't whole.)
                        gone,
                        folder: Some(book),
                        read_at: request.read_at,
                        ..Default::default()
                    });
                }
                Err(Asked::Stop(stop)) => {
                    if let Some((contacts, gone)) = on_stop {
                        out.contacts.push(ContactsDownload {
                            account: request.account,
                            email: request.email.clone(),
                            // (Never whole on a stop's strength; the merge takes its explicit
                            // removals and keeps its copies, and the listing removes nothing.)
                            complete: false,
                            contacts,
                            gone,
                            folder: Some(book),
                            read_at: request.read_at,
                            ..Default::default()
                        });
                    }
                    return Err(Asked::Stop(stop));
                }
                // (One folder that can't be read keeps what is here of it; the others are read.)
                Err(_) => out.errors.push("Couldn't read the contacts of a folder from the server".to_owned()),
            }
        }
        if whole_books {
            // (The whole set of books, kept apart from what was read of them: a book the server
            // no longer lists is gone, and the merge may say so; a partial listing says nothing.)
            out.contact_listed = vec![mailcraft_model::sync::JmapContactPlace { owner: FolderOwner::Own, state: String::new(), books: listed_books }];
        }
        Ok((main_remote, first_listed))
    }

    /// Read again the calendars a share of the room cut short, with what is left of it: one that
    /// now brings more takes the cut read's place.
    pub(crate) async fn read_calendars_again(
        &mut self,
        request: &mailcraft_model::sync::EwsDirectoryRequest,
        out: &mut mailcraft_model::sync::EwsDirectoryResult,
        room: &mut EventsRoom,
        cut: &[CutCalendar],
    ) -> Result<(), Asked> {
        for short in cut {
            let at = out.events.iter().position(|d| d.group == short.group && d.calendar == short.calendar);
            let had = at.and_then(|at| out.events.get(at)).map_or(&[][..], |d| d.events.as_slice());
            let mut again = *room;
            again.give_back(had);
            if again.spent() {
                continue;
            }
            // (The ask that belongs to this row: a cut public calendar's known series stand in
            // the public group's ask, an ordinary row's in its own — the group is what the
            // engine sends with each (#1270 review round 19). An ordinary ask may come in with
            // no group at all and was taken by the first read on that; the retry holds to the
            // same kinds the first read did, or a groupless ask leaves the retry without the
            // series the first read was asked about and their by-name checks go missing
            // (#1270 review round 25). The kinds are told apart by the same classifier the
            // first reads use, so a padded label reaches the retry it reached the first
            // read (#1270 review round 33).)
            let known: &[String] = request
                .series
                .iter()
                .find(|ask| {
                    ask.calendar == short.calendar && mailcraft_model::is_public_group(&ask.group) == mailcraft_model::is_public_group(&short.group)
                })
                .map(|ask| ask.series.as_slice())
                .unwrap_or_default();
            self.route = self.routes.get(&short.calendar).cloned();
            // (What the retry's answers said exists, the copy kept or not: a newer word than the
            // first read's removal of the same series.)
            let mut newer: Vec<String> = Vec::new();
            // (By-name series the server's own rows said it no longer has, recorded as the
            // answers come: a later request stopping the retry takes the trial with it and
            // these with it unless they stand apart (#1270 review round 30).)
            let mut confirmed_gone: Vec<String> = Vec::new();
            let read = self
                .read_events_answered(
                    &short.folder,
                    &short.calendar,
                    short.from,
                    short.to,
                    short.plain,
                    known,
                    &mut again,
                    &mut newer,
                    &mut confirmed_gone,
                )
                .await;
            self.route = None;
            let mut download = match read {
                Ok(download) => download,
                Err(Asked::Stop(stop)) => {
                    // (The stop ends the run and the cut read stands — the trial room isn't
                    // committed. But the by-name probe answers the retry already brought are the
                    // server's newer word just as they are after a failed retry: returning the
                    // first read with an older removal of a series the retry found would delete
                    // it while the server has it (#1270 review round 19).)
                    let stands: Vec<String> = confirmed_gone.iter().filter(|said| !newer.iter().any(|found| found == *said)).cloned().collect();
                    match at.and_then(|at| out.events.get_mut(at)) {
                        Some(old) => {
                            old.gone.retain(|kept| !newer.iter().any(|found| found == kept));
                            // (A removal the server's own row already confirmed about a by-name
                            // series stands on its own just as it does after a failed retry: the
                            // held copy leaves with its room and the download carries the word —
                            // the trial room is still thrown away with the retry, and the stop
                            // still goes up (#1270 review round 30) — only while nothing this
                            // retry answered for existence contradicts it. A series its listing
                            // named is recorded as standing, so the words stay apart on their own
                            // today (only an unlisted series is ever row-confirmed); the filter
                            // keeps a widened recording from ever resuming a removal against a
                            // series the retry itself saw (#1270 review round 32).)
                            apply_gone(old, &stands, room);
                        }
                        // (A calendar cut short before its first download was ever pushed has no
                        // row to carry the word on — yet the retry's own rows did confirm these
                        // series gone. They go out as their own incomplete download: no copies,
                        // nothing committed from the trial room, and the stop still goes up
                        // (#1270 review round 39).)
                        None => {
                            if !stands.is_empty() {
                                out.events.push(EventsDownload {
                                    account: request.account,
                                    email: request.email.clone(),
                                    calendar: short.calendar.clone(),
                                    group: short.group.clone(),
                                    from: short.from,
                                    to: short.to,
                                    complete: false,
                                    gone: stands,
                                    ..Default::default()
                                });
                            }
                        }
                    }
                    return Err(Asked::Stop(stop));
                }
                Err(_) => {
                    // (The cut read stands — the trial room isn't committed and nothing here
                    // says the retry finished. But what its answers already said exists is the
                    // server's newer word: a series its by-name probe found is not gone, and
                    // the older removal must not delete it while the server has it (#1270
                    // review).)
                    let stands: Vec<String> = confirmed_gone.iter().filter(|said| !newer.iter().any(|found| found == *said)).cloned().collect();
                    match at.and_then(|at| out.events.get_mut(at)) {
                        Some(old) => {
                            old.gone.retain(|kept| !newer.iter().any(|found| found == kept));
                            // (The same confirmed removals cross a plain failure boundary (#1270
                            // review round 30) — only while a later view answer hasn't brought
                            // the series back (#1270 review round 32).)
                            apply_gone(old, &stands, room);
                        }
                        // (The same word without a first-pass download as over the stop: the
                        // server's rows said it, and the retry's end must not swallow it
                        // (#1270 review round 39).)
                        None => {
                            if !stands.is_empty() {
                                out.events.push(EventsDownload {
                                    account: request.account,
                                    email: request.email.clone(),
                                    calendar: short.calendar.clone(),
                                    group: short.group.clone(),
                                    from: short.from,
                                    to: short.to,
                                    complete: false,
                                    gone: stands,
                                    ..Default::default()
                                });
                            }
                        }
                    }
                    continue;
                }
            };
            download.account = request.account;
            download.email = request.email.clone();
            download.group.clone_from(&short.group);
            match at.and_then(|at| out.events.get_mut(at)) {
                // (A complete retry stands for the whole stretch and replaces. An incomplete one
                // may hold more events than the cut read yet have lost one of them - its answer
                // says nothing about where that one went, so it replaces only when every held
                // event is in it too (#1365 review), looked up in one set made of the retry's
                // ids (#1270 review).)
                Some(old) => {
                    let fresh: std::collections::HashSet<&str> = download.events.iter().map(|made| made.id.as_str()).collect();
                    if !(download.complete
                        || (download.events.len() > old.events.len() && old.events.iter().all(|held| fresh.contains(held.id.as_str()))))
                    {
                        // (The retry's list may not stand for the stretch, but a series its
                        // by-name probe confirmed gone stands on its own: that is the server
                        // saying the series is gone, whatever else the retry couldn't read
                        // (#1270 review). The leaving copy's place comes back to the run's
                        // room itself — the trial room's refund of the held events is thrown
                        // away with the rejected retry, and the shared room still carries the
                        // cut read's charges (#1270 review).)
                        // (Older removals a newer word supersedes go first, so that what the retry
                        // itself confirms gone below — also a series it first read as a master
                        // and then found to be none — is added after, and kept (#1270 review).)
                        old.gone.retain(|kept| !fresh.contains(kept.as_str()) && !newer.iter().any(|found| found == kept));
                        // (The refund is only for the copies actually taken out; the
                        // confirmation stands either way — a series the by-name probe found
                        // gone is gone whether or not the first pass kept a copy of it here,
                        // and the engine removes it by the `gone` entry alone (#1270 review).)
                        apply_gone(old, &download.gone, room);
                        continue;
                    }
                    // (A confirmed removal the retry says nothing about stands: the retry ran
                    // out of room before that series, and its silence is no newer answer than
                    // the first read's gone. A series the retry read as an item — back as a
                    // series, or as a kind the merge hears of through its own removal — or
                    // confirmed gone again supersedes it (#1270 review).)
                    for confirmed in &old.gone {
                        // (The retry's answers count even where its room kept no copy: the
                        // series it read as an item and could not retain is no longer gone.)
                        if !fresh.contains(confirmed.as_str())
                            && !newer.iter().any(|found| found == confirmed)
                            && !download.gone.iter().any(|said| said == confirmed)
                        {
                            download.gone.push(confirmed.clone());
                        }
                    }
                    *old = download;
                }
                None => out.events.push(download),
            }
            // (What is left goes on; that this read stopped is its own.)
            *room = EventsRoom { full: false, ..again };
        }
        Ok(())
    }

    /// Read again the contacts of `kept` that `changed` names, each in its old copy's place.
    /// Answers whether all of them are now as the server has them, whether the room — not
    /// the server — is why they aren't, and which ids the server's own rows said it no longer
    /// has: a confirmed removal the caller takes out of its download, hole or no hole, while a
    /// refused one keeps its old copy and leaves the read incomplete (#1270 review, round 26).
    /// `said_gone` grows as the rows answer, like [`Self::read_contacts_whole_reporting`]: an
    /// id the server's own row said it no longer has stands as the re-read's word even when a
    /// later request stops or fails — a caller holding a book carries those removals across the
    /// error boundary instead of losing them with the answer (#1270 review round 30).
    pub(crate) async fn reread_contacts(
        &mut self,
        kept: &mut Vec<RemoteContact>,
        changed: &[(String, String)],
        room: &mut ContactsRoom,
        said_gone: &mut Vec<String>,
    ) -> Result<(bool, bool, Vec<String>), Asked> {
        if changed.is_empty() {
            return Ok((true, false, Vec::new()));
        }
        let named: std::collections::HashSet<&str> = changed.iter().map(|(id, _)| id.as_str()).collect();
        let old: std::collections::HashMap<String, usize> =
            kept.iter().filter(|c| named.contains(c.id.as_str())).map(|c| (c.id.clone(), kept_bytes(c))).collect();
        let mut places = room.places_of(&old);
        let (fresh, whole, out_of_room, hole, missing) = self
            .read_contacts_whole_reporting(
                changed,
                &mut places,
                false,
                false,
                false,
                usize::MAX,
                usize::MAX,
                said_gone,
                &mut Vec::new(),
                &mut Vec::new(),
                &mut 0u32,
            )
            .await?;
        let fitted = room.adopt(kept, &old, fresh, whole);
        Ok((whole && fitted, (out_of_room || !fitted) && !hole, missing))
    }

    /// One contacts folder: its contacts, whether the folder's whole list of them is here, the
    /// ids the listing named — what a later pass merges against, since a contact listed but never
    /// brought is still a contact the book has — and the ids a confirmation read found the server
    /// no longer has, named one by one for the merge even when the book stays not whole.
    /// `on_stop`: when a request stops this book mid-read, what the fetches already brought —
    /// contacts and the server's removal words — moves into it before the stop goes up, so the
    /// caller publishes the book as the incomplete read it is instead of losing the fetches
    /// with the answer (#1270 review round 34).
    async fn read_book(
        &mut self,
        folder: &FolderInfo,
        mailbox: Option<&str>,
        room: &mut ContactsRoom,
        held: Option<&[String]>,
        on_stop: &mut Option<(Vec<RemoteContact>, Vec<String>)>,
    ) -> Result<(Vec<RemoteContact>, bool, Vec<(String, String)>, Vec<String>), Asked> {
        if room.own_spent() {
            // (The own books have taken all their books may take: this one isn't listed either —
            // the requests would fetch contacts the run can't keep, and what the run holds
            // belongs to the picked public books (#1270 review).)
            return Ok((Vec::new(), false, Vec::new(), Vec::new()));
        }
        // A list says only which contacts the folder has; each is then read whole.
        let (ids, listed, pages) = self.list_book_paged(folder, mailbox).await?;
        if room.spent() {
            // (The run has read enough: the listed contacts are left, and the list is not whole.)
            return Ok((Vec::new(), false, ids, Vec::new()));
        }
        // (What the fetches kept and said, ride-along for a stop: the main read's copies, its
        // gone rows, and the confirmation's alike, move out here if a later request stops the
        // book (#1270 review round 34).)
        let mut stop_contacts: Vec<RemoteContact> = Vec::new();
        let mut stop_gone: Vec<String> = Vec::new();
        let main = self
            .read_contacts_whole_reporting(
                &ids,
                room,
                true,
                false,
                false,
                usize::MAX,
                usize::MAX,
                &mut stop_gone,
                &mut Vec::new(),
                &mut stop_contacts,
                &mut 0u32,
            )
            .await;
        let (mut contacts, whole, _capped, _hole, missing) = match main {
            Ok(read) => read,
            Err(Asked::Stop(stop)) => {
                *on_stop = Some((std::mem::take(&mut stop_contacts), std::mem::take(&mut stop_gone)));
                return Err(Asked::Stop(stop));
            }
            Err(other) => return Err(other),
        };
        let mut whole = listed && whole;
        // (A listing of several pages agrees with itself at the seams alone: a contact deleted
        // while it was walked lets a later page start one entry early without breaking a seam,
        // and one moved in before an entry the walk hasn't reached is named by no page at all.
        // The contacts the mailbox is said to hold and this listing leaves out are asked for by
        // id before the book may speak of what is gone — the same question the continuation asks
        // of its second listing; a caller that doesn't say what the mailbox holds gets no
        // deletion authority from a listing of several pages (#1270 review).)
        let mut gone: Vec<String> = Vec::new();
        // (Rows this book's own answers said "no such contact" are named gone however whole
        // the rest of the read came out — the server's word about these ids (#1270 review
        // round 21).)
        gone.extend(missing);
        // (Confirmation of the held ids the listing leaves out asks each by its own id, and a
        // one-item answer is that id's own word: the walk may run short - most often on the
        // raw-id budget, which withholds what the pages could say about their steadiness while
        // bringing every row they hold, and the next refresh hits the same cutoff - and the
        // single "not found"s still carry the deletions forward. The confirmations ask however
        // the walk came out; their word lowers what the walk claimed and never lifts a read the
        // room cut or a walk with a hole in it up to whole (#1270 review round 33).)
        if pages > 1 {
            let settled = match held {
                None => false,
                Some(held) => {
                    let named: std::collections::HashSet<&str> = ids.iter().map(|(id, _)| id.as_str()).collect();
                    let candidates: Vec<(String, String)> =
                        held.iter().filter(|id| !named.contains(id.as_str())).map(|id| (id.clone(), String::new())).collect();
                    if candidates.is_empty() {
                        true
                    } else {
                        // (More candidates than one run confirms: the first `MAX_GONE_CONFIRMED`
                        // are asked about, and the ones the server is sure not to have are named
                        // gone one by one — the merge removes exactly those. The rest of the
                        // candidates stay unverified, so the book isn't whole and says nothing
                        // else; the next refresh finds fewer of them (#1270 review round 20).)
                        let asked: Vec<(String, String)> = candidates.iter().take(MAX_GONE_CONFIRMED).cloned().collect();
                        let left_over = candidates.len() > asked.len();
                        match self
                            .read_contacts_whole_reporting(
                                &asked,
                                room,
                                true,
                                true,
                                false,
                                usize::MAX,
                                usize::MAX,
                                &mut stop_gone,
                                &mut Vec::new(),
                                &mut stop_contacts,
                                &mut 0u32,
                            )
                            .await
                        {
                            Ok((found, found_whole, _capped, _hole, missing)) => {
                                gone.extend(missing);
                                if found_whole && !left_over {
                                    contacts.extend(found);
                                    true
                                } else {
                                    if found_whole {
                                        let stood: std::collections::HashSet<&str> = found.iter().map(|c| c.id.as_str()).collect();
                                        let left: Vec<String> = asked
                                            .iter()
                                            .filter(|(id, _)| !stood.contains(id.as_str()) && !gone.iter().any(|named| named == id))
                                            .map(|(id, _)| id.clone())
                                            .collect();
                                        gone.extend(left);
                                    }
                                    // (What this read brought is handed back unread: the book
                                    // isn't whole on its strength either way.)
                                    for c in &found {
                                        room.free(c);
                                    }
                                    false
                                }
                            }
                            Err(Asked::Stop(stop)) => {
                                // (The stop takes nothing of this book with it: what the main
                                // read kept and every removal word its rows and the
                                // confirmation's decoded rows already said ride along, and the
                                // caller publishes them as the incomplete read they are — no
                                // request goes out after the stop (#1270 review round 34).)
                                for id in std::mem::take(&mut stop_gone) {
                                    if !gone.iter().any(|said| said == &id) {
                                        gone.push(id);
                                    }
                                }
                                // (The main read's copies ride with the confirmation's partial
                                // ones: the listing was walked and its contacts read before the
                                // by-id question was refused, and the stop must not lose them.)
                                let mut carried = std::mem::take(&mut contacts);
                                carried.extend(std::mem::take(&mut stop_contacts));
                                *on_stop = Some((carried, gone));
                                return Err(Asked::Stop(stop));
                            }
                            Err(_) => false,
                        }
                    }
                }
            };
            whole &= settled;
        }
        Ok((contacts, whole, ids, gone))
    }

    /// Which contacts one folder has, in its listing order, and whether the list is whole.
    #[cfg(test)]
    pub(crate) async fn list_book(&mut self, folder: &FolderInfo, mailbox: Option<&str>) -> Result<(Vec<(String, String)>, bool), Asked> {
        let (ids, listed, _pages) = self.list_book_paged(folder, mailbox).await?;
        Ok((ids, listed))
    }

    /// Which contacts one folder has, in its listing order, whether the list is whole, and in how
    /// many pages the listing was walked: a listing of one page can't have shifted between two
    /// requests, one of several only agrees with itself at the page seams (#1270 review).
    pub(crate) async fn list_book_paged(
        &mut self,
        folder: &FolderInfo,
        mailbox: Option<&str>,
    ) -> Result<(Vec<(String, String)>, bool, usize), Asked> {
        let mut pages = 0usize;
        let mut ids: Vec<(String, String)> = Vec::new();
        // (Where each listed id sits in `ids`: a listing that shifted between pages can name a
        // contact again from further back than the expected repeat at the page end. One entry
        // per id, and the newer version's key stands - a second entry would read the contact
        // twice and spend a second place of the run's room on it, where another contact could
        // still have fit, and repeats must not fill the listing cap either (#1365 review).)
        let mut at: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        let mut offset = 0u32;
        let mut capped = false;
        let mut listed = false;
        // (The entry a page ended with: each later page is asked for one entry back from where
        // the page before ended, so it must lead with exactly that entry. Leading with another
        // one — or with none — means the listing shifted between the two requests: a contact
        // deleted while the book was read lets its successor move up, and whoever moved up is
        // stepped over by the plain step ahead. A list walked over such a shift is not whole:
        // it could say a live contact the merge still holds is gone (#1365 review, the page
        // boundary check the public reader makes since #1270).)
        let mut back_to = Option::<String>::None;
        // (Whether the page before ended with an item nobody could name while the step back
        // overlapped it: the page after it can't be checked against anything (#1365 review).)
        let mut blind = false;
        // (Every row id the pages named, distribution lists included: its reappearance away from
        // the step back shows the listing moved even though a distribution list stands in no
        // contact list the walk keeps (#1270 review round 28).)
        let mut raw_named: std::collections::HashSet<String> = std::collections::HashSet::new();
        // (What is left of the raw rows' byte budget: past it the repeat check keeps no row and
        // the book stays incomplete ([`MAX_RAW_LISTING_BYTES`], #1270 review round 32).)
        let mut raw_left = MAX_RAW_LISTING_BYTES;
        // (The total the first page with a readable one reported: a later page that reports no
        // count, or one that differs, can't make the count the walk checks the end against
        // unreadable or different — the first page's word stands, and a clash says the listing
        // itself moved (#1270 review round 28).)
        let mut reported = Option::<u32>::None;
        let mut totals_clash = false;
        for _ in 0..MAX_PAGES {
            let find = directory::FindContacts::new(folder.id.as_str(), offset, directory::MAX_PAGE);
            let find = match mailbox {
                Some(address) => find.in_mailbox(address),
                None => find,
            };
            let page = self.ask(&find.element(), &|reply| find.answer(reply)).await?;
            pages = pages.saturating_add(1);
            // (A contact the server listed that couldn't be read: the list isn't whole.)
            capped |= page.ids.len() < page.contacts;
            // (A total the server said but that isn't a count, on any page: a later page's good
            // count doesn't make the listing whole again (#1270 review).)
            capped |= page.total_invalid;
            // (A page that carried neither an `Items` container nor a count lists nothing and
            // counts nothing: not the server's word that the book is empty, and no absence may
            // follow from its silence — told on every page, not only the last one: a middle page
            // that split its payload into two containers says so just as surely, and the parser
            // only marks the page it saw it on (#1270 review round 32, on every page
            // round 34).)
            capped |= page.payload_missing;
            // (The count the first page that said one reported is the one the end is held to:
            // a final page that says no total must not erase it, and two pages that say
            // different totals about one listing contradict each other as much as a page that
            // moved mid-walk does (#1270 review round 28).)
            if let Some(total) = page.total {
                match reported {
                    None => reported = Some(total),
                    Some(first) if first != total => totals_clash = true,
                    _ => {}
                }
            }
            // (Against the raw first and last of each page: a distribution list ends one now and
            // then, and the step back re-lists it — the page after leads with it, not with a
            // contact, and only the raw ids tell a steady listing from a shifted one.)
            capped |= blind;
            capped |= back_to.as_ref().is_some_and(|last| page.first_listed.as_deref().is_none_or(|first| first != last));
            // (The id the page before ended with, kept for the row-by-row check below — `back_to`
            // goes on to carry this page's end for the next seam.)
            let seam = back_to.take();
            back_to = page.last_listed.clone();
            // (As the public walk: a repeat of any listed row away from the step back says the
            // listing moved — distribution lists included, since only the raw rows show their
            // return (#1270 review round 28).)
            for (row, raw) in page.raw.iter().enumerate() {
                let step_back = row == 0 && seam.as_deref() == Some(raw.as_str()) && page.first_listed.as_deref() == Some(raw.as_str());
                if raw_named.contains(raw) {
                    // (A row the walk already holds costs no byte of the budget — the seam's
                    // expected repeat least of all; only a repeat deeper in the page says the
                    // listing moved (#1270 review round 33).)
                    if !step_back {
                        capped = true;
                    }
                    continue;
                }
                if raw.len() > raw_left {
                    // (The budget is spent: the row is read and the pages go on, but what the
                    // raw rows could say about the listing's steadiness is withheld (#1270
                    // review round 32).)
                    capped = true;
                    continue;
                }
                raw_named.insert(raw.clone());
                raw_left = raw_left.saturating_sub(raw.len());
            }
            for (row, contact) in page.ids.into_iter().enumerate() {
                // (An id the walk already holds: the only repeat that isn't a shift is the entry
                // the step back asked for again — the page's first, under the very id the page
                // before ended with. A repeat further inside the page says the listing moved
                // between the requests and somebody moved up, exactly the one the plain step
                // ahead steps over — the public reader's rule; the newer version's key stands,
                // and the id counts toward the cap once (#1270, #1365 reviews).)
                if let Some(&place) = at.get(&contact.0) {
                    if !(row == 0 && seam.as_deref() == Some(contact.0.as_str())) {
                        capped = true;
                    }
                    if let Some(prior) = ids.get_mut(place) {
                        prior.1.clone_from(&contact.1);
                    }
                    continue;
                }
                if ids.len() < mailcraft_model::remote::MAX_CONTACTS {
                    at.insert(contact.0.clone(), ids.len());
                    ids.push(contact);
                } else {
                    // (More contacts than are read: the list is not whole.)
                    capped = true;
                }
            }
            // (By what the server listed, read or not: a contact that can't be read is neither
            // asked for twice nor the end of the listing.)
            if page.last || page.listed == 0 {
                // (A walk whose pages promised entries past where it ended has entries no page
                // brought, and a count under what the walk holds contradicts it the other way:
                // entries were taken out of a listing that in fact brought more, so somebody
                // moved — either way the listing says nothing of what the book holds. Held to
                // the count the pages reported, not the last page's own words: a terminal page
                // that says no total must not erase the one an earlier page gave (#1270 review,
                // round 28).)
                capped |= page.total_invalid
                    || totals_clash
                    || reported.is_some_and(|total| {
                        total > offset.saturating_add(u32::try_from(page.listed).unwrap_or(u32::MAX))
                            || total < u32::try_from(ids.len()).unwrap_or(u32::MAX)
                    });
                listed = page.last && !capped;
                break;
            }
            // (One entry back, so the next page leads with this one's last and a shift shows.
            // A page of a single entry can't step one back without standing still — it steps
            // whole, and there is nothing to check on the page after it.)
            let step = if page.listed <= 1 { page.listed } else { page.listed.saturating_sub(1) };
            if page.listed <= 1 {
                // (A page of a single entry steps whole: the page after it starts after that
                // entry with nothing to check it against — if the server deleted the entry
                // between the two requests, its neighbour moves up and the step ahead goes
                // over it. That boundary is unverified and the list isn't whole (#1270 review).)
                back_to = None;
                blind = true;
            } else {
                blind = page.last_listed.is_none();
            }
            offset = offset.saturating_add(u32::try_from(step).unwrap_or(u32::MAX));
        }
        Ok((ids, listed, pages))
    }

    /// The account's own books the first pass left short, after the picked public books had
    /// their turn: each is listed again and its unread contacts read — what the first pass
    /// brought is skipped by the server's id, never by its place in the listing, so a contact
    /// the first pass failed to read is asked for again and a shifted listing costs a contact
    /// room or a duplicate answer, never a wrong removal. The book is only called whole when
    /// the second listing still holds every contact the first pass brought (#1270 review).
    /// Bounded by what the run still holds.
    async fn read_own_continuation(
        &mut self,
        request: &mailcraft_model::sync::EwsDirectoryRequest,
        mailbox: Option<&str>,
        out: &mut mailcraft_model::sync::EwsDirectoryResult,
        room: &mut ContactsRoom,
        short: &[String],
        first_main: Option<&str>,
        first_listed: &std::collections::HashMap<String, Option<Vec<(String, String)>>>,
    ) -> Result<(), Asked> {
        let listed_folders = self.folders_of(DistinguishedFolder::Contacts, directory::CONTACTS_CLASS, mailbox).await;
        let (default, folders, listed) = match listed_folders {
            Ok(got) => got,
            Err(asked) => {
                // (A listing that failed says nothing about the books the first inventory
                // missed: its removal authority goes with the failure, as it does for a listing
                // cut short. What the first pass brought stands; only nothing may be taken for
                // gone (#1365 review).)
                out.contact_listed.clear();
                return Err(asked);
            }
        };
        let whole_books = listed && folders.len() <= mailcraft_model::contact_sync::MAX_CONTACT_FOLDERS;
        // (A book this newer list names is on the server, whatever the first one said: only one
        // that neither names is gone (#1365 review).)
        if let Some(own) = out.contact_listed.iter_mut().find(|p| p.owner == mailcraft_model::contact_sync::FolderOwner::Own) {
            for folder in &folders {
                let main = default.as_ref().is_some_and(|default| default.id == folder.id);
                let id = if main { String::new() } else { folder.id.as_str().to_owned() };
                if !own.books.contains(&id) {
                    own.books.push(id);
                }
            }
        }
        // (A removal authority needs a whole list on both halves: this one cut short, a cached
        // book the first inventory missed and this one never reached would look gone while it
        // stands. Its contacts are still read below; only the removal waits for a whole
        // inventory (#1365 review).)
        if !whole_books {
            out.contact_listed.clear();
        }
        // (The two together can name more books than a result may: then nothing is said of what
        // is gone, rather than the whole result being refused or a cut list removing books.)
        out.contact_listed.retain(|p| p.books.len() <= mailcraft_model::contact_sync::MAX_CONTACT_FOLDERS);
        // (Contacts this run made: the request's snapshot of what the mailbox holds predates
        // them, so the confirmation offers them like the held ids it does carry (#1270 review
        // round 26).)
        let created = created_contacts(out);
        for folder in folders.iter().take(mailcraft_model::contact_sync::MAX_CONTACT_FOLDERS) {
            let main = default.as_ref().is_some_and(|default| default.id == folder.id);
            let book_id = if main { String::new() } else { folder.id.as_str().to_owned() };
            if !short.contains(&book_id) {
                continue;
            }
            // (The main book stands for whichever folder the account's first lookup found under
            // the Contacts name. A second lookup resolving that name to a different folder reads
            // a different folder: its contacts must not be appended to the first book's
            // download, which would mix two physical folders into one local book (#1365
            // review).)
            if main && first_main != Some(folder.id.as_str()) {
                continue;
            }
            if room.spent() {
                break;
            }
            let (ids, list_whole, pages) = match self.list_book_paged(folder, mailbox).await {
                Ok(answer) => answer,
                Err(Asked::Stop(stop)) => return Err(Asked::Stop(stop)),
                // (One book that can't be read again keeps what the first pass brought of it.)
                Err(_) => continue,
            };
            let Some(download) = out.contacts.iter_mut().find(|d| {
                d.account == request.account
                    && d.folder.as_ref().is_some_and(|f| f.owner == mailcraft_model::contact_sync::FolderOwner::Own && f.id == book_id)
            }) else {
                continue;
            };
            let have: std::collections::HashMap<String, String> = download.contacts.iter().map(|c| (c.id.clone(), c.change_key.clone())).collect();
            // (First those not here yet, then those not known to be in the version held.)
            let rest: Vec<(String, String)> = ids.iter().filter(|(id, _)| !have.contains_key(id)).cloned().collect();
            let changed: Vec<(String, String)> =
                ids.iter().filter(|(id, key)| have.get(id).is_some_and(|held| key.is_empty() || held != key)).cloned().collect();
            let listed_ids: std::collections::HashSet<&str> = ids.iter().map(|(id, _)| id.as_str()).collect();
            // (A contact the first pass brought that the second listing no longer names: the
            // download may carry it, but can't claim to be the book whole. A contact the first
            // pass listed but never brought needs the same check just as much — its first
            // listing is the only record the book held it, and a download that claimed to be
            // whole would have the engine remove a cached copy the shifted second listing
            // stepped over (#1270 review).)
            // (A listing of several pages agrees with itself at the seams alone, whether or not
            // the first pass left a listing to hold it to: a contact that neither pass saw —
            // temporarily outside the book at the first, moved into it between two pages of the
            // second — stays unasked while every id of the first listing is found again, and a
            // complete download would have the merge remove its cached copy. Such a listing's
            // contacts stand, and nothing is taken for gone on its strength; a listing of one page
            // can't have shifted between requests (#1270 review).)
            let first_still_listed = pages <= 1
                // (A contact this run made is held by the mailbox from that answer on, though the
                // first listing predates it: a listing that steps over it is held to as little
                // as one that steps over a first-listed contact — the confirmation below asks
                // about it too (#1270 review round 26).)
                && created.iter().all(|(made_book, id)| made_book != &book_id || listed_ids.contains(id.as_str()))
                && match first_listed.get(&book_id) {
                    Some(Some(before)) => before.iter().all(|(id, _)| listed_ids.contains(id.as_str())),
                    // (The first pass walked this book's listing but the run couldn't retain it:
                    // a download the continuation can't check against that listing isn't whole.)
                    Some(None) => false,
                    // (A book the first pass never listed has no earlier listing to hold this one
                    // to: a listing of one page can't have shifted, but one of several agrees with
                    // itself at the seams alone — a contact stepped over by a shift between the
                    // requests stays unasked, and a complete download would have the merge remove
                    // its cached copy. Such a listing's contacts stand, and nothing is taken for
                    // gone on its strength (#1270 review).)
                    None => have.keys().all(|id| listed_ids.contains(id.as_str())),
                };
            // (The fetch's own confirmations, kept apart from the answer: a later request that
            // stops the continuation takes the answer with it, but the rows already answered are
            // the server's word — the book loses exactly those copies and the stop still goes
            // up, as the public re-read does (#1270 review round 32).)
            let mut brought_gone: Vec<String> = Vec::new();
            // (Ids this fetch's rows brought as contacts, kept apart from the copies: what the
            // byte budget refused still says the server has it, and that word cancels an
            // older "no longer there" for the same id (#1270 review round 33).)
            let mut brought_stood: Vec<String> = Vec::new();
            // (What this fetch kept before a later request stopped it: the first pass carries
            // its fetches across the stop into the book, and the continuation must not lose
            // the newly fetched ones either - the engine applies this download as the book
            // stands (#1270 review round 35).)
            let mut stop_contacts: Vec<RemoteContact> = Vec::new();
            let (contacts, whole, _capped, _hole, missing) = match self
                .read_contacts_whole_reporting(
                    &rest,
                    room,
                    true,
                    false,
                    false,
                    usize::MAX,
                    usize::MAX,
                    &mut brought_gone,
                    &mut brought_stood,
                    &mut stop_contacts,
                    &mut 0u32,
                )
                .await
            {
                Ok(answer) => answer,
                Err(Asked::Stop(stop)) => {
                    cancel_confirmed_stood(download, &brought_stood);
                    take_confirmed_gone(download, &brought_gone, room);
                    download.contacts.extend(std::mem::take(&mut stop_contacts));
                    return Err(Asked::Stop(stop));
                }
                Err(_) => {
                    cancel_confirmed_stood(download, &brought_stood);
                    take_confirmed_gone(download, &brought_gone, room);
                    continue;
                }
            };
            cancel_confirmed_stood(download, &brought_stood);
            download.contacts.extend(contacts);
            // (The listing named these ids and the server's own row said it no longer has them:
            // the merge removes exactly those, whether or not the rest of this book reads whole
            // (#1270 review round 21).)
            for id in missing {
                if !download.gone.contains(&id) {
                    download.gone.push(id);
                }
            }
            let mut reread_gone: Vec<String> = Vec::new();
            let mut whole = match self.reread_contacts(&mut download.contacts, &changed, room, &mut reread_gone).await {
                // (The own books have no round to wait for: whether the room or the server cut
                // the re-read changes nothing here.)
                Ok((again, _cut, missing)) => {
                    // (A changed contact the server's own row said it no longer has leaves the
                    // download with its removal word however the rest of the re-read came out:
                    // the stale copy stands for nothing, its place is free again, and the merge
                    // removes exactly this id — while a refused one keeps its copy and the
                    // book stays not whole (#1270 review round 26).)
                    for id in missing {
                        download.contacts.retain(|c| {
                            let stays = c.id != id;
                            if !stays {
                                room.free(c);
                            }
                            stays
                        });
                        if !download.gone.contains(&id) {
                            download.gone.push(id);
                        }
                    }
                    whole && again
                }
                // (The confirmations the rows already gave cross the stop and the plain failure
                // too, as the public re-read carries them: a stopped continuation that kept
                // them in a buffer nobody reads left the engine applying an incomplete download
                // with the stale copy in it (#1270 review round 32).)
                Err(Asked::Stop(stop)) => {
                    take_confirmed_gone(download, &reread_gone, room);
                    return Err(Asked::Stop(stop));
                }
                Err(_) => {
                    take_confirmed_gone(download, &reread_gone, room);
                    false
                }
            };
            // (A listing of several pages agrees with itself at the seams alone: every contact
            // the book was seen or known to hold and this listing leaves out is asked for by its
            // id before the download may speak of what is gone — the first listing's omissions,
            // the copies standing in the download, and what the mailbox is said to hold: the
            // engine sends those, for a contact both listings stepped over answers to nothing
            // but the mailbox's own record of having it. The server having none of a candidate
            // confirms the merge's removal, and the run's copy of every candidate gives its
            // place back while the answers stand in it; more candidates than the run confirms,
            // answers that can't all be read, a first listing whose survivors fell out of order
            // or that the run couldn't retain, and a caller that doesn't say what the mailbox
            // holds all keep the download not whole (#1270 review).)
            // (A listing of one page can't have shifted between its own requests — but it can
            // still leave out a contact the first listing named or the mailbox holds, and the
            // same bounded confirmation asks about those; what it can't confirm keeps the
            // download not whole (#1270 review round 19).)
            if !first_still_listed && list_whole && whole {
                let mut offered: std::collections::HashSet<String> = std::collections::HashSet::new();
                let mut candidates: Vec<(String, String)> = Vec::new();
                let mut offer = |id: &str, key: &str| {
                    if !listed_ids.contains(id) && offered.insert(id.to_owned()) {
                        candidates.push((id.to_owned(), key.to_owned()));
                    }
                };
                let mut told_apart = true;
                match first_listed.get(&book_id) {
                    Some(Some(before)) => {
                        // (What survived between the two listings keeps its place: the first
                        // listing's ids, where this one names them too, it must name in the same
                        // order. A listing that reads otherwise has moved between the requests,
                        // and a contact one of its shifts stepped over is none of the candidates
                        // below — the seams alone say nothing of what the book holds (#1270
                        // review).)
                        let mut in_order = ids.iter().map(|(id, _)| id);
                        told_apart = before.iter().filter(|(id, _)| listed_ids.contains(id.as_str())).all(|(id, _)| in_order.any(|seen| seen == id));
                        for (id, key) in before.iter().filter(|(id, _)| !listed_ids.contains(id.as_str())) {
                            offer(id, key);
                        }
                    }
                    // (The first pass walked this book's listing but the run couldn't retain it:
                    // nothing holds the second listing to the first.)
                    Some(None) => told_apart = false,
                    None => {}
                }
                for c in download.contacts.iter() {
                    offer(&c.id, &c.change_key);
                }
                match &request.contact_held {
                    Some(books) => {
                        let held = books.iter().find(|b| b.book == book_id && !b.public).map(|b| b.ids.as_slice()).unwrap_or_default();
                        for id in held {
                            offer(id, "");
                        }
                        // (A contact this run made is held by the mailbox now, though the
                        // request was written before it existed: a second listing that steps
                        // over it answers to the same confirmation as a held one — the merge
                        // would else drop the contact the run itself just made (#1270 review
                        // round 26).)
                        for (made_book, id) in &created {
                            if made_book == &book_id {
                                offer(id, "");
                            }
                        }
                    }
                    // (The caller doesn't say what the mailbox holds: a contact both listings
                    // stepped over can't be ruled out, and nothing of this book goes.)
                    None => told_apart = false,
                }
                if told_apart {
                    told_apart = if candidates.is_empty() {
                        true
                    } else {
                        // (More candidates than one run confirms: the first `MAX_GONE_CONFIRMED`
                        // are asked about, and the ones the server is sure not to have are named
                        // gone one by one — the merge removes exactly those while the rest of the
                        // candidates wait unverified, and the next refresh finds fewer of them
                        // (#1270 review round 20). A later request that stops this read carries
                        // the answers it already gave into the book before the stop goes up
                        // (#1270 review round 32).)
                        let asked: Vec<(String, String)> = candidates.iter().take(MAX_GONE_CONFIRMED).cloned().collect();
                        let left_over = candidates.len() > asked.len();
                        let mut confirm_gone: Vec<String> = Vec::new();
                        // (What the confirmation found standing: an incomplete download keeps the
                        // older listing's "gone" words, and a candidate the server just answered
                        // with its body cancels its own stale gone entry — a copy that refused to
                        // fit says the contact stands just as surely as one that came in
                        // (#1270 review round 34).)
                        let mut confirm_stood: Vec<String> = Vec::new();
                        // (What the confirmation kept before a later request stopped it: a
                        // candidate's newer copy rides into the book in place of the older one,
                        // whose room comes back - the read spent its place, the stop must not
                        // lose the fetch (#1270 review round 35).)
                        let mut confirm_partial: Vec<RemoteContact> = Vec::new();
                        match self
                            .read_contacts_whole_reporting(
                                &asked,
                                room,
                                true,
                                true,
                                false,
                                usize::MAX,
                                usize::MAX,
                                &mut confirm_gone,
                                &mut confirm_stood,
                                &mut confirm_partial,
                                &mut 0u32,
                            )
                            .await
                        {
                            Ok((found, found_whole, _capped, _hole, missing)) => {
                                cancel_confirmed_stood(download, &confirm_stood);
                                // (A candidate the server answered "not there" to is its own
                                // word even when a later batch left a hole: named gone, and the
                                // book's copy of it leaves with its room — the merge would else
                                // let the run's own copy stand in for its removal (#1270 review
                                // round 21).)
                                if !missing.is_empty() {
                                    download.contacts.retain(|c| {
                                        let stays = !missing.iter().any(|m| m == &c.id);
                                        if !stays {
                                            room.free(c);
                                        }
                                        stays
                                    });
                                    for id in &missing {
                                        if !download.gone.iter().any(|g| g == id) {
                                            download.gone.push(id.clone());
                                        }
                                    }
                                }
                                if found_whole && left_over {
                                    let stood: std::collections::HashSet<&str> = found.iter().map(|c| c.id.as_str()).collect();
                                    let named: Vec<String> = asked
                                        .iter()
                                        .filter(|(id, _)| !stood.contains(id.as_str()) && !download.gone.iter().any(|said| said == id))
                                        .map(|(id, _)| id.clone())
                                        .collect();
                                    download.gone.extend(named);
                                    // (What this read brought is handed back unread: the book
                                    // isn't whole on its strength — the unasked candidates wait.)
                                    for c in &found {
                                        room.free(c);
                                    }
                                    false
                                } else if found_whole {
                                    // (The server has none of the candidates its answers didn't
                                    // bring: the merge may say so. The run's copies of every
                                    // candidate go — the read-in ones in their place — with the
                                    // room of the copies that stood here back where it came from
                                    // (#1270 review).)
                                    let asked: std::collections::HashSet<&str> = candidates.iter().map(|(id, _)| id.as_str()).collect();
                                    let stood = std::mem::take(&mut download.contacts);
                                    let mut kept = Vec::with_capacity(stood.len());
                                    for c in stood {
                                        if asked.contains(c.id.as_str()) {
                                            room.free(&c);
                                        } else {
                                            kept.push(c);
                                        }
                                    }
                                    download.contacts = kept;
                                    download.contacts.extend(found);
                                    true
                                } else {
                                    // (The answers don't account for every candidate: every copy
                                    // stands as it was, and what this read brought is handed
                                    // back unread.)
                                    for c in &found {
                                        room.free(c);
                                    }
                                    false
                                }
                            }
                            Err(Asked::Stop(stop)) => {
                                cancel_confirmed_stood(download, &confirm_stood);
                                take_confirmed_gone(download, &confirm_gone, room);
                                for c in std::mem::take(&mut confirm_partial) {
                                    download.contacts.retain(|old| {
                                        let stays = old.id != c.id;
                                        if !stays {
                                            room.free(old);
                                        }
                                        stays
                                    });
                                    download.contacts.push(c);
                                }
                                return Err(Asked::Stop(stop));
                            }
                            Err(_) => {
                                cancel_confirmed_stood(download, &confirm_stood);
                                take_confirmed_gone(download, &confirm_gone, room);
                                false
                            }
                        }
                    };
                }
                whole &= told_apart;
            }
            // (The book's whole-list authority stands on its own verification: its second item
            // list, the room's answers, and the confirmation of everything the listing left out.
            // Whether the run's inventory of books is whole is a different question and speaks
            // through `contact_listed` alone: a denied Deleted Items lookup says nothing about
            // this book's contacts, and a book read to its end with every omission confirmed
            // must not be held incomplete by it (#1270 review round 19).)
            download.complete = list_whole && whole;
        }
        Ok(())
    }

    /// Whether the one-at-a-time allowance a read of contacts would spend still has a unit:
    /// the allowance held apart for confirming omissions for a confirmation read, the run-wide
    /// one otherwise ([`crate::run::CONFIRM_ONE_AT_A_TIME`]; #1270 review round 28).
    fn single_budget_left(&self, confirm: bool) -> bool {
        (if confirm { self.confirm_at_a_time } else { self.one_at_a_time }) > 0
    }

    /// The contacts `ids` names, read whole, [`directory::GET_BATCH`] to a request and at most
    /// [`MAX_CONTACT_BATCHES`] requests; and whether every one was. One the server says it no
    /// longer has is simply not in the list, which is whole without it. One whose answer can't be
    /// read leaves the list not whole — never the end of the run.
    /// The third answer says the read stopped at the room or the book's share: the rest of the
    /// ids wasn't read (`out_of_room`). The fourth says the server or the reader left a hole a
    /// later pass couldn't close (`hole`): the list isn't whole, and reading it again this run
    /// wouldn't change that (#1270 review).
    /// The fifth answer names every id the server's own row said it no longer has: one contact's
    /// "not found" stands on its own even when a later batch left a hole, and the caller can
    /// name those gone while the book as a whole stays not whole (#1270 review round 21).
    /// `confirm`: every id is one asked about as possibly gone — a confirmed Gone costs no room,
    /// so these are asked for even when the run's room is spent, and the book's deletions don't
    /// wait for a slot the live contacts already took. A live answer that can't be kept still
    /// leaves the list not whole, never an authorized removal (#1270 review round 19).
    /// With three more ways the answers leave: every id a row said
    /// the server no longer has goes into `said_gone` as it is read — a stop of a later fetch
    /// takes the fifth answer with it, and a caller that carries partial results into the merge
    /// must keep the server's word about these ids apart from the answer (#1270 review
    /// round 27). And every id whose row came back as a contact goes into `stood`, whether or
    /// not a copy of it fit: the server has this one now, and a caller carrying an older "no
    /// longer there" for the same id hears that through a capacity stop too (#1270 review
    /// round 33). `ask_only`: presence and absence are all the caller is after — a contact that
    /// comes back is reported as standing but never kept and never charged against the room, so
    /// one oversized copy can neither cut a confirmation short nor spend room the run can't
    /// hold (#1270 review round 34). `partial`: when a request stops the read, what was kept up
    /// to there moves into it before the stop goes up — a caller carrying a book across the
    /// error boundary publishes its fetches as an incomplete read instead of losing them with
    /// the answer (#1270 review round 34). `walked`: how many of the `ids` the read walked
    /// through from the front — every id whose answer came, by batch row or by a lookup of its
    /// own, counts, and the first id that was never asked stops the count. It is the distance
    /// a confirmation window's head may move: over positions the server answered or a request
    /// of their own was made for, never over ones the allowance couldn't afford — discarded
    /// allowance is budgeting, not progress (#1270 review round 39).
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn read_contacts_whole_reporting(
        &mut self,
        ids: &[(String, String)],
        room: &mut ContactsRoom,
        own: bool,
        confirm: bool,
        ask_only: bool,
        cap_contacts: usize,
        cap_bytes: usize,
        said_gone: &mut Vec<String>,
        stood: &mut Vec<String>,
        partial: &mut Vec<RemoteContact>,
        walked: &mut u32,
    ) -> Result<(Vec<RemoteContact>, bool, bool, bool, Vec<String>), Asked> {
        // (The positions of `ids` this read got an answer for, and the front of the standing
        // prefix: the walk counts through it at the end — and at a stop, whose caller carries
        // the confirmations it already has (#1270 review round 39).)
        let mut answered_at: std::collections::HashSet<usize> = std::collections::HashSet::new();
        let mut position: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        for (at, (id, _)) in ids.iter().enumerate() {
            position.entry(id.as_str()).or_insert(at);
        }
        // (The server saying it has this one — whoever gets to keep a copy.)
        let mut report_stood = |id: &str| {
            if !stood.iter().any(|named| named == id) {
                stood.push(id.to_owned());
            }
        };
        let mut out = Vec::new();
        let mut whole = true;
        // (The run holds as many contacts as one run may: what is left of the folder is not
        // read and the list is not whole. A public book stops at its share of the room, so a
        // large pick leaves the later ones room of their own (#1270 review).)
        let mut out_of_room = false;
        // (An id nobody's answer can bring, or one the run's one-at-a-time budget left unread:
        // a later pass within the run wouldn't close that (#1270 review).)
        let mut hole = false;
        // (What the server's own rows said is no longer there — see the fifth answer.)
        let mut missing: Vec<String> = Vec::new();
        let (mut taken, mut taken_bytes) = (0usize, 0usize);
        // (Room for a share's next contact means room for the smallest one it could be, as the
        // run's room counts it: a share with a byte or two left can't hold any contact, and
        // asking for one spends a request - and a fallback unit - nothing of this run could
        // keep (#1270 review).)
        let smallest = kept_bytes(&RemoteContact::default());
        let fits = |taken: usize, taken_bytes: usize| taken < cap_contacts && taken_bytes.saturating_add(smallest) <= cap_bytes;
        // (A contact bigger than the book's remaining share doesn't fit either — the run-wide
        // room alone would let one cross its book's share by its whole size (#1270 review).)
        let fits_one = |taken: usize, taken_bytes: usize, contact: &RemoteContact| {
            fits(taken, taken_bytes) && kept_bytes(contact) <= cap_bytes.saturating_sub(taken_bytes)
        };
        let mut batches = ids.chunks(directory::GET_BATCH);
        'batches: for (batch_no, batch) in batches.by_ref().enumerate().take(MAX_CONTACT_BATCHES) {
            // (Where this batch's rows sit in the window, for the walked prefix below.)
            let base = batch_no.saturating_mul(directory::GET_BATCH);
            if (out_of_room && !confirm) || (!confirm && (room.spent() || (own && room.own_spent()) || !fits(taken, taken_bytes))) {
                // (Capacity is why this batch isn't asked for - the same reason a refusal
                // inside a batch says so. A read whose last requested batch filled the room
                // exactly never reaches here, and stays whole (#1365 review). A confirmation
                // read goes on asking even after a live copy stopped being keepable: its gone
                // answers need no slot, and it stops retaining without stopping the asking
                // (#1270 review rounds 19 and 35).)
                out_of_room |= !confirm && (room.spent() || (own && room.own_spent()) || !fits(taken, taken_bytes));
                whole = false;
                break;
            }
            let get = directory::GetContactItems::new(batch);
            if get.ids().len() != batch.len() {
                // (An id the reader won't ask for: nobody's answer can bring it.)
                hole = true;
                whole = false;
            }
            if get.ids().is_empty() {
                continue;
            }
            match self.ask(&get.element(), &|reply| get.answer(reply).map(|items| (items, get.carries_extra(reply)))).await {
                Ok((items, extra)) => {
                    if extra {
                        // (The answer carried a contact nobody asked for: the retries below can
                        // settle every asked id on their own, and the stranger's word — maybe
                        // the very contact the listing left out while it stands on the server —
                        // is lost in them. The book stays not whole, so absence takes nothing
                        // away until a listing settles the inventory (#1270 review round 32).)
                        whole = false;
                    }
                    // (The server has every contact this decoded batch brought — even one whose
                    // copy never gets asked: a refusal of X must not swallow the word that a
                    // living A stands behind X in the same answer. Stood rows are all recorded
                    // before any copy is kept, and keeping asks for nothing after a capacity
                    // stop (#1270 review round 34).)
                    for item in items.iter() {
                        if let directory::GotContact::Item(contact) = item {
                            report_stood(&contact.id);
                        }
                    }
                    // (An answer of several ids can't say whose row an error was: the failed
                    // rows of a multi-id batch are asked again one at a time, where a "not
                    // found" can't stand in for another contact's; a single-id batch answers
                    // its one contact on its own already (#1270 review round 21).)
                    let mut unread: Vec<String> = Vec::new();
                    for (row, (id, item)) in get.ids().iter().zip(items).enumerate() {
                        match item {
                            directory::GotContact::Item(contact) => {
                                // (A batch row answered this position: the walked prefix may
                                // stand over it (#1270 review round 39).)
                                answered_at.insert(base.saturating_add(row));
                                if ask_only {
                                    // (Its standing was reported above; a copy this walk won't
                                    // keep costs no room (#1270 review round 34).)
                                    continue;
                                }
                                if !out_of_room && fits_one(taken, taken_bytes, &contact) && room.spend(&contact, own) {
                                    taken = taken.saturating_add(1);
                                    taken_bytes = taken_bytes.saturating_add(kept_bytes(&contact));
                                    out.push(*contact);
                                } else {
                                    out_of_room = true;
                                    whole = false;
                                    if !confirm {
                                        break;
                                    }
                                    // (A confirmation read that can't keep this copy keeps
                                    // asking the rows behind it: the refusal says the room is
                                    // done with, not the server's word about the rest - their
                                    // "not found"s are owed, and none of them is a copy to
                                    // keep any more (#1270 review round 35).)
                                }
                            }
                            // (Listed a moment ago and gone now: the server hasn't it — its own
                            // row's word, named for the caller even when a later batch leaves a
                            // hole (#1270 review, round 21).)
                            directory::GotContact::Gone => {
                                answered_at.insert(base.saturating_add(row));
                                missing.push(id.clone());
                                said_gone.push(id.clone());
                            }
                            // (The server has it and wouldn't say how — or the answer couldn't
                            // say whose row the error was: a multi-id row asks again on its own,
                            // and only that answer decides — a "not found" settled there is the
                            // server's own word, no hole, while a refusal is. A single-id batch
                            // answered its one contact already: a refusal stands (#1270 review
                            // round 21).)
                            directory::GotContact::Failed => {
                                if get.ids().len() > 1 {
                                    unread.push(id.clone());
                                } else {
                                    hole = true;
                                    whole = false;
                                }
                            }
                        }
                    }
                    if !unread.is_empty() {
                        log::info!("ews contacts: a batch settled nothing per row; its failed rows read one at a time");
                        for id in unread {
                            // (No room left for another - or the batch behind this row already
                            // said the room is done with: a capacity stop either way, not a
                            // hole, and not a budget unit spent on a request nothing of this
                            // run could keep. A row refused for size must not win a fresh
                            // request and a retained copy after that stop (#1270 review
                            // round 35) - but these rows settle nothing now, and the list
                            // isn't whole.)
                            if !confirm && (out_of_room || room.spent() || (own && room.own_spent()) || !fits(taken, taken_bytes)) {
                                out_of_room = true;
                                whole = false;
                                break;
                            }
                            // (A confirmation read spends the allowance held apart for
                            // confirmations: calendar reads that spent the run-wide budget
                            // before this book must not leave its deletions unconfirmable
                            // (#1270 review round 28).)
                            let budget = if confirm { &mut self.confirm_at_a_time } else { &mut self.one_at_a_time };
                            let Some(left) = budget.checked_sub(1) else {
                                hole = true;
                                whole = false;
                                break;
                            };
                            *budget = left;
                            let one = directory::GetContactItems::new(&[(id.clone(), String::new())]);
                            match self.ask(&one.element(), &|reply| one.answer(reply)).await {
                                Ok(rows) => {
                                    for item in rows {
                                        match item {
                                            directory::GotContact::Item(contact) => {
                                                // (The server has this one - whoever gets to keep a copy: an older
                                                // "no longer there" for the same id is the word that loses (#1270 review
                                                // round 33).)
                                                report_stood(&contact.id);
                                                if ask_only {
                                                    continue;
                                                }
                                                if !out_of_room && fits_one(taken, taken_bytes, &contact) && room.spend(&contact, own) {
                                                    taken = taken.saturating_add(1);
                                                    taken_bytes = taken_bytes.saturating_add(kept_bytes(&contact));
                                                    out.push(*contact);
                                                } else {
                                                    out_of_room = true;
                                                    whole = false;
                                                }
                                            }
                                            directory::GotContact::Gone => {
                                                missing.push(id.clone());
                                                said_gone.push(id.clone());
                                            }
                                            directory::GotContact::Failed => {
                                                hole = true;
                                                whole = false;
                                            }
                                        }
                                    }
                                }
                                Err(Asked::Stop(stop)) => {
                                    // (The prefix the answers had reached stands even across
                                    // the stop (#1270 review round 39).)
                                    *walked = (*walked).max(walked_prefix(&answered_at));
                                    partial.append(&mut out);
                                    return Err(Asked::Stop(stop));
                                }
                                Err(_) => {
                                    hole = true;
                                    whole = false;
                                }
                            }
                            // (Its own lookup ran, whatever it answered: a position with a
                            // request of its own counts as walked (#1270 review round 39).)
                            if let Some(&at) = position.get(id.as_str()) {
                                answered_at.insert(at);
                            }
                            if out_of_room && !confirm {
                                break;
                            }
                        }
                    }
                }
                // (What this read kept goes with the stop: a caller that carries the book across
                // the error boundary publishes these fetches as the incomplete read they are,
                // rather than losing them with the answer (#1270 review round 34).)
                Err(Asked::Stop(stop)) => {
                    *walked = (*walked).max(walked_prefix(&answered_at));
                    partial.append(&mut out);
                    return Err(Asked::Stop(stop));
                }
                // An answer that can't be used (too big, too many parts, one contact the reader
                // won't take): read again one at a time, as the calendar's read does.
                Err(_) if get.ids().len() > 1 && self.single_budget_left(confirm) => {
                    log::info!("ews contacts: a batch of contacts couldn't be read whole; read one at a time");
                    let mut any = false;
                    for id in get.ids() {
                        // (No room left for another: the ids from here on couldn't be kept even
                        // when read - a capacity stop, not a hole, and not one unit of the
                        // run-wide one-at-a-time budget spent on a request nothing of this run
                        // could hold, which a later book with room still needs (#1365 review).
                        // A confirmation read keeps going: a gone answer needs no slot.)
                        if !confirm && (room.spent() || (own && room.own_spent()) || !fits(taken, taken_bytes)) {
                            out_of_room = true;
                            break;
                        }
                        // (Past what is asked so in a run: the rest isn't read, nor whole. A
                        // later pass within the run would run past the same budget: a hole.
                        // A confirmation read spends the allowance held apart for it, which
                        // the rest of the run never touches (#1270 review round 28).)
                        let budget = if confirm { &mut self.confirm_at_a_time } else { &mut self.one_at_a_time };
                        let Some(left) = budget.checked_sub(1) else {
                            hole = true;
                            whole = false;
                            break;
                        };
                        *budget = left;
                        let one = directory::GetContactItems::new(&[(id.clone(), String::new())]);
                        match self.ask(&one.element(), &|reply| one.answer(reply)).await {
                            Ok(items) => {
                                any |= items.iter().any(|item| !matches!(item, directory::GotContact::Failed));
                                for item in items {
                                    match item {
                                        directory::GotContact::Item(contact) => {
                                            // (The server has this one - whoever gets to keep a copy: an older
                                            // "no longer there" for the same id is the word that loses (#1270 review
                                            // round 33).)
                                            report_stood(&contact.id);
                                            if ask_only {
                                                continue;
                                            }
                                            if !out_of_room && fits_one(taken, taken_bytes, &contact) && room.spend(&contact, own) {
                                                taken = taken.saturating_add(1);
                                                taken_bytes = taken_bytes.saturating_add(kept_bytes(&contact));
                                                out.push(*contact);
                                            } else {
                                                out_of_room = true;
                                                whole = false;
                                                if !confirm {
                                                    break;
                                                }
                                            }
                                        }
                                        directory::GotContact::Gone => {
                                            missing.push(id.clone());
                                            said_gone.push(id.clone());
                                        }
                                        directory::GotContact::Failed => {
                                            hole = true;
                                            whole = false;
                                        }
                                    }
                                }
                            }
                            Err(Asked::Stop(stop)) => {
                                *walked = (*walked).max(walked_prefix(&answered_at));
                                partial.append(&mut out);
                                return Err(Asked::Stop(stop));
                            }
                            // (One id the reader wouldn't take even alone: the list isn't whole.)
                            Err(_) => {
                                hole = true;
                                whole = false;
                            }
                        }
                        // (The same word as above: its own lookup ran (#1270 review round 39).)
                        if let Some(&at) = position.get(id.as_str()) {
                            answered_at.insert(at);
                        }
                        if out_of_room && !confirm {
                            break;
                        }
                    }
                    if !any {
                        // (Every one-at-a-time read of this batch failed too: the budget that
                        // applies — the confirmation allowance for a confirmation read — is
                        // spent for the rest of the run.)
                        if confirm {
                            self.confirm_at_a_time = 0;
                        } else {
                            self.one_at_a_time = 0;
                        }
                    }
                }
                Err(_) => {
                    log::info!("ews contacts: a contact couldn't be read whole");
                    hole = true;
                    whole = false;
                }
            }
            if out_of_room && !confirm {
                whole = false;
                break 'batches;
            }
        }
        // (More than are read in one run: the rest wait for the next.)
        whole &= batches.next().is_none();
        *walked = (*walked).max(walked_prefix(&answered_at));
        Ok((out, whole, out_of_room, hole, missing))
    }

    /// One calendar's events in `from..to`: the series themselves (their rules, and the days
    /// changed or left out of them), then a `CalendarView` of the stretch. `known`: the series
    /// the mailbox expects in it, which are asked about by name when the read doesn't bring them.
    /// `room`: what the run may still hold; a read it cuts short is not whole.
    pub(crate) async fn read_events(
        &mut self,
        folder: &FolderInfo,
        remote_id: &str,
        from: i64,
        to: i64,
        plain: bool,
        known: &[String],
        room: &mut EventsRoom,
    ) -> Result<EventsDownload, Asked> {
        self.read_events_answered(folder, remote_id, from, to, plain, known, room, &mut Vec::new(), &mut Vec::new()).await
    }

    /// As [`Run::read_events`], and `answered` gets the id of every series or appointment the
    /// server returned for the read, whether or not the room had a place for its copy: the
    /// server's word that the item exists, which a retry sets against an older read's removal of
    /// it. Those ids reach `answered` even when the read then fails — a later request's error
    /// buries no answer that came before it (#1270 review).
    pub(crate) async fn read_events_answered(
        &mut self,
        folder: &FolderInfo,
        remote_id: &str,
        from: i64,
        to: i64,
        plain: bool,
        known: &[String],
        room: &mut EventsRoom,
        answered_out: &mut Vec<String>,
        said_gone: &mut Vec<String>,
    ) -> Result<EventsDownload, Asked> {
        // The series themselves: `FindItem` without a view lists them (and the single items),
        // and their occurrences are the `CalendarView` below. A list says only which they are;
        // each is then read whole ([`Run::read_whole`]).
        let mut series_ids: Vec<String> = Vec::new();
        let mut offset = 0u32;
        let mut masters_complete = false;
        let mut capped = false;
        for _ in 0..MAX_PAGES {
            let find = directory::FindItems::new(folder.id.as_str(), offset, directory::MAX_PAGE);
            let find = if plain { find.plain() } else { find };
            let page = self.ask(&find.element(), &|reply| find.answer(reply)).await?;
            // (An item the server listed that couldn't be read: the read isn't whole.)
            capped |= page.items.len() < page.listed;
            for item in page.items {
                // (A list that said nothing of the kind: read whole to know.)
                let maybe = item.kind == RemoteEventKind::SeriesMaster || (plain && item.start == 0);
                if !maybe {
                    continue;
                }
                // (A series the batch itself listed is the server's word that it stands, recorded
                // before the reads that follow can stop the retry: a stopped read leaves this with
                // the caller, and its by-name confirmations never get sent. An older read's
                // removal of the same series must not delete what the server just listed
                // (#1270 review round 20).)
                if known.contains(&item.id) {
                    answered_out.push(item.id.clone());
                }
                if series_ids.len() < MAX_SERIES {
                    series_ids.push(item.id);
                } else {
                    // (More than are read: the read is not whole.)
                    capped = true;
                }
            }
            // (By what the server listed, read or not: an item that can't be read is neither
            // asked for twice nor the end of the listing, CodeRabbit on #962.)
            if page.last || page.listed == 0 {
                masters_complete = page.last && !capped;
                break;
            }
            offset = offset.saturating_add(u32::try_from(page.listed).unwrap_or(u32::MAX));
        }
        // The series expected here that the listing didn't bring: asked about by name.
        let unlisted: Vec<String> = known.iter().filter(|id| !series_ids.contains(id)).take(MAX_SERIES).cloned().collect();
        let asked_by_name = unlisted.len();
        series_ids.extend(unlisted);
        // (A plain list names every item: one that turns out to be neither a series nor in the
        // stretch is dropped as it comes, or years of old appointments would fill the run's
        // room before the stretch is listed (#1365 review).)
        let wanted = |event: &RemoteEvent| event.kind == RemoteEventKind::SeriesMaster || (event.start < to && event.end >= from);
        // (Only the ones asked about by name: what those answers say — gone, or a kind the
        // stretch doesn't want — is accounted for; the listed ids keep the older reading.)
        let by_name = series_ids.get(series_ids.len().saturating_sub(asked_by_name)..).unwrap_or_default();
        let mut changed_kind = Vec::new();
        // (What those answers said exists leaves with the caller even if a later request fails:
        // a view that goes wrong must not bury the server's word about a series an older read
        // said was gone (#1270 review). The read records into `answered_out` as it goes, and a
        // retirement it records takes that id back out again: the newest answer for an id is
        // its word, and a stop behind it must not leave the older one in force (#1270 review
        // round 38).)
        let series_read = self.read_whole(&series_ids, room, by_name, known, &mut changed_kind, &wanted, answered_out, said_gone).await;
        let (read, all_read, gone) = series_read?;
        // (What else was read whole to know what it is: not read again below, at that version.)
        let (masters, mut read_already): (Vec<RemoteEvent>, Vec<RemoteEvent>) =
            read.into_iter().partition(|event| event.kind == RemoteEventKind::SeriesMaster);
        let by_uid: std::collections::HashMap<String, String> =
            masters.iter().filter(|event| !event.uid.is_empty()).map(|event| (event.uid.clone(), event.id.clone())).collect();
        // (The series this read already holds whole: a master the view names besides these came
        // in after the listing, and is not the one already kept.)
        let read_masters: std::collections::HashSet<String> = masters.iter().map(|event| event.id.clone()).collect();
        let mut download = EventsDownload {
            account: 0,
            email: String::new(),
            calendar: remote_id.to_owned(),
            from,
            to,
            complete: masters_complete && all_read,
            events: Vec::new(),
            has_categories: true,
            has_options: true,
            ..Default::default()
        };
        // (Only those asked about by name: an item that was listed and is gone a moment later is
        // left for the next read.)
        // (Only those asked about by name: an item that was listed and is gone a moment later is
        // left for the next read. Series that answered as another kind go too — the kind change
        // is their answer, however the listing brought their id (#1270 review).)
        download.gone = gone.into_iter().filter(|id| by_name.contains(id)).chain(changed_kind).collect();
        // (Every series, one whose rule can't be kept here too: the merge drops the rule it had
        // here, and its occurrences are events of their own. Left out, a series known here would
        // keep its old rule, and its old days, CodeRabbit on #2471.)
        download.events.extend(masters);
        // (The run holds as many events as one run may: the stretch is not listed, and what is
        // here is not whole. What of the stretch was read already is kept: it has had its room.)
        let spent = room.spent();
        download.complete &= !spent;
        // What the stretch may hold besides the series, so that all of it is within what a
        // download is taken with.
        let left = mailcraft_model::remote::MAX_EVENTS.saturating_sub(download.events.len());
        // CalendarView has no offset. A long appointment can overlap both halves of a
        // truncated view, so cover both time ranges and keep each returned item only once.
        let mut windows = if spent { Vec::new() } else { vec![(from, to)] };
        let mut seen = std::collections::HashSet::new();
        let mut listed: Vec<String> = Vec::new();
        let mut reused: Vec<RemoteEvent> = if spent { std::mem::take(&mut read_already) } else { Vec::new() };
        // (The reused copies by id: a repeat naming the same version scans the whole list on
        // every overlapping page otherwise (#1270 review).)
        let mut reused_at: std::collections::HashMap<String, usize> = reused.iter().enumerate().map(|(at, event)| (event.id.clone(), at)).collect();
        'pages: for _ in 0..MAX_PAGES {
            let Some((start, end)) = windows.pop() else { break };
            let find = directory::FindItems::new(folder.id.as_str(), 0, directory::MAX_PAGE).view(start, end);
            let find = if plain { find.plain() } else { find };
            let page = self.ask(&find.element(), &|reply| find.answer(reply)).await?;
            if page.items.len() < page.listed {
                download.complete = false;
            }
            if !page.last {
                let middle = start.midpoint(end);
                if middle > start && middle < end {
                    windows.push((middle, end));
                    windows.push((start, middle));
                } else {
                    download.complete = false;
                }
            }
            for item in page.items {
                // (A window later in the walk that names an item already walked: only a matching,
                // nonempty version says the copy read a moment ago still stands. A newer key or a
                // missing one says it may be stale — the reused copy gives its room back and the
                // item is read again; one still on the unread list is read fresh anyway (#1365
                // review).)
                if !seen.insert(item.id.clone()) {
                    let stale = reused_at
                        .get(&item.id)
                        .copied()
                        .filter(|&at| item.change_key.is_empty() || reused.get(at).is_some_and(|held| held.change_key != item.change_key));
                    if let Some(at) = stale {
                        let held = reused.swap_remove(at);
                        if let Some(moved) = reused.get(at) {
                            reused_at.insert(moved.id.clone(), at);
                        }
                        reused_at.remove(&held.id);
                        room.give_back(std::slice::from_ref(&held));
                        if !listed.contains(&item.id) {
                            listed.push(item.id.clone());
                        }
                    }
                    continue;
                }
                if listed.len().saturating_add(reused.len()) >= left {
                    // (No more is taken: the rest of the stretch isn't read, and isn't whole.)
                    download.complete = false;
                    break 'pages;
                }
                // (Only by a version: without one, there is no telling that it is still as it
                // was a moment ago, so it is read again.)
                match read_already.iter().position(|event| event.id == item.id && !item.change_key.is_empty() && event.change_key == item.change_key)
                {
                    Some(at) => {
                        let taken = read_already.swap_remove(at);
                        reused_at.insert(taken.id.clone(), reused.len());
                        reused.push(taken);
                    }
                    None => listed.push(item.id),
                }
            }
        }
        download.complete &= windows.is_empty();
        // (A copy read to know what it is that isn't taken over, because the stretch doesn't list
        // it or it is read again, gives its room back first: nothing counts twice, and nothing
        // that isn't kept takes the place of what is.)
        if !read_already.is_empty() {
            room.give_back(&read_already);
        }
        // (An id the view has this read bring that the listing's read holds as a master: the
        // copy read now stands in the master's place, so the master's charge steps aside first
        // and the copy is tested against the room the master pays for. A copy that isn't kept
        // brings its master back below; one that is kept takes the place for good (#1365
        // review).)
        let (stepped, rest): (Vec<RemoteEvent>, Vec<RemoteEvent>) =
            download.events.drain(..).partition(|event| matches!(event.kind, RemoteEventKind::SeriesMaster) && listed.contains(&event.id));
        if !stepped.is_empty() {
            room.give_back(&stepped);
        }
        download.events = rest;
        // (The masters this read holds are expected here: one that answers as another kind is a
        // kind change the way the series read records one — the server has said the series is no
        // more, and the obsolete master may not stand again below while the download says it is
        // whole. A single the view merely listed is no master's answer and goes unrecorded. The
        // window test again, not a plain "keep everything": the view named the id at its own
        // moment, but an answer standing outside the stretch — a series that moved back out
        // between the listing and this read — says nothing that should clear a removal, and
        // keeping its copy would spend room on what the stretch doesn't want (#1270 review).
        // A known series whose read of its own was refused is expected here too: the view
        // listed it, and the answer coming back now is the newest word on its kind just as a
        // held master's would be (#1270 review round 38).)
        let mut view_expected: Vec<String> = known.to_vec();
        let extra: Vec<String> = read_masters.iter().filter(|id| !view_expected.iter().any(|held| held == *id)).cloned().collect();
        view_expected.extend(extra);
        let mut turned_kind: Vec<String> = Vec::new();
        // (The same recording into `answered_out`, the same retirement taking the id back out:
        // this read's answers are later than everything before them, and a stop inside it must
        // carry that order to the caller unbroken (#1270 review round 37 follow-up).)
        let view_read = self.read_whole(&listed, room, &[], &view_expected, &mut turned_kind, &wanted, answered_out, said_gone).await;
        let (mut events, all_read, _) = view_read?;
        // (An item that couldn't be read whole is not here: the list isn't whole, so nothing
        // missing from it is taken for gone.)
        download.complete &= all_read;
        // (The id's own answer, as the series read's kind changes are: the tail below keeps it
        // only where no copy or answer of this read stands for it.)
        download.gone.extend(turned_kind.iter().cloned());
        // (Masters this read has just said are gone — a kind change, or the listing's own by-name
        // deletions. An occurrence may not stay linked to one of those: the download says the
        // series is no more, and a day pointing at its id would ask the engine to keep an event
        // of a series it was told to remove. Such an occurrence stands as an event of its own,
        // like one whose master was never read (#1270 review).)
        let retired: std::collections::HashSet<&str> = download.gone.iter().map(String::as_str).collect();
        // (Charged by the room is every event of this list: the items read now, and the reused
        // ones, which kept their charge — the give back above let go of the copies not taken
        // over, and a reused event was taken out of that set before it.)
        events.append(&mut reused);
        // (Where the series id of an occurrence stops fitting: from there on nothing is kept.)
        let mut cut = events.len();
        for (at, event) in events.iter_mut().enumerate() {
            if matches!(event.kind, RemoteEventKind::Occurrence | RemoteEventKind::Exception) {
                if let Some(master) = by_uid.get(&event.uid).filter(|master| !retired.contains(master.as_str())) {
                    // (The series id it is given is kept too: spent from the run's room. When it
                    // doesn't fit, neither this nor the rest is kept, and the read is not whole.)
                    if !room.spend_bytes(master.len().saturating_sub(event.series.len())) {
                        download.complete = false;
                        cut = at;
                        break;
                    }
                    event.series.clone_from(master);
                } else {
                    // (A series master that could not be read: what is here is an event of
                    // its own, so that it is never taken for a day of a series that isn't
                    // known here.)
                    event.kind = RemoteEventKind::Single;
                }
            }
        }
        // (Whether the room said stop at any point of this read — a view item that didn't fit
        // its GetItem, an occurrence whose series id didn't fit: either way the run is through
        // with its room, and stays so across the refund: the bytes come back for the retry,
        // the signal stays (#1365 review).)
        let budget_stop = room.full;
        // (What was charged for an event that isn't kept goes back to the room: a discarded
        // occurrence must not cost the next calendar its read, and what a cut download keeps is
        // exactly what its room pays for — the reused events included, which are charged just
        // the same (#1365 review). The budget cut itself is not refunded: the bytes come back
        // for the retry, the signal that this run is through with its room stays.)
        let mut kept: Vec<RemoteEvent> = Vec::new();
        let mut dropped: Vec<RemoteEvent> = Vec::new();
        // (Ids whose stepped-aside master this read brought back from the view as a master:
        // the newer version of the series the server has now, standing in the old copy's
        // place (#1270 review).)
        let mut replaced: std::collections::HashSet<String> = std::collections::HashSet::new();
        for (at, event) in events.into_iter().enumerate() {
            if at < cut && event.kind != RemoteEventKind::SeriesMaster {
                kept.push(event);
            } else if at < cut && read_masters.contains(&event.id) {
                // (The view's fetch of a master this read holds, still a master: the listing
                // agreed the series stands and this is its newer version — dropping it would
                // hand the merge the old rule the server just replaced. It stands in the
                // stepped copy's place; that copy does not come back.)
                replaced.insert(event.id.clone());
                kept.push(event);
            } else {
                if event.kind == RemoteEventKind::SeriesMaster && !read_masters.contains(&event.id) {
                    // (An appointment that turned recurring after the listing above: its master
                    // stands in no list this download is checked against, and dropping it whole
                    // would leave a complete download that misses the appointment — the merge
                    // would take the copy kept here for gone. The master is the listing's to
                    // bring; this read stays incomplete until it does (#1365 review).)
                    download.complete = false;
                }
                dropped.push(event);
            }
        }
        if !dropped.is_empty() {
            room.give_back(&dropped);
            if budget_stop {
                room.full = true;
            }
        }
        // (An appointment that turned from recurring to single between the listing's read and
        // the view: the copy the view brought has the id of a master this read holds, and a
        // download may not hold two events of one id while it says it is whole. The copy keeps
        // the place - the master stepped aside for it and does not come back - and the read
        // says it isn't whole until a listing settles which it is; the next read brings the
        // settled version (#1365 review).)
        let turned: std::collections::HashSet<String> = kept
            .iter()
            .filter(|event| event.kind != RemoteEventKind::SeriesMaster)
            .map(|event| event.id.clone())
            .filter(|id| read_masters.contains(id))
            .collect();
        if !turned.is_empty() {
            download.complete = false;
        }
        // (A master whose copy didn't come stands again where the room still pays for it;
        // where the read's other copies took the room it stepped aside for, it waits for the
        // next read and the download says it isn't whole (#1365 review). One whose own answer
        // said it is no longer a series stays down for good, and one the view brought back as
        // a newer master stands at that newer version (#1270 review).)
        for master in
            stepped.into_iter().filter(|master| !turned.contains(&master.id) && !turned_kind.contains(&master.id) && !replaced.contains(&master.id))
        {
            if room.restore(&master) {
                download.events.push(master);
            } else {
                download.complete = false;
            }
        }
        download.events.extend(kept);
        // (A master whose newest answer retired it leaves this download with its room, even
        // where an earlier batch of the same read kept its copy: the retirement is the newer
        // word, and the older copy may not vouch over it — the stopped path already carried the
        // word, and a whole read must not be the one path that loses it to a retained body.
        // A later answer naming the series alive stands it again: those ids are not retired
        // here and their copies keep their places (#1270 review round 39).)
        let retired: Vec<String> = said_gone.iter().filter(|said| !answered_out.iter().any(|found| found == *said)).cloned().collect();
        if !retired.is_empty() {
            let mut leaving: Vec<RemoteEvent> = Vec::new();
            download.events.retain(|event| {
                let goes = retired.iter().any(|said| said == &event.id);
                if goes {
                    leaving.push(event.clone());
                }
                !goes
            });
            if !leaving.is_empty() {
                room.give_back(&leaving);
            }
        }
        // (A kind change told from the listing's read is the id's answer only while the stretch
        // didn't bring it: a single that moved into the stretch between the two reads stands
        // here as this download's own newer copy, and the earlier removal must not take that
        // copy back — the merge would apply it and delete it again. The view's answer counts
        // even where the room couldn't pay for the copy: the server has the appointment and a
        // later read brings it, while the removal would delete it meanwhile. One that stayed
        // outside keeps its removal (#1270 review).)
        if !download.gone.is_empty() {
            let held: std::collections::HashSet<&str> =
                download.events.iter().map(|event| event.id.as_str()).chain(answered_out.iter().map(|id| id.as_str())).collect();
            download.gone.retain(|id| !held.contains(id.as_str()));
        }
        cap_download(&mut download);
        Ok(download)
    }

    /// The items `ids` names, read whole, [`directory::GET_BATCH`] to a request and at most
    /// [`MAX_GET_BATCHES`] requests; whether every one was; and those the server says it has no
    /// such item for. An item the server answers with an error for, or a request it refuses,
    /// leaves those items out and the read not whole: never the end of the read (only what ends
    /// the run does). Each item kept spends `room`; once it is spent the rest is not read, and
    /// the read is not whole.
    /// `by_name` are the ids asked about although the listing didn't bring them, `expected`
    /// every series id the engine holds for this read: an answer naming an expected id as
    /// another kind goes into `changed_kind` — the listing may well have named it (#1270 review).
    /// `answered` collects the ids of every wanted item the server returned, before the room
    /// decides whether the copy fits: an answer is the server saying it has the appointment,
    /// whoever gets to keep a copy of it.
    async fn read_whole(
        &mut self,
        ids: &[String],
        room: &mut EventsRoom,
        by_name: &[String],
        expected: &[String],
        changed_kind: &mut Vec<String>,
        wanted: &dyn Fn(&RemoteEvent) -> bool,
        answered: &mut Vec<String>,
        said_gone: &mut Vec<String>,
    ) -> Result<(Vec<RemoteEvent>, bool, Vec<String>), Asked> {
        let mut out = Vec::new();
        let mut gone = Vec::new();
        let mut whole = true;
        let mut batches = ids.chunks(directory::GET_BATCH);
        for batch in batches.by_ref().take(MAX_GET_BATCHES) {
            if room.spent() {
                whole = false;
                break;
            }
            let get = directory::GetCalendarItems::new(batch);
            whole &= get.ids().len() == batch.len();
            if get.ids().is_empty() {
                continue;
            }
            match self.ask(&get.element(), &|reply| get.answer(reply).map(|items| (items, get.carries_extra(reply)))).await {
                Ok((mut items, extra)) => {
                    if extra {
                        // (The answer carried an item nobody asked for: the by-name retries
                        // below can settle every asked id on their own, and the stranger's
                        // word — maybe the very appointment the view left out while it stands
                        // in the stretch — is lost in them. The window stays not whole, so
                        // absence takes nothing away until a read settles the inventory
                        // (#1270 review round 33).)
                        whole = false;
                    }
                    // (A row that already came back as an item is the server's word the
                    // series stands, recorded before the one-at-a-time confirmations below
                    // can stop the retry: a 401 behind it must not leave the caller's older
                    // removal of this id in force just because `took` never ran
                    // (#1270 review round 20 follow-up).)
                    for (id, item) in get.ids().iter().zip(items.iter()) {
                        if expected.iter().any(|k| k == id)
                            && !answered.contains(id)
                            && let directory::Got::Item(event) = item
                            && wanted(event)
                        {
                            answered.push(id.clone());
                        }
                        // (And the kind word `took` takes from a matched row, recorded at the
                        // same moment: a series the batch already answers as something the
                        // stretch doesn't want has lost its series word, and a stop behind it —
                        // a 401 on the next row's lookup of its own — must not leave the cached
                        // recurrence standing because `took` never ran (#1270 review round 37).
                        // The retirement takes the id out of what earlier answers said stood —
                        // the listing's own word included: it is the older answer now, and only
                        // a wanted answer behind this one puts the id back (#1270 review
                        // round 38).)
                        if expected.iter().any(|k| k == id)
                            && let directory::Got::Item(event) = item
                            && !wanted(event)
                            && event.kind != RemoteEventKind::SeriesMaster
                        {
                            answered.retain(|found| found != id);
                            if !said_gone.iter().any(|said| said == id) {
                                said_gone.push(id.clone());
                            }
                        }
                    }
                    // (An answer settles nothing it can't pair: no row it failed, and no
                    // "not found" among several rows — the successes prove their own places,
                    // never an error's, and the server may answer errors out of step with the
                    // request. The rows the read depends on most, the ones asked about by
                    // name, are read again one at a time, where an answer can't be mispaired:
                    // the confirmation's own "not found" says the removal, as an out-of-order
                    // answer once did through its whole batch; the rest stay unread and keep
                    // the read from claiming to be whole (#1270 review, round 21).)
                    let mut asked_one = false;
                    if get.ids().len() > 1 {
                        for (id, item) in get.ids().iter().zip(items.iter_mut()) {
                            if !matches!(item, directory::Got::Failed) || !by_name.contains(id) {
                                continue;
                            }
                            if !asked_one {
                                log::info!("ews calendar: a batch settled nothing per row; its by-name items read one at a time");
                                asked_one = true;
                            }
                            // (Past what is asked so in a run: the row stays unread.)
                            let Some(left) = self.one_at_a_time.checked_sub(1) else { break };
                            self.one_at_a_time = left;
                            let one = directory::GetCalendarItems::new(std::slice::from_ref(id));
                            match self.ask(&one.element(), &|reply| one.answer(reply)).await {
                                Ok(single) => {
                                    if let Some(got) = single.into_iter().next() {
                                        // (The same recording the batch answer's rows get above:
                                        // an id whose row becomes a wanted item only through its
                                        // own confirmation is just as settled to stand — a later
                                        // confirmation stopping the run must not leave this id's
                                        // older removal in force, and the stop still goes up
                                        // whole (#1270 review round 29).)
                                        if expected.iter().any(|k| k == id)
                                            && !answered.contains(id)
                                            && let directory::Got::Item(event) = &got
                                            && wanted(event)
                                        {
                                            answered.push(id.clone());
                                        }
                                        // (And the same recording `took` does for a "not found"
                                        // row — here the moment the confirmation answers, as a
                                        // later confirmation's stop returns from inside this loop,
                                        // before `took` ever sees this row (#1270 review
                                        // round 30). A row that answers an expected series as a
                                        // kind the stretch doesn't want says the same thing for
                                        // it: `took` turns those into `changed_kind`, which a
                                        // stop would lose with the batch — so this sink carries
                                        // them too (#1270 review round 36).)
                                        let mut kind_flip = false;
                                        if let directory::Got::Item(event) = &got {
                                            kind_flip =
                                                expected.iter().any(|k| k == id) && !wanted(event) && event.kind != RemoteEventKind::SeriesMaster;
                                        }
                                        if matches!(got, directory::Got::Gone) || kind_flip {
                                            // (The retirement supersedes every earlier answer
                                            // for this id — a wanted answer behind it here or in
                                            // a later batch puts it back (#1270 review
                                            // round 38).)
                                            answered.retain(|found| found != id);
                                            if !said_gone.iter().any(|said| said == id) {
                                                said_gone.push(id.clone());
                                            }
                                        }
                                        *item = got;
                                    }
                                }
                                Err(Asked::Stop(stop)) => return Err(Asked::Stop(stop)),
                                Err(_) => {}
                            }
                        }
                    }
                    whole &= took(get.ids(), items, &mut out, &mut gone, answered, said_gone, changed_kind, room, by_name, expected, wanted)
                }
                Err(Asked::Stop(stop)) => return Err(Asked::Stop(stop)),
                // An answer that can't be used (too big, too many parts, one item the reader
                // won't take): read again an item at a time, so only what can't be read fails.
                // A server none of whose items of a batch could be read so takes no request: the
                // rest of the run reads in batches only, and at most [`ONE_AT_A_TIME`] such.
                Err(_) if get.ids().len() > 1 && self.one_at_a_time > 0 => {
                    log::info!("ews calendar: a batch of items couldn't be read whole; read one at a time");
                    let mut any = false;
                    for id in get.ids() {
                        if room.spent() {
                            whole = false;
                            break;
                        }
                        // (Past what is asked so in a run: the rest isn't read, nor whole.)
                        let Some(left) = self.one_at_a_time.checked_sub(1) else {
                            whole = false;
                            break;
                        };
                        self.one_at_a_time = left;
                        let one = directory::GetCalendarItems::new(std::slice::from_ref(id));
                        match self.ask(&one.element(), &|reply| one.answer(reply)).await {
                            Ok(items) => {
                                any |= items.iter().any(|item| !matches!(item, directory::Got::Failed));
                                whole &=
                                    took(one.ids(), items, &mut out, &mut gone, answered, said_gone, changed_kind, room, by_name, expected, wanted);
                            }
                            Err(Asked::Stop(stop)) => return Err(Asked::Stop(stop)),
                            Err(_) => whole = false,
                        }
                    }
                    if !any {
                        self.one_at_a_time = 0;
                    }
                }
                Err(_) => {
                    log::info!("ews calendar: an item couldn't be read whole");
                    whole = false;
                }
            }
        }
        // (More than are read in one run: the rest wait for the next.)
        whole &= batches.next().is_none();
        Ok((out, whole, gone))
    }

    /// Carry out `op`: what became of it, and what stopped the run, if something did.
    async fn push_event(&mut self, op: &EventOp, pushing: &mut Pushing<'_>) -> (EventOutcome, Option<Stop>) {
        let outcome = EventOutcome { op: op.clone(), ..Default::default() };
        match self.push_one(op, pushing).await {
            Ok((id, key, series_key)) => {
                let mut outcome = EventOutcome { result: EventResult::Done, series_key, ..outcome };
                if !id.is_empty() {
                    outcome.remote = id;
                } else if op.kind == EventChangeKind::Create {
                    // (A create always gives an id; without one nothing can find it again.)
                    outcome.result = EventResult::Failed;
                    outcome.error = "the server didn't say which event it made".to_owned();
                }
                outcome.change_key = key;
                (outcome, None)
            }
            Err(Asked::Stop(stop)) => (refusal(outcome, Asked::Stop(stop.clone())), Some(stop)),
            Err(asked) => (refusal(outcome, asked), None),
        }
    }

    /// [`Run::push_event`]'s work: the server's id and version of the item, when there is one, and
    /// the version of the series it changed, when it changed one.
    async fn push_one(&mut self, op: &EventOp, pushing: &mut Pushing<'_>) -> Result<(String, String, String), Asked> {
        let zone = op.fields.zones.as_ref().map(|zones| zones.start.as_str()).filter(|zone| !zone.trim().is_empty()).unwrap_or(pushing.zone);
        // A rule the server can't keep as it is is refused before anything is asked: sent, it
        // would become another series there, with the people invited told of its other days.
        if matches!(op.kind, EventChangeKind::Create | EventChangeKind::Update)
            && let Some(repeat) = &op.fields.repeat
            && let Some(rule) = &repeat.rule
            && !directory::repeat_kept(rule, Some(repeat.first))
        {
            return Err(Asked::Code(ResponseCode::Other(directory::UNKEPT_REPEAT.to_owned())));
        }
        // Which item it is about, and the version of it the change was made to: one occurrence
        // of a series is found by its time first, once the series is the version it was made to.
        let (target, key) = if op.kind == EventChangeKind::Create {
            (String::new(), String::new())
        } else if op.of_occurrence() {
            match self.find_occurrence(op, pushing).await? {
                Some(found) => found,
                None => return Err(Asked::Code(ResponseCode::ItemNotFound)),
            }
        } else {
            (op.remote.clone(), op.change_key.clone())
        };
        if op.kind != EventChangeKind::Create && target.is_empty() {
            return Err(Asked::Code(ResponseCode::Other(NOT_KNOWN.to_owned())));
        }
        // Nothing is changed, deleted or answered but the version the change was made to: one
        // without a version to name would overwrite whatever the server has now.
        if matches!(op.kind, EventChangeKind::Update | EventChangeKind::Delete | EventChangeKind::Respond) && key.is_empty() {
            return Err(Asked::Code(ResponseCode::ChangeKeyRequired));
        }
        // (What writes to the people invited goes once: an answer lost on the way is not sent
        // again by itself, or they would have it twice.)
        let writes = op.send || op.cancel;
        let done = match op.kind {
            EventChangeKind::Respond => self.answer(op, &target, &key).await.map(|()| (target.clone(), String::new()))?,
            EventChangeKind::Forward if op.send && !op.to.is_empty() => {
                let element = forward_item(&target, &op.to, &op.comment);
                self.ask_once(&element, &|reply| directory::answered(reply)).await.map(|_| (target.clone(), String::new()))?
            }
            // (Forwarding is mail, and mail goes only with the owner's yes.)
            EventChangeKind::Forward => return Err(Asked::Bad),
            EventChangeKind::Delete => {
                let element = directory::delete_item(&target, &key, op.cancel, false).ok_or(Asked::Code(ResponseCode::ChangeKeyRequired))?;
                let read = |reply: &crate::reply::Reply| directory::deleted(reply);
                if writes {
                    self.ask_once(&element, &read).await?
                } else {
                    self.ask(&element, &read).await?
                };
                (String::new(), String::new())
            }
            EventChangeKind::Update => {
                // Notes or people that are kept here only in part are never written back over
                // what the server has whole.
                let (notes, people) = (op.fields.description.is_some(), op.fields.attendees.is_some());
                if notes || people {
                    let get = directory::get_kept(&target);
                    if let Some(why) = self.ask(&get, &|reply| directory::read_kept(reply, notes, people)).await? {
                        return Err(Asked::Code(ResponseCode::Other(why.to_owned())));
                    }
                }
                let element =
                    directory::update_event(&op.fields, &target, &key, op.send, zone).ok_or(Asked::Code(ResponseCode::ChangeKeyRequired))?;
                let read = |reply: &crate::reply::Reply| directory::saved(reply, "UpdateItem");
                if writes { self.ask_once(&element, &read).await? } else { self.ask(&element, &read).await? }
            }
            EventChangeKind::Create => self.create(op, zone, pushing).await?,
        };
        // (The series is another version on the server now, by this run's own doing: a later
        // change made here to the version before is not refused for it, nor one waiting for a
        // later run. A change to one day gives that day's version, so the series' is read.)
        let series = if op.of_occurrence() { op.series.as_str() } else { op.remote.as_str() };
        let mut series_key = String::new();
        if !series.is_empty() && !op.change_key.is_empty() && changes_series(op) {
            pushing.before.entry(series.to_owned()).or_insert_with(|| op.change_key.clone());
            series_key = if op.of_occurrence() || done.1.is_empty() {
                // lean: read just after the change; a change somebody else makes in between is
                // taken for this one's (a window of one request).
                self.ask(&directory::get_uid(series), &|reply| directory::read_uid(reply)).await.map(|(_, key)| key).unwrap_or_default()
            } else {
                done.1.clone()
            };
            // (Not said: a later change to it in this run is tried again, never made blind.)
            pushing.after.insert(series.to_owned(), series_key.clone());
        }
        Ok((done.0, done.1, series_key))
    }

    /// Make a new event, unless it is on the server already: one that was tried before (its
    /// answer may have been lost) is looked for by its mark first, in the whole calendar. The
    /// organizer is the account's owner, which a server doesn't always fill in by itself (see
    /// `calendar_item`).
    async fn create(&mut self, op: &EventOp, zone: &str, pushing: &Pushing<'_>) -> Result<(String, String), Asked> {
        if !op.token.is_empty() {
            let find = directory::FindItems::new(&op.calendar, 0, 2).in_mailbox(pushing.mailbox).marked(&op.token);
            // (Plain in another mailbox's calendar, for the same reason as `find_occurrence`: an
            // empty page there would have the event made twice. The id is all that is needed.)
            let find = if pushing.mailbox.is_empty() { find } else { find.plain() };
            match self.ask(&find.element(), &|reply| find.answer(reply)).await {
                Ok(page) => {
                    if let Some(made) = page.items.into_iter().next() {
                        return Ok((made.id, made.change_key));
                    }
                }
                Err(Asked::Stop(stop)) => return Err(Asked::Stop(stop)),
                // (A server that can't be asked so: made, unless it may be there already. Then it
                // is tried again later, never made blind; the owner is told after a few tries.)
                Err(_) if op.tries >= LOOK_TRIES => return Err(Asked::Code(ResponseCode::Other(CANT_LOOK.to_owned()))),
                Err(Asked::Code(_)) if op.tries > 0 => return Err(Asked::Bad),
                Err(asked) if op.tries > 0 => return Err(asked),
                Err(_) => log::info!("ews calendar: the server couldn't be asked for a new event by its mark"),
            }
        }
        let event = event_from_fields(op);
        let sender = pushing.owner;
        let unkept = || Asked::Code(ResponseCode::Other(directory::UNKEPT_REPEAT.to_owned()));
        let element =
            directory::create_item(&op.calendar, pushing.mailbox, directory::calendar_item(&event, zone, Some(sender)).ok_or_else(unkept)?, op.send);
        let made = match self.ask_once(&element, &|reply| directory::saved(reply, "CreateItem")).await {
            // A server that doesn't take those properties still takes the appointment.
            Err(Asked::Code(ResponseCode::InvalidPropertyRequest | ResponseCode::InvalidPropertyForOperation | ResponseCode::SchemaValidation)) => {
                log::info!("ews calendar: the server refused an appointment's sender properties; it is made without them");
                let element =
                    directory::create_item(&op.calendar, pushing.mailbox, directory::calendar_item(&event, zone, None).ok_or_else(unkept)?, op.send);
                self.ask_once(&element, &|reply| directory::saved(reply, "CreateItem")).await
            }
            other => other,
        };
        match made {
            // Once more as a change: a server that ignored them in the create (some Grommunio
            // versions do) then keeps the organizer, and the appointment is not left without one.
            Ok((id, key)) if !id.is_empty() => {
                let Some(change) = directory::sender_change(&id, &key, sender) else { return Ok((id, key)) };
                match self.ask_once(&change, &|reply| directory::saved(reply, "UpdateItem")).await {
                    Ok((_, newer)) if !newer.is_empty() => Ok((id, newer)),
                    _ => Ok((id, key)),
                }
            }
            other => other,
        }
    }

    /// Answer a meeting. Sent, the server writes to the organizer; not sent, the answer it saves
    /// is deleted again, and nobody hears of it.
    async fn answer(&mut self, op: &EventOp, target: &str, key: &str) -> Result<(), Asked> {
        let answer = match op.response {
            mailcraft_model::Response::Accepted => Answer::Accept,
            mailcraft_model::Response::Tentative => Answer::Tentative,
            mailcraft_model::Response::Declined => Answer::Decline,
            mailcraft_model::Response::None => return Err(Asked::Bad),
        };
        let element = directory::meeting_answer(answer, target, key, &op.comment, op.send);
        let saved = self.ask_once(&element, &|reply| directory::answered(reply)).await?;
        if let Some((draft, draft_key)) = saved.filter(|_| !op.send) {
            // (Not sent: the reply the server kept as a draft goes. Should that fail, or the
            // server not say its version, an unsent draft is left, never a message.)
            let gone = match directory::delete_item(&draft, &draft_key, false, true) {
                Some(element) => self.ask_once(&element, &|reply| directory::deleted(reply)).await.is_ok(),
                None => false,
            };
            if !gone {
                log::info!("ews calendar: an unsent meeting answer stayed in Drafts");
            }
        }
        Ok(())
    }

    /// The occurrence of `op`'s series that falls when `op` says, and its version: the
    /// occurrences of the series' calendar around then that share the series' `UID`, the one
    /// whose time (as the series has it) is nearest. `None` when there is none. The series must
    /// still be the version the change was made to (or one this run made of it).
    async fn find_occurrence(&mut self, op: &EventOp, pushing: &Pushing<'_>) -> Result<Option<(String, String)>, Asked> {
        if op.occurrence == 0 {
            return Ok(None);
        }
        let get = directory::get_uid(&op.series);
        let (uid, series_key) = match self.ask(&get, &|reply| directory::read_uid(reply)).await {
            Ok(found) => found,
            Err(Asked::Code(ResponseCode::ItemNotFound)) => return Ok(None),
            Err(other) => return Err(other),
        };
        // Made to the version before this run's own change: only the very version that change
        // left will do; one this run couldn't read is tried again later.
        let ours = pushing.before.get(&op.series).is_some_and(|before| *before == op.change_key);
        if op.change_key.is_empty() || (series_key != op.change_key && !ours) {
            return Err(Asked::Code(ResponseCode::ChangeKeyRequired));
        }
        if series_key != op.change_key {
            match pushing.after.get(&op.series).map(String::as_str) {
                Some("") | None => return Err(Asked::Bad),
                Some(left) if left != series_key => return Err(Asked::Code(ResponseCode::ChangeKeyRequired)),
                Some(_) => {}
            }
        }
        if uid.is_empty() {
            return Ok(None);
        }
        let (from, to) = (op.occurrence.saturating_sub(mailcraft_time::DAY), op.occurrence.saturating_add(mailcraft_time::DAY));
        let find = directory::FindItems::new(&op.calendar, 0, directory::MAX_PAGE).in_mailbox(pushing.mailbox).view(from, to);
        // (In another mailbox's calendar, plain, as its read is: a server may answer a view
        // there that asks for more with an empty page, which would be taken for "no such day".
        // The items are read whole below either way.)
        let find = if pushing.mailbox.is_empty() { find } else { find.plain() };
        let page = self.ask(&find.element(), &|reply| find.answer(reply)).await?;
        let listed_whole = page.last && page.items.len() >= page.listed;
        // The occurrences of the series there, read whole: one that was moved is known by its
        // original time, which only `GetItem` gives.
        let ids: Vec<String> = page.items.into_iter().filter(|item| item.uid == uid || item.uid.is_empty()).map(|item| item.id).collect();
        // (One day of one series, from one page, within a room of its own. A lookup the room cut
        // short may have missed the very occurrence: nothing is picked from it, it is tried later.)
        let mut room = EventsRoom::new();
        let (items, read_whole, _) = self.read_whole(&ids, &mut room, &[], &[], &mut Vec::new(), &|_| true, &mut Vec::new(), &mut Vec::new()).await?;
        if room.spent() {
            return Err(Asked::Bad);
        }
        match nearest_occurrence(&items, &uid, op.occurrence) {
            Some(found) => Ok(Some(found)),
            None if listed_whole && read_whole => Ok(None),
            // (Not looked for in full: not taken for gone, and tried again later.)
            None => Err(Asked::Bad),
        }
    }

    /// Carry out a contact `op`: what became of it, and what stopped the run, if something did.
    async fn push_contact(&mut self, op: &ContactOp, mailbox: &str) -> (ContactOutcome, Option<Stop>) {
        let outcome = ContactOutcome { op: op.clone(), ..Default::default() };
        match self.push_contact_one(op, mailbox).await {
            Ok((id, key)) => {
                let mut outcome = ContactOutcome { result: ContactResult::Done, ..outcome };
                // (A create whose answer said nothing of an id stays Done without one: the
                // mailbox marks it unconfirmed and a later whole list finds it again or says the
                // server didn't make it. It is never sent again in the meantime.)
                if !id.is_empty() {
                    outcome.remote = id;
                }
                outcome.change_key = key;
                (outcome, None)
            }
            Err(Asked::Stop(stop)) => (refusal_contact(outcome, Asked::Stop(stop.clone())), Some(stop)),
            Err(asked) => (refusal_contact(outcome, asked), None),
        }
    }

    /// [`Run::push_contact`]'s work: the server's id and version of the contact, when there is
    /// one. Nothing is changed or deleted but the version the change was made to: one without a
    /// version to name would overwrite whatever the server has now.
    async fn push_contact_one(&mut self, op: &ContactOp, mailbox: &str) -> Result<(String, String), Asked> {
        // Whose mailbox the folder stands in: the one the folder's owner names, else the run's.
        let holder = op.owner.address().unwrap_or(mailbox);
        match op.kind {
            ContactChangeKind::Create => {
                let element = directory::create_contact(&op.folder, holder, &op.values);
                self.ask_once(&element, &|reply| directory::answered(reply)).await.map(|found| found.unwrap_or_default())
            }
            ContactChangeKind::Change => {
                if op.remote.trim().is_empty() {
                    return Err(Asked::Code(ResponseCode::Other(NOT_KNOWN_CONTACT.to_owned())));
                }
                // Notes kept here only in part (cut, or too long to read) are never written back
                // over what the server has whole; one that can't be asked about isn't either.
                if op.fields.contains(&ContactField::Notes) {
                    let get = directory::get_notes(&op.remote);
                    if let Some(why) = self.ask(&get, &|reply| directory::read_kept(reply, true, false)).await? {
                        return Err(Asked::Code(ResponseCode::Other(why.to_owned())));
                    }
                }
                let element = directory::update_contact(&op.fields, &op.values, &op.remote, &op.values.change_key)
                    .ok_or(Asked::Code(ResponseCode::ChangeKeyRequired))?;
                self.ask_once(&element, &|reply| directory::saved(reply, "UpdateItem")).await
            }
            ContactChangeKind::Delete => {
                if op.remote.trim().is_empty() {
                    return Err(Asked::Code(ResponseCode::Other(NOT_KNOWN_CONTACT.to_owned())));
                }
                let element =
                    directory::delete_item(&op.remote, &op.values.change_key, false, false).ok_or(Asked::Code(ResponseCode::ChangeKeyRequired))?;
                self.ask_once(&element, &|reply| directory::deleted(reply)).await.map(|()| (String::new(), String::new()))
            }
        }
    }
}

/// What the changes of one run share: the zone, whose the appointments are, the mailbox they are
/// in, and the version each series had before this run changed it.
struct Pushing<'a> {
    zone: &'a str,
    owner: &'a mailcraft_model::Address,
    mailbox: &'a str,
    /// The version a series had before this run's own change to it, by the series' id.
    before: std::collections::HashMap<String, String>,
    /// The version this run's latest change to a series left it (empty: not read).
    after: std::collections::HashMap<String, String>,
}

/// How many of the picked public folders are calendars, as far as a run reads them.
fn picked_calendars(request: &mailcraft_model::sync::EwsDirectoryRequest) -> usize {
    request.public.iter().take(mailcraft_model::MAX_PUBLIC_FOLDERS).filter(|p| p.kind == mailcraft_model::PublicFolderKind::Calendar).count()
}

/// Carry confirmed removals into a held download: the copy standing here of the series leaves
/// with the room it held, and `gone` carries the word. The occurrences linked to the series go
/// with it: left linked, the merge would recover the series from one of them and skip the
/// removal (#1270 review, round 30).
fn apply_gone(old: &mut EventsDownload, said: &[String], room: &mut EventsRoom) {
    for id in said {
        let leaving: Vec<RemoteEvent> = old.events.iter().filter(|held| held.id == *id || held.series == *id).cloned().collect();
        if !leaving.is_empty() {
            old.events.retain(|held| held.id != *id && held.series != *id);
            room.give_back(&leaving);
        }
        if !old.gone.iter().any(|kept| kept == id) {
            old.gone.push(id.clone());
        }
    }
}

/// Take in what one `GetItem` answer brought for `ids`, as far as `room` lets: whether every one
/// of them was read and kept.
fn took(
    ids: &[String],
    items: Vec<directory::Got>,
    out: &mut Vec<RemoteEvent>,
    gone: &mut Vec<String>,
    answered: &mut Vec<String>,
    said_gone: &mut Vec<String>,
    changed_kind: &mut Vec<String>,
    room: &mut EventsRoom,
    by_name: &[String],
    expected: &[String],
    wanted: &dyn Fn(&RemoteEvent) -> bool,
) -> bool {
    let mut whole = true;
    // (Once the room refused one copy, this batch is through for copying: what comes after it
    // is still read for what it says — an item the server no longer has, or one the caller
    // clears its own removal with — but no further copy is taken (#1270 review).)
    let mut refused = false;
    for (id, item) in ids.iter().zip(items) {
        match item {
            directory::Got::Item(event) => {
                if !wanted(&event) {
                    // (A series the read expected — asked by name or named by the listing —
                    // that came back as something it isn't any more, an out-of-window single,
                    // is a kind the merge cannot see: a recurring series is never removed for
                    // standing outside the stretch, so the read says the server no longer has
                    // it as a series and the cached occurrences go with it (#1270 review).)
                    if event.kind != RemoteEventKind::SeriesMaster && expected.iter().any(|k| k == id) {
                        changed_kind.push(id.clone());
                        // (The same word the caller's `gone` gets from this vector — carried into
                        // the sink that crosses a stop too: a later request can end the read
                        // before the caller ever merges this batch, and the kind the server
                        // reported then must not be lost with it (#1270 review round 36). The
                        // retirement supersedes every earlier answer for the id; a wanted answer
                        // behind this one — here or in a later batch — puts it back
                        // (#1270 review round 38).)
                        answered.retain(|found| found != id);
                        if !said_gone.iter().any(|said| said == id) {
                            said_gone.push(id.clone());
                        }
                    }
                    continue;
                }
                // (The server has this appointment, whether or not this run still has room for
                // the copy: a caller that asked because it holds the id clears its own removal
                // from this answer even where the copy doesn't fit (#1270 review).)
                answered.push(id.clone());
                if refused {
                    continue;
                }
                if !room.spend(&event) {
                    // (The run has read enough: this and the rest are not kept.)
                    whole = false;
                    refused = true;
                    continue;
                }
                out.push(*event);
            }
            directory::Got::Gone => {
                // (A listed item that isn't there anymore means the listing shifted: the read
                // isn't whole. One asked about by name — a series the engine still holds — is
                // accounted for by the `gone` entry itself: saying it goes is a whole answer
                // (#1270 review).)
                if !by_name.iter().any(|k| k == id) {
                    whole = false;
                } else {
                    // (A by-name "not found" is the server's own word about an id the caller
                    // holds, recorded right here: a later request that stops the read takes the
                    // trial answers with it, and a caller that carries a held download across
                    // that boundary keeps this one (#1270 review round 30). It supersedes any
                    // earlier word that the id stands (#1270 review round 38).)
                    answered.retain(|found| found != id);
                    said_gone.push(id.clone());
                }
                gone.push(id.clone());
            }
            directory::Got::Failed => whole = false,
        }
    }
    whole
}

/// Cut `download` to what a download is taken with: one cut is not whole, so nothing cut is
/// taken for gone.
fn cap_download(download: &mut EventsDownload) {
    if download.events.len() > mailcraft_model::remote::MAX_EVENTS {
        download.complete = false;
        download.events.truncate(mailcraft_model::remote::MAX_EVENTS);
    }
}

/// Whether a change done leaves a series that is still there another version: a change or an
/// answer to it or one of its days, or one of its days deleted.
fn changes_series(op: &EventOp) -> bool {
    match op.kind {
        EventChangeKind::Update | EventChangeKind::Respond => true,
        EventChangeKind::Delete => op.of_occurrence(),
        EventChangeKind::Create | EventChangeKind::Forward => false,
    }
}

/// What a change to an item the server's id of isn't known here says.
const NOT_KNOWN: &str = "the server's copy of this event is not known here";
/// The same for a contact.
const NOT_KNOWN_CONTACT: &str = "the server's copy of this contact is not known here";

/// How near to the time it is asked for by an occurrence has to be to be the one (seconds): a
/// timed one to the minute and a half, a whole-day one within half a day (it is named by its day).
const NEAR: i64 = 90;
const NEAR_DAY: i64 = 12 * 3_600 - 1;

/// The reasons this program gives itself for not making a change ([`refusal`], [`refusal_contact`]).
const OWN_REASONS: [&str; 7] = [
    NOT_KNOWN,
    directory::UNKEPT_REPEAT,
    NOT_KNOWN_CONTACT,
    CANT_LOOK,
    "its notes on the server are longer than are kept here",
    "it has more people invited than are kept here",
    "somebody invited has no address that can be written back from here",
];

/// What a new event tried before says when the server never could be asked whether it has it.
const CANT_LOOK: &str = "the server can't say whether it has this event already";

/// How many times a new event is tried again while the server won't be asked for it by its mark,
/// before the owner is told it stays here only.
const LOOK_TRIES: u32 = 5;

/// What a change to an item that was changed on the server since it was read says.
const CHANGED_THERE: &str = "it was changed on the server meanwhile";

/// Among `items`, the occurrence of the series `uid` that the series has at `at`: by its original
/// time when it was moved, else its start.
fn nearest_occurrence(items: &[RemoteEvent], uid: &str, at: mailcraft_time::Timestamp) -> Option<(String, String)> {
    items
        .iter()
        .filter(|item| matches!(item.kind, RemoteEventKind::Occurrence | RemoteEventKind::Exception) && item.uid == uid)
        .filter_map(|item| {
            let off = item.original.unwrap_or(item.start).saturating_sub(at).saturating_abs();
            (off <= if item.all_day { NEAR_DAY } else { NEAR }).then_some((off, item))
        })
        .min_by_key(|(off, _)| *off)
        .map(|(_, item)| (item.id.clone(), item.change_key.clone()))
}

/// The outcome of a change the server didn't take, by why.
fn refusal(mut outcome: EventOutcome, asked: Asked) -> EventOutcome {
    let (result, error) = match asked {
        Asked::Code(ResponseCode::ItemNotFound | ResponseCode::FolderNotFound) => (EventResult::Gone, ""),
        Asked::Code(ResponseCode::AccessDenied) => (EventResult::Denied, ""),
        Asked::Code(
            ResponseCode::ServerBusy | ResponseCode::InternalServerError | ResponseCode::MailboxUnavailable | ResponseCode::TimeoutExpired,
        ) => (EventResult::Failed, "the server couldn't do it just now"),
        // Changed on the server since it was read: the server's version is kept, and the owner
        // told (the read that follows brings it).
        Asked::Code(ResponseCode::ChangeKeyRequired) => (EventResult::Refused, CHANGED_THERE),
        Asked::Code(ResponseCode::Other(code)) if code == "ErrorIrresolvableConflict" || code == "ErrorStaleObject" => {
            (EventResult::Refused, CHANGED_THERE)
        }
        // (A reason of this program's own, said as it is.)
        Asked::Code(ResponseCode::Other(why)) if OWN_REASONS.contains(&why.as_str()) => {
            outcome.result = EventResult::Refused;
            outcome.error = why;
            return outcome;
        }
        Asked::Code(_) => (EventResult::Refused, "the server won't do it"),
        Asked::Stop(Stop::Busy(seconds)) => {
            outcome.retry_after = Some(seconds.max(1));
            (EventResult::Failed, "")
        }
        Asked::Stop(Stop::Auth) => (EventResult::Failed, "the server turned the sign-in down"),
        Asked::Stop(Stop::Unreachable | Stop::Tls) => (EventResult::Failed, "the server couldn't be reached"),
        // (A change whose answer was lost may have been made: it is asked again only after a
        // read, which finds a new event by its mark.)
        _ => (EventResult::Failed, "the server's answer couldn't be used"),
    };
    outcome.result = result;
    outcome.error = error.to_owned();
    outcome
}

/// The outcome of a contact change the server didn't take, by why.
fn refusal_contact(mut outcome: ContactOutcome, asked: Asked) -> ContactOutcome {
    let (result, error) = match asked {
        Asked::Code(ResponseCode::ItemNotFound | ResponseCode::FolderNotFound) => (ContactResult::Gone, ""),
        Asked::Code(ResponseCode::AccessDenied) => (ContactResult::Denied, ""),
        Asked::Code(
            ResponseCode::ServerBusy | ResponseCode::InternalServerError | ResponseCode::MailboxUnavailable | ResponseCode::TimeoutExpired,
        ) => (ContactResult::Failed, "the server couldn't do it just now"),
        // Changed on the server since it was read: the server's version is kept, and the owner
        // told (the read that follows brings it).
        Asked::Code(ResponseCode::ChangeKeyRequired) => (ContactResult::Refused, CHANGED_THERE),
        Asked::Code(ResponseCode::Other(code)) if code == "ErrorIrresolvableConflict" || code == "ErrorStaleObject" => {
            (ContactResult::Refused, CHANGED_THERE)
        }
        // (A reason of this program's own, said as it is.)
        Asked::Code(ResponseCode::Other(why)) if OWN_REASONS.contains(&why.as_str()) => {
            outcome.result = ContactResult::Refused;
            outcome.error = why;
            return outcome;
        }
        Asked::Code(_) => (ContactResult::Refused, "the server won't do it"),
        Asked::Stop(Stop::Busy(seconds)) => {
            outcome.retry_after = Some(seconds.max(1));
            (ContactResult::Failed, "")
        }
        Asked::Stop(Stop::Auth) => (ContactResult::Failed, "the server turned the sign-in down"),
        // (A connection that died on a create may have died after the request went out: taken
        // like a lost answer, unnamed, waiting for a read. Only an asked-for create comes here
        // as a Stop; one the run never sent is failed at the call site, so it stays queued.)
        Asked::Stop(Stop::Unreachable | Stop::Tls) if matches!(outcome.op.kind, ContactChangeKind::Create) => (ContactResult::Done, ""),
        Asked::Stop(Stop::Unreachable | Stop::Tls) => (ContactResult::Failed, "the server couldn't be reached"),
        // (A create whose answer was lost may well have been made: it stays unnamed and waits
        // for a read, which finds it or says the server doesn't have it. A change tries again
        // with the version it had: gone by then, the server says so and its own version is kept.
        // A deletion tries again and a second no is just as good as the first.)
        Asked::Lost if matches!(outcome.op.kind, ContactChangeKind::Create) => (ContactResult::Done, ""),
        _ => (ContactResult::Failed, "the server's answer couldn't be used"),
    };
    outcome.result = result;
    outcome.error = error.to_owned();
    outcome
}

/// The name a contacts folder is shown under.
fn clean_book_name(name: &str) -> String {
    let name = name.chars().filter(|c| !c.is_control()).take(255).collect::<String>();
    if name.trim().is_empty() { MAIN_FOLDER_NAME.to_owned() } else { name }
}

/// The name a calendar is shown under.
fn clean_name(name: &str) -> String {
    let name = name.chars().filter(|c| !c.is_control()).take(255).collect::<String>();
    if name.trim().is_empty() { "Calendar".to_owned() } else { name }
}

/// An event from the fields an upload says.
fn event_from_fields(op: &EventOp) -> RemoteEvent {
    let fields = &op.fields;
    let (start, end, all_day) = fields.time.map_or((0, 0, false), |time| (time.start, time.end.max(time.start), time.all_day));
    let recurrence = fields.repeat.as_ref().and_then(|repeat| repeat.rule.clone());
    RemoteEvent {
        id: op.remote.clone(),
        token: op.token.clone(),
        title: fields.title.clone().unwrap_or_default(),
        location: fields.location.clone().unwrap_or_default(),
        description: fields.description.clone().unwrap_or_default(),
        start,
        end,
        all_day,
        show_as: fields.show_as.unwrap_or_default(),
        private: fields.private.unwrap_or(false),
        reminder_minutes: fields.reminder.as_ref().map(|reminder| reminder.minutes),
        recurrence,
        series_day: fields.repeat.as_ref().map(|repeat| repeat.first),
        attendees: fields.attendees.clone().unwrap_or_default(),
        categories: fields.categories.clone().unwrap_or_default(),
        importance: fields.importance.unwrap_or_default(),
        options: mailcraft_model::ResponseOptions {
            request_responses: fields.request_responses.unwrap_or(true),
            allow_proposals: fields.allow_proposals.unwrap_or(true),
        },
        ..RemoteEvent::default()
    }
}

/// `CreateItem` with a `ForwardItem` for a meeting sent on to other people, in the schema's order
/// (the people, then the item it forwards, then the note).
fn forward_item(id: &str, to: &[mailcraft_model::Address], comment: &str) -> Element {
    let recipients =
        to.iter().filter(|address| address.is_valid()).take(directory::MAX_FORWARD).fold(Element::new("t:ToRecipients"), |list, address| {
            let mut mailbox = Element::new("t:Mailbox");
            let name: String = address.name.chars().filter(|c| !c.is_control()).take(256).collect();
            if !name.trim().is_empty() {
                mailbox = mailbox.child(Element::new("t:Name").text(name.trim()));
            }
            list.child(mailbox.child(Element::new("t:EmailAddress").text(address.email.trim())))
        });
    let mut item = Element::new("t:ForwardItem").child(recipients).child(Element::new("t:ReferenceItemId").attr("Id", id));
    if !comment.trim().is_empty() {
        let note: String = comment.chars().filter(|c| *c == '\n' || !c.is_control()).take(2_000).collect();
        item = item.child(Element::new("t:NewBodyContent").attr("BodyType", "Text").text(&note));
    }
    Element::new("m:CreateItem").attr("MessageDisposition", "SendAndSaveCopy").child(Element::new("m:Items").child(item))
}

#[cfg(test)]
#[path = "directory_run_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "calendar_rules_tests.rs"]
mod rules_tests;

#[cfg(test)]
#[path = "contact_notes_tests.rs"]
mod contact_notes_tests;
