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

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::AtomicBool;

use mailcraft_model::contact_sync::{
    ContactChangeKind, ContactField, ContactOp, ContactOutcome, ContactResult, ContactsUploaded, FolderOwner, MAIN_FOLDER_NAME, RemoteContactFolder,
};
use mailcraft_model::remote::{
    CalendarsDownload, ContactsDownload, EventChangeKind, EventOp, EventOutcome, EventResult, EventsDownload, EventsUploaded, RemoteCalendar,
    RemoteContact, RemoteEvent, RemoteEventKind,
};
use mailcraft_model::sync::EwsFolderState;

use crate::client::Client;
use crate::directory::{self, Answer};
use crate::error::{Error, ResponseCode};
use crate::folder::{DistinguishedFolder, FindFolder, FolderId, FolderInfo, GetFolder};
use crate::http::HttpExchange;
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

/// The contacts this run created, by the book they were pushed into (empty: the run's main
/// book): a create the server confirmed names an id the mailbox holds now, though its snapshot
/// at request time held nothing of it — the omission checks ask about it like about a held
/// contact (#1270 review round 26).
fn created_contacts(out: &mailcraft_model::sync::EwsDirectoryResult) -> Vec<(String, String)> {
    let Some(uploaded) = &out.contacts_uploaded else { return Vec::new() };
    uploaded
        .outcomes
        .iter()
        // (Only the account's own books: a shared book's main folder is named by the empty id too,
        // and the run reads the own book by that name (#3093 review).)
        .filter(|o| o.op.kind == ContactChangeKind::Create && o.op.owner.is_own() && o.result == ContactResult::Done && !o.remote.trim().is_empty())
        .map(|o| (o.op.folder.trim().to_owned(), o.remote.trim().to_owned()))
        .collect()
}

/// How many contacts a listing of several pages confirms one by one: the contacts it leaves out
/// while the first pass saw them, the run brought them, or the mailbox is said to hold them. A
/// stable book names none; a server that moved more than this between the reads waits for the
/// next run (#1270 review).
const MAX_GONE_CONFIRMED: usize = 1_000;

/// The bytes of raw listed ids one book's walk may keep for its seam checks: pages whose rows
/// all carry a maximal id would otherwise have the walk hold a hundred MiB of strings while it
/// keeps no contact at all. Past the budget the walk goes on reading within the other caps, but
/// its word about the listing's steadiness is withheld and the book stays incomplete
/// (#1270 review round 32).
const MAX_RAW_LISTING_BYTES: usize = 1 << 20;

/// The window's `step`-th turn over the confirmations' candidates: at most
/// [`MAX_GONE_CONFIRMED`] of them, starting where the last window left off — a prefix of
/// candidates that all answer the same way can't spend every refresh's lookups while a
/// deletion behind them waits unseen (#1270 review rounds 20 and 40).
fn rotate_window(candidates: &[(String, String)], step: u64) -> Vec<(String, String)> {
    let n = candidates.len();
    if n == 0 {
        return Vec::new();
    }
    let take = n.min(MAX_GONE_CONFIRMED);
    let span = u64::try_from(n).unwrap_or(u64::MAX);
    let off = usize::try_from(step.rem_euclid(span)).unwrap_or(0);
    candidates.iter().cycle().skip(off).take(take).cloned().collect()
}

/// What one run may hold of the contacts it reads: their number across all its folders, and
/// the bytes of everything kept of them together. What a broken or hostile server can make a run read, it
/// would otherwise make it hold; a person's own address books stay far below this. Once a
/// budget is spent, what is left is not read and no folder's list is taken as whole.
const MAX_CONTACTS_RUN: usize = 10_000;
const MAX_CONTACT_BYTES_RUN: usize = 32 * 1024 * 1024;

/// A book read whole but for the confirmation of the held ids its listing leaves out.
struct BookRead {
    contacts: Vec<RemoteContact>,
    /// Whether the book is whole as far as the read goes; false while a confirmation is to come.
    whole: bool,
    gone: Vec<String>,
    pending: Option<Pending>,
    /// Whether the room for contacts ended the read before every listed contact was in.
    cut: bool,
    /// [`BookLeft::short`].
    short: bool,
    /// The server answered about its contacts: not when none of those listed came in, when its
    /// list may have passed one over ([`Run::list_book_paged`]), nor when an empty list isn't known
    /// to be all there is.
    read: bool,
}

/// What a book's read left to do once it is among the run's downloads.
pub(crate) struct BookLeft {
    /// Where its download stands in the result, and the confirmation it still has to ask.
    pub(crate) pending: Option<(usize, Pending)>,
    /// Whether the room for contacts ended the read before every listed contact was in.
    pub(crate) cut: bool,
    /// Whether something else kept one out: a contact that couldn't be read, or a list that wasn't
    /// whole. Not that the list was too long to check all of it for a shift: every contact it named
    /// is in, and each run would say the same.
    pub(crate) short: bool,
}

/// What a book's confirmation has still to ask: the held ids its multi-page listing left out, the
/// head of its window, and whether the read was whole before the confirmation.
pub(crate) struct Pending {
    candidates: Vec<(String, String)>,
    cursor: u64,
    whole: bool,
    /// [`BookRead::read`].
    read: bool,
    /// Where the book was at on the server before it was read: its position once it is whole.
    delta: String,
}

/// What a book's confirmation brought.
struct Confirmed {
    contacts: Vec<RemoteContact>,
    gone: Vec<String>,
    walked: u32,
    /// Whether every candidate was asked and answered.
    settled: bool,
    /// Whether the room for contacts left out one it was answered with.
    full: bool,
    /// Whether one that was asked for couldn't be read: not one put off to a later refresh.
    short: bool,
}

impl Confirmed {
    /// A confirmation that settled nothing: no copies, no removals, and the book isn't whole.
    fn unsettled(walked: u32) -> Confirmed {
        Confirmed { contacts: Vec::new(), gone: Vec::new(), walked, settled: false, full: false, short: true }
    }

    /// Take the confirmation into the book's download: its copies and removals ride in the book
    /// (an id already said gone is said once), its window's head moves on, and the book is whole
    /// when the read was and every candidate was answered: only then it is at `delta`, where the
    /// server had it before the read.
    fn apply_to(self, download: &mut ContactsDownload, whole_before: bool, delta: String) {
        download.contacts.extend(self.contacts);
        for id in self.gone {
            if !download.gone.iter().any(|said| said == &id) {
                download.gone.push(id);
            }
        }
        download.confirm_walked = self.walked;
        download.complete = whole_before && self.settled;
        if download.complete {
            download.delta = delta;
        }
    }
}

/// What a folder's changes came to ([`Run::changes_since`]): the state gone through to, whether
/// anything had changed, and whether that is where the folder is at now.
struct Since {
    state: String,
    changed: bool,
    reached: bool,
}

/// What a run still has room for, spent as contacts come in.
#[derive(Clone, Copy)]
pub(crate) struct ContactsRoom {
    contacts: usize,
    bytes: usize,
}

impl ContactsRoom {
    pub(crate) fn new() -> ContactsRoom {
        ContactsRoom { contacts: MAX_CONTACTS_RUN, bytes: MAX_CONTACT_BYTES_RUN }
    }

    /// What a run may hold of the public folders' address books shown, whatever the account's own
    /// took ([`PUBLIC_SHARE`]).
    pub(crate) fn of_public() -> ContactsRoom {
        ContactsRoom {
            contacts: MAX_CONTACTS_RUN.checked_div(PUBLIC_SHARE).unwrap_or(0),
            bytes: MAX_CONTACT_BYTES_RUN.checked_div(PUBLIC_SHARE).unwrap_or(0),
        }
    }

    /// What one of `books` reads may take of what is left.
    pub(crate) fn share(&self, books: usize) -> ContactsRoom {
        let books = books.max(1);
        ContactsRoom { contacts: self.contacts.checked_div(books).unwrap_or(0), bytes: self.bytes.checked_div(books).unwrap_or(0) }
    }

    /// Take over what `other` has left, now that nothing more is read into it.
    fn add_left(&mut self, other: &ContactsRoom) {
        self.contacts = self.contacts.saturating_add(other.contacts);
        self.bytes = self.bytes.saturating_add(other.bytes);
    }

    /// Take what a read with the share `before` of this room used of it: `after` is what it left.
    pub(crate) fn take(&mut self, before: &ContactsRoom, after: &ContactsRoom) {
        self.contacts = self.contacts.saturating_sub(before.contacts.saturating_sub(after.contacts));
        self.bytes = self.bytes.saturating_sub(before.bytes.saturating_sub(after.bytes));
    }

    /// Whether this room has more of either than `other` had.
    pub(crate) fn has_more_than(&self, other: &ContactsRoom) -> bool {
        self.contacts > other.contacts || self.bytes > other.bytes
    }

    /// A room of exact parts, for tests that need the run to run out at a known contact.
    #[cfg(test)]
    pub(crate) fn sized(contacts: usize, bytes: usize) -> ContactsRoom {
        ContactsRoom { contacts, bytes }
    }

    /// Take one contact's room: false when the run has read enough — then the room is spent
    /// whole, so that nothing more is read in this run — or when this one copy outgrows the
    /// bytes left, which leaves the budget available to smaller copies.
    fn spend(&mut self, contact: &RemoteContact) -> bool {
        let bytes = kept_bytes(contact);
        if self.contacts == 0 {
            return false;
        }
        if bytes > self.bytes {
            // (A copy bigger than the bytes left says nothing about the room itself: this read
            // stops keeping here, but the slots stay. A later confirmation that carries a
            // contact gone frees bytes, and the next book is to find them — not a slot count
            // erased by a refusal that erased nothing (#1270 review round 36).)
            return false;
        }
        self.contacts = self.contacts.saturating_sub(1);
        self.bytes = self.bytes.saturating_sub(bytes);
        true
    }

    /// Whether no contact at all fits any more: none may be taken, or no room is left for the
    /// smallest one.
    pub(crate) fn spent(&self) -> bool {
        self.contacts == 0 || self.bytes < kept_bytes(&RemoteContact::default())
    }
}
/// The bytes a contact holds: every string kept of it, each with what a string itself takes.
fn kept_bytes(c: &RemoteContact) -> usize {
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
/// The picked public calendars, read last, have what the account's own left of that and a quarter
/// of it beside: picking one takes no room from the own ones, full own ones leave them some, and a
/// run is bounded all the same (#3184 review). The public address books have the same of what a run
/// may hold of contacts.
const PUBLIC_SHARE: usize = 4;

/// What a run still has room for, spent as events come in.
#[derive(Clone, Copy)]
pub(crate) struct EventsRoom {
    events: usize,
    bytes: usize,
    /// An event didn't fit: nothing more is taken until room is handed back. (What is left is
    /// still counted, for the reads that come after.)
    full: bool,
}

impl EventsRoom {
    pub(crate) fn new() -> EventsRoom {
        EventsRoom { events: MAX_EVENTS_RUN, bytes: MAX_EVENT_BYTES_RUN, full: false }
    }

    /// The tests' room: exactly `events` events and `bytes` bytes, nothing kept back.
    #[cfg(test)]
    pub(crate) fn for_tests(events: usize, bytes: usize) -> EventsRoom {
        EventsRoom { events, bytes, ..EventsRoom::new() }
    }

    /// What a run may hold of the picked public calendars, whatever the account's own took.
    pub(crate) fn of_public() -> EventsRoom {
        EventsRoom {
            events: MAX_EVENTS_RUN.checked_div(PUBLIC_SHARE).unwrap_or(0),
            bytes: MAX_EVENT_BYTES_RUN.checked_div(PUBLIC_SHARE).unwrap_or(0),
            full: false,
        }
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

    /// Take over what `other` has left, now that nothing more is read into it.
    fn add_left(&mut self, other: &EventsRoom) {
        self.events = self.events.saturating_add(other.events);
        self.bytes = self.bytes.saturating_add(other.bytes);
    }

    /// Take the room of events read with a share of this one.
    pub(crate) fn take(&mut self, events: &[RemoteEvent]) {
        self.events = self.events.saturating_sub(events.len());
        self.bytes = events.iter().map(event_bytes).fold(self.bytes, usize::saturating_sub);
    }

    /// Take one event's room: false when the run has read enough, and then the room is spent
    /// whole, so that nothing more is read in this run.
    fn spend(&mut self, event: &RemoteEvent) -> bool {
        if self.full || self.events == 0 || !self.spend_bytes(event_bytes(event)) {
            self.full = true;
            return false;
        }
        self.events = self.events.saturating_sub(1);
        true
    }

    /// Take `bytes` more of what is kept of events already taken: false when they don't fit,
    /// and then the room is spent whole.
    fn spend_bytes(&mut self, bytes: usize) -> bool {
        if bytes > self.bytes {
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
        if self.events == 0 || bytes > self.bytes {
            // (Cut for want of room, as a refused `spend` is: the calendar is read again with
            // what the run has left (CodeRabbit on #3243).)
            self.full = true;
            return false;
        }
        self.events = self.events.saturating_sub(1);
        self.bytes = self.bytes.saturating_sub(bytes);
        true
    }

    /// Whether no event at all fits any more: none may be taken, or no room is left for the
    /// smallest one.
    pub(crate) fn spent(&self) -> bool {
        self.full || self.events == 0 || self.bytes < event_bytes(&RemoteEvent::default())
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
    sync_directory_after(client, exchange, request, cancel, wait, false).await
}

/// [`sync_directory`] after a part of the same run whose requests the server answered (`answered`,
/// the mail's): the sign-in was taken already, and a refusal only the public folders' hierarchy
/// gives is the listing's alone (CodeRabbit on #1270).
pub(crate) async fn sync_directory_after<E: HttpExchange>(
    client: &Client,
    exchange: &E,
    request: &mailcraft_model::sync::EwsDirectoryRequest,
    cancel: &AtomicBool,
    wait: &mut dyn FnMut(u32) -> bool,
    answered: bool,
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
        answered,
        sends: 0,
        send_cap: usize::MAX,
        route: None,
        routes: Default::default(),
        rows_at_a_time: crate::run::ONE_AT_A_TIME,
        confirm_at_a_time: crate::run::CONFIRM_ONE_AT_A_TIME,
        stopped_with_hole: false,
        book_stood: Vec::new(),
        page: crate::run::PAGE,
        page_said: false,
        waits: 0,
        store: crate::folder::Store::Primary,
        on_screen: &crate::run::no_folder,
    };
    let mut out = mailcraft_model::sync::EwsDirectoryResult {
        account: request.account,
        email: request.email.clone(),
        url: request.url.clone(),
        username: request.username.clone(),
        public_selection: request.public_selection,
        turn: request.turn,
        ..Default::default()
    };
    if let Err(stop) = run.directory(request, &mut out).await {
        // (A run stopped part way through the calendars lists only some of them: none is taken
        // for gone — `read_calendars` says so itself. One that stopped after them, in the address
        // books or the public folders' hierarchy, leaves the inventory of calendars as it was
        // read, CodeRabbit on #1270. Public calendars picked may not have been come to.)
        crate::public_run::picks_unread(request, &mut out);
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
        self.directory_within(request, out, &mut EventsRoom::new(), &mut EventsRoom::of_public(), &mut ContactsRoom::new()).await
    }

    /// [`Run::directory`], with the room there is for the events of the account's own calendars and,
    /// beside what those leave of it, for the picked public ones', and with the room for the
    /// contacts of the account's own address books.
    async fn directory_within(
        &mut self,
        request: &mailcraft_model::sync::EwsDirectoryRequest,
        out: &mut mailcraft_model::sync::EwsDirectoryResult,
        own_room: &mut EventsRoom,
        public_room: &mut EventsRoom,
        contacts_room: &mut ContactsRoom,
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
        // (The account's own calendars the capped list couldn't hold, by their ids: a picked
        // public folder may not stand for one of them either, listed here or not (#1270 review).)
        let mut own_unlisted: Vec<String> = Vec::new();
        // The account's calendars: a refused or changed item is then read as the server has it.
        if request.calendars {
            match self.read_calendars(request, mailbox, out, own_room, &mut own_unlisted).await {
                Ok(()) => {}
                Err(Asked::Stop(stop)) => return Err(Asked::Stop(stop)),
                Err(_) => out.errors.push("Couldn't read the calendars from the server".to_owned()),
            }
        }
        // The account's address books, the same way.
        if request.contacts {
            match self.read_contacts(request, mailbox, out, contacts_room).await {
                Ok(()) => {}
                Err(Asked::Stop(stop)) => return Err(Asked::Stop(stop)),
                Err(_) => out.errors.push("Couldn't read the contacts from the server".to_owned()),
            }
        }
        // The public folders' calendars and address books the owner picked, and their listing when
        // asked: the public folders belong to the account's own mailbox, never to one opened by address.
        if mailbox.is_none() {
            public_room.add_left(own_room);
            let mut public_contacts = ContactsRoom::of_public();
            public_contacts.add_left(contacts_room);
            self.public_folders(request, out, public_room, &mut public_contacts, &own_unlisted).await?;
        }
        Ok(())
    }

    /// Whether anything in `folder` changed since `state` (empty: from its start, when what it
    /// says of changes means nothing), and the state it is at now: every page of its changes is
    /// gone through, by their ids alone (#2594). An error when that can't be told.
    async fn changes_since(&mut self, folder: &str, state: &str) -> Result<Since, Asked> {
        let (mut state, mut changed) = (state.to_owned(), false);
        for _ in 0..MAX_PAGES {
            let op = directory::ChangesSince::new(folder, &state);
            let page = self.ask(&op.element(), &|reply| op.answer(reply)).await?;
            changed |= page.changes > 0;
            if page.state.len() > mailcraft_model::sync::MAX_EWS_STATE {
                break;
            }
            state = page.state;
            if page.last {
                return Ok(Since { state, changed, reached: true });
            }
        }
        // (More pages than are gone through at once, or a state too long to keep: where it is at
        // isn't known, only how far it was gone through.)
        Ok(Since { state, changed, reached: false })
    }

    /// Where the calendar or contacts folder `folder`, which its download names `name`, is at on
    /// the server, and whether anything in it changed: since `kept`, where it was read up to, when
    /// it is given. Without that it is read whatever changed, and only where it is at is wanted:
    /// asked from its place in `places`, where a run was told it was before, not by going through
    /// everything in it from the start each time (#3027 review). Where it is now goes into `now`
    /// for the next run. `None` when the server can't say.
    async fn where_at(
        &mut self,
        folder: &str,
        name: &str,
        kept: Option<&str>,
        places: &[EwsFolderState],
        now: &mut Vec<EwsFolderState>,
    ) -> Result<Option<(String, bool)>, Asked> {
        let place = places.iter().find(|place| place.folder == name).map_or("", |place| place.state.as_str());
        let (state, found) = match self.changes_since(folder, kept.unwrap_or(place)).await {
            Ok(since) => (since.state.clone(), since.reached.then_some((since.state, since.changed))),
            Err(Asked::Stop(stop)) => return Err(Asked::Stop(stop)),
            // (One it no longer knows, say: it isn't asked from there again.)
            Err(_) => (String::new(), None),
        };
        now.push(EwsFolderState { folder: name.to_owned(), state });
        Ok(found)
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
        let mut once = HashSet::new();
        let mut complete = false;
        let mut whole_so_far = deleted_told;
        let mut so_far = crate::folder::ListedSoFar::default();
        for _ in 0..MAX_PAGES {
            let mut find = FindFolder::new(DistinguishedFolder::MessageRoot, true, so_far.offset, 512);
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
            // (One the server listed that couldn't be read, or a page that doesn't say what it
            // holds: the list isn't whole, whatever the pages after it say.)
            let unread = page.holds_back(&mut so_far);
            // (A page begins with the folder the one before ended with: it is read once.)
            all.extend(
                page.folders
                    .into_iter()
                    .filter(|folder| folder.class.eq_ignore_ascii_case(class) && !deleted.contains(&folder.id) && once.insert(folder.id.clone())),
            );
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
        let mut whole = true;
        let mut so_far = crate::folder::ListedSoFar::default();
        for _ in 0..MAX_PAGES {
            let mut find = FindFolder::new(DistinguishedFolder::DeletedItems, true, so_far.offset, 512);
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
            // (One listed that couldn't be read may be one of them. The pages after are read all the
            // same: a calendar deleted is one the list of calendars must not show again.)
            whole &= !page.holds_back(&mut so_far);
            for folder in page.folders.into_iter().filter(|folder| folder.class.eq_ignore_ascii_case(class)) {
                if deleted.len() >= MAX_FOLDERS_LISTED && !deleted.contains(&folder.id) {
                    return Ok((deleted, false));
                }
                deleted.insert(folder.id);
            }
            if page.last || page.listed == 0 {
                return Ok((deleted, whole && page.last));
            }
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
        // The calendars the capped list leaves out, by their ids: a public pick may not stand
        // for one of them either (#1270 review).
        unlisted: &mut Vec<String>,
    ) -> Result<(), Asked> {
        let (default, folders, complete) = self.folders_of(DistinguishedFolder::Calendar, directory::CALENDAR_CLASS, mailbox).await?;
        // (The picked public calendars go into the same list after these, in places of their own:
        // picking one leaves none of the account's own out (#3184 review).)
        let places = mailcraft_model::remote::MAX_REMOTE_CALENDARS;
        unlisted.extend(folders.iter().skip(places).map(|folder| folder.id.as_str().to_owned()));
        let mut list = CalendarsDownload {
            account: request.account,
            email: request.email.clone(),
            complete: complete && folders.len() <= places,
            ..Default::default()
        };
        // (The stretch as asked for: a request's own check keeps it ordered and bounded.)
        let (from, to) = (request.from, request.to.max(request.from.saturating_add(1)));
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
                continue;
            }
            // Where the calendar is at on the server, asked before it is read, so that a change made
            // while it is read is found by the next run; and when nothing changed since the last
            // run read it, for a stretch that still stands for this one, it isn't read again
            // (#2594). A server that can't say reads it whole, as before, with nothing kept.
            let kept = request.calendar_states.iter().find(|kept| kept.calendar == remote_id && !kept.state.is_empty());
            let since = kept.map(|kept| kept.state.as_str());
            let synced = match self.where_at(folder.id.as_str(), &remote_id, since, &request.calendar_places, &mut out.calendar_places).await {
                Ok(synced) => synced,
                Err(stop) => {
                    list.complete = false;
                    out.calendars = Some(list);
                    return Err(stop);
                }
            };
            if let (Some(kept), Some((state, false))) = (kept, &synced)
                && kept.covers(from, to)
            {
                out.events.push(EventsDownload {
                    account: request.account,
                    email: request.email.clone(),
                    calendar: remote_id.clone(),
                    // (As one that is read says it, below.)
                    group: "My Calendars".to_owned(),
                    from,
                    to,
                    complete: true,
                    unchanged: true,
                    read_at: request.read_at,
                    ..Default::default()
                });
                // (Read for the stretch it was read for: a day on, it is read again. With where it
                // was asked from, which it stands on, #3027 review.)
                out.calendar_states.push(mailcraft_model::sync::EwsCalendarState { state: state.clone(), ..kept.clone() });
                out.calendars_unchanged_since.push(kept.clone());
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
                    download.read_at = request.read_at;
                    if let Some((state, _)) = synced.filter(|_| download.complete) {
                        out.calendar_states.push(mailcraft_model::sync::EwsCalendarState { calendar: remote_id.clone(), state, from, to });
                    }
                    // (The list above files these calendars' rows under the ordinary group, and
                    // the engine resolves a download by the group it names: an unlabelled one
                    // whose server id also stands under a picked public folder would join the
                    // read-only mirror (#1270 review round 21).)
                    download.group = "My Calendars".to_owned();
                    if !download.complete && room.spent() {
                        // (Cut short: the list is not taken as whole either.)
                        list.complete = false;
                    }
                    out.events.push(download);
                }
                Err(Asked::Stop(stop)) => {
                    list.complete = false;
                    out.calendars = Some(list);
                    return Err(Asked::Stop(stop));
                }
                // (One calendar that can't be read keeps what is here of it; the others are read.)
                Err(_) => {
                    list.complete = false;
                    out.errors.push("Couldn't read a calendar from the server".to_owned());
                }
            }
        }
        // (The list of calendars is short of whole when one was left unread or its download cut
        // short, both said above: a last read that spent the room whole changes nothing — every
        // calendar is listed, and its events keep their own flag (#1365 review).)
        out.calendars = Some(list);
        Ok(())
    }

    /// The account's contacts, folder by folder, into `out`, as far as `room` goes. A folder whose
    /// contacts can't be read is said and left as it is here; the others are read. No list says the
    /// whole mailbox was read — when the folders or a folder's contacts aren't whole, its downloads
    /// say so.
    async fn read_contacts(
        &mut self,
        request: &mailcraft_model::sync::EwsDirectoryRequest,
        mailbox: Option<&str>,
        out: &mut mailcraft_model::sync::EwsDirectoryResult,
        room: &mut ContactsRoom,
    ) -> Result<(), Asked> {
        let (default, folders, listed) = self.folders_of(DistinguishedFolder::Contacts, directory::CONTACTS_CLASS, mailbox).await?;
        // (More folders than one read keeps: which are missing is not known, so no folder's list
        // may remove contacts here.)
        let whole_books = listed && folders.len() <= mailcraft_model::contact_sync::MAX_CONTACT_FOLDERS;
        let mut listed_books: Vec<String> = Vec::new();
        let created = created_contacts(out);
        let books: Vec<&FolderInfo> = folders.iter().take(mailcraft_model::contact_sync::MAX_CONTACT_FOLDERS).collect();
        // (The books are read in the order the server lists them, one after another; what each
        // still has to confirm is asked once they are all read, below: only then is it known
        // which books have anything to ask, and the allowance goes to those.)
        let mut pending: Vec<(usize, usize, Pending)> = Vec::new();
        for (at, folder) in books.iter().enumerate() {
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
            // (Contacts this run made, by the book they went into: the mailbox holds them now,
            // though the request's snapshot predates them — they join each book's held ids for
            // the omission checks (#1270 review round 26).)
            let made: Vec<&str> = created.iter().filter(|(into, _)| *into == book.id).map(|(_, id)| id.as_str()).collect();
            match self.read_book_into(request, folder, book, mailbox, &made, room, out).await {
                Ok(left) => pending.extend(left.pending.map(|(download, work)| (download, at, work))),
                Err(Asked::Stop(stop)) => return Err(Asked::Stop(stop)),
                // (One folder that can't be read keeps what is here of it; the others are read.)
                Err(_) => out.errors.push("Couldn't read the contacts of a folder from the server".to_owned()),
            }
        }
        // (Which books there are is settled by the listing and the reads of the books, whatever
        // the confirmations come to: a stop in them leaves the inventory published, so a book that
        // is gone from the server is still reconciled.)
        if whole_books {
            // (The whole set of books, kept apart from what was read of them: a book the server
            // no longer lists is gone, and the merge may say so; a partial listing says nothing.)
            out.contact_listed = vec![mailcraft_model::sync::JmapContactPlace { owner: FolderOwner::Own, state: String::new(), books: listed_books }];
        }
        self.confirm_books(request, false, books.len(), pending, room, out, &mut BTreeSet::new(), &mut BTreeSet::new()).await
    }

    /// Read one book into `out`: `book` as the mailbox keeps it, and `made`, the contacts this run
    /// put into it. Its download says what came; what it still has to confirm, and whether the room
    /// cut it short, is the answer. A stop part way through leaves what was read of it in `out`, as
    /// an incomplete list; any other error leaves nothing of it there.
    pub(crate) async fn read_book_into(
        &mut self,
        request: &mailcraft_model::sync::EwsDirectoryRequest,
        folder: &FolderInfo,
        book: RemoteContactFolder,
        mailbox: Option<&str>,
        made: &[&str],
        room: &mut ContactsRoom,
        out: &mut mailcraft_model::sync::EwsDirectoryResult,
    ) -> Result<BookLeft, Asked> {
        let books = request.contact_held.as_ref();
        let mine = books.and_then(|books| books.iter().find(|b| b.book == book.id && b.public == (book.owner == FolderOwner::Public)));
        // (Where this book's confirmation window's head stood at the last refresh; the engine
        // carries it on for this book alone (#1270 review round 40).)
        let cursor = mine.map_or(0, |b| b.cursor);
        let held: Option<Vec<String>> = books.map(|_| {
            let mut ids: Vec<String> = mine.map(|b| b.ids.clone()).unwrap_or_default();
            for id in made {
                if !ids.iter().any(|h| h == id) {
                    ids.push((*id).to_owned());
                }
            }
            ids
        });
        let mut download = ContactsDownload {
            account: request.account,
            email: request.email.clone(),
            complete: false,
            folder: Some(book),
            read_at: request.read_at,
            ..Default::default()
        };
        if room.spent() {
            // (The run holds as many contacts as one run may: this folder is left unread, and an
            // unread list removes nothing here.)
            out.contacts.push(download);
            return Ok(BookLeft { pending: None, cut: true, short: false });
        }
        // As a calendar is (#2594): where the folder is at, asked before it is read; and when
        // nothing in it changed since it was last read, a list that changes nothing here (the
        // folder's name and rights are still taken from it). It stays at the position it was
        // asked from, though the server gives a new one with every answer: that is kept in the
        // mailbox, which would be another, to be saved, after each run that found nothing (#3027
        // review). (A public folder is read at every run.)
        let mut position = String::new();
        if let Some(book) = download.folder.as_ref().filter(|book| book.owner != FolderOwner::Public) {
            let kept = request.contact_states.iter().find(|kept| kept.folder == book.id && !kept.state.is_empty());
            let since = kept.map(|kept| kept.state.as_str());
            let synced = self.where_at(folder.id.as_str(), &book.id, since, &request.contact_places, &mut out.contact_places).await?;
            if let (Some(kept), Some((_, false))) = (kept, &synced) {
                // (With the position it was asked from: taken in only while the folder is still
                // there, #3027 review.)
                out.contacts_unchanged_since.push(kept.clone());
                download.delta = kept.state.clone();
                out.contacts.push(download);
                return Ok(BookLeft { pending: None, cut: false, short: false });
            }
            position = synced.map(|(state, _)| state).unwrap_or_default();
        }
        download.confirm_from = cursor;
        // (What a stop mid-book leaves behind: the fetches and removal words of this book,
        // published as an incomplete read before the stop goes on (#1270 review round 34).)
        let mut on_stop = Option::<(Vec<RemoteContact>, Vec<String>, u32)>::None;
        match self.read_book_part(folder, mailbox, room, held.as_deref(), cursor, &mut on_stop).await {
            Ok(read) => {
                // (One with a confirmation to come isn't read through until that is through too.)
                download.through = read.read && read.pending.is_none();
                // (Where the book is at is kept only with a whole list: one cut short is read
                // again next time, and one still to be confirmed has it once that settles it.)
                if read.whole {
                    download.delta = position.clone();
                }
                let pending = read.pending.map(|work| (out.contacts.len(), Pending { delta: position, ..work }));
                // (A book's own read says whether the book is whole, and the account's inventory
                // of books says which books there are: a capped inventory withholds the removal of
                // a book (`contact_listed`), not the deletions of a book that was read to its end
                // (#1270 review). A book with confirmations to come isn't whole until they are
                // in. Removals a confirmation read vouched for one by one ride along: the merge
                // takes these even while the book says it isn't whole.)
                (download.complete, download.contacts, download.gone) = (read.whole, read.contacts, read.gone);
                out.contacts.push(download);
                Ok(BookLeft { pending, cut: read.cut, short: read.short })
            }
            Err(Asked::Stop(stop)) => {
                if let Some((contacts, gone, walked)) = on_stop {
                    // (Never whole on a stop's strength; the merge takes its explicit removals and
                    // keeps its copies, and the listing removes nothing.)
                    (download.contacts, download.gone, download.confirm_walked) = (contacts, gone, walked);
                    out.contacts.push(download);
                }
                Err(Asked::Stop(stop))
            }
            Err(other) => Err(other),
        }
    }

    /// The confirmations of `count` books read, the account's own or the `public` ones: each of
    /// `pending` names its download in `out`, the book's place among the books and what it asks.
    ///
    /// The run's allowance may be smaller than the books are many: the books served first would take
    /// it every refresh, and the last ones would never be asked about. The books' cursors only ever
    /// grow, by what each refresh's confirmations answered, so their sum moves the first-served book
    /// on by as many as the last refresh served: the service goes round the books instead of
    /// stopping at the same ones. Only the confirmations go round; the books are read in an order
    /// of their own, so a large book served first can't push a smaller one out of the room. Each
    /// asks its fair share of what the allowance has left, at least two lookups — a deleted contact
    /// costs two, and a share of one could never move a window on — and what a book leaves unspent
    /// stays for the books after it. A book that holds nothing to confirm has no part in this at all.
    ///
    /// `cut` takes in the place of every book the room left a confirmed contact out of, `short` that of
    /// every one with a contact that couldn't be read.
    pub(crate) async fn confirm_books(
        &mut self,
        request: &mailcraft_model::sync::EwsDirectoryRequest,
        public: bool,
        count: usize,
        mut pending: Vec<(usize, usize, Pending)>,
        room: &mut ContactsRoom,
        out: &mut mailcraft_model::sync::EwsDirectoryResult,
        cut: &mut BTreeSet<usize>,
        short: &mut BTreeSet<usize>,
    ) -> Result<(), Asked> {
        let held = request.contact_held.iter().flatten().filter(|b| b.public == public);
        let first =
            held.fold(0u64, |sum, b| sum.saturating_add(b.cursor)).checked_rem(count as u64).map_or(0, |first| usize::try_from(first).unwrap_or(0));
        // (A book's place in the service order: the listed one `first` books on is served first.)
        pending.sort_by_key(|(_, at, _)| at.saturating_add(count).saturating_sub(first).checked_rem(count).unwrap_or(0));
        let mut waiting = pending.len();
        for (download_at, at, work) in pending {
            let allowance = self.confirm_at_a_time as usize;
            let fair = allowance.div_ceil(waiting.max(1));
            let share = if fair < 2 { allowance.min(2) } else { fair };
            waiting = waiting.saturating_sub(1);
            // (A public folder's requests go where its contacts are, as its read's did.)
            let book = out.contacts.get(download_at).and_then(|d| d.folder.as_ref());
            self.route = book.filter(|_| public).and_then(|f| self.routes.get(&f.id).cloned());
            let (confirmed, stopped) = self.confirm_part(&work, room, share).await;
            self.route = None;
            if confirmed.full {
                cut.insert(at);
            }
            if confirmed.short {
                short.insert(at);
            }
            if let Some(download) = out.contacts.get_mut(download_at) {
                confirmed.apply_to(download, work.whole, work.delta);
                download.through = work.read && stopped.is_none();
            }
            if let Some(stop) = stopped {
                return Err(stop);
            }
        }
        Ok(())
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
            let mut newer: BTreeSet<String> = BTreeSet::new();
            // (Series the server's own rows said it no longer has, or not as series in the
            // stretch, recorded as the answers come: a later request stopping the retry takes the
            // trial with it and these with it unless they stand apart (#1270 review round 30).)
            let mut confirmed_gone: BTreeSet<String> = BTreeSet::new();
            let held: HashSet<&str> = at
                .and_then(|at| out.events.get(at))
                .map(|old| {
                    let copies = old.events.iter().flat_map(|event| [event.id.as_str(), event.series.as_str()]).filter(|id| !id.is_empty());
                    copies.chain(old.gone.iter().map(String::as_str)).collect()
                })
                .unwrap_or_default();
            let read = self
                .read_events_answered(
                    &short.folder,
                    &short.calendar,
                    short.from,
                    short.to,
                    short.plain,
                    known,
                    &held,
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
                    let stands: Vec<String> = confirmed_gone.difference(&newer).cloned().collect();
                    match at.and_then(|at| out.events.get_mut(at)) {
                        Some(old) => {
                            old.gone.retain(|kept| !newer.contains(kept));
                            // (A removal the server's own row already confirmed about a by-name
                            // series stands on its own just as it does after a failed retry: the
                            // held copy leaves with its room and the download carries the word —
                            // the trial room is still thrown away with the retry, and the stop
                            // still goes up (#1270 review round 30) — only while nothing this
                            // retry answered for existence contradicts it: a series that a later
                            // answer brought back stands (#1270 review round 32).)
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
                    let stands: Vec<String> = confirmed_gone.difference(&newer).cloned().collect();
                    match at.and_then(|at| out.events.get_mut(at)) {
                        Some(old) => {
                            old.gone.retain(|kept| !newer.contains(kept));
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
                        old.gone.retain(|kept| !fresh.contains(kept.as_str()) && !newer.contains(kept));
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
                        if !fresh.contains(confirmed.as_str()) && !newer.contains(confirmed) && !download.gone.iter().any(|said| said == confirmed) {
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

    /// One contacts folder, read: its contacts, whether the folder's whole list of them is here,
    /// and the ids a row of the read vouched for as gone. A multi-page listing that leaves out
    /// held ids comes with the confirmation still to do ([`Pending`]), which asks for them by id
    /// once every book is read ([`Run::confirm_part`]).
    async fn read_book_part(
        &mut self,
        folder: &FolderInfo,
        mailbox: Option<&str>,
        room: &mut ContactsRoom,
        held: Option<&[String]>,
        cursor: u64,
        on_stop: &mut Option<(Vec<RemoteContact>, Vec<String>, u32)>,
    ) -> Result<BookRead, Asked> {
        // A list says only which contacts the folder has; each is then read whole.
        let (ids, listed, pages, unchecked, gap) = self.list_book_paged(folder, mailbox).await?;
        if room.spent() {
            // (The run has read enough: the listed contacts are left, and the list is not whole.)
            return Ok(BookRead { contacts: Vec::new(), whole: false, gone: Vec::new(), pending: None, cut: true, short: false, read: false });
        }
        // (What the fetches kept and said, ride-along for a stop: the main read's copies and its
        // gone rows move out here if a later request stops the book (#1270 review round 34).)
        let mut stop_contacts: Vec<RemoteContact> = Vec::new();
        let mut stop_gone: Vec<String> = Vec::new();
        let mut stood = Vec::new();
        let main = self.read_contacts_whole_reporting(&ids, room, false, false, &mut stop_gone, &mut stood, &mut stop_contacts, &mut 0u32).await;
        self.book_stood = stood;
        let (contacts, whole, cut, _hole, missing) = match main {
            Ok(read) => read,
            Err(Asked::Stop(stop)) => {
                // (The confirmation never ran: the window's head doesn't move (#1270 review
                // round 40).)
                *on_stop = Some((std::mem::take(&mut stop_contacts), std::mem::take(&mut stop_gone), 0));
                self.stopped_with_hole |= !listed && !unchecked;
                return Err(Asked::Stop(stop));
            }
            Err(other) => return Err(other),
        };
        let short = !cut && !(whole && (listed || unchecked));
        let mut whole = listed && whole;
        // (A listing of several pages agrees with itself at the seams alone: a contact deleted
        // while it was walked lets a later page start one entry early without breaking a seam,
        // and one moved in before an entry the walk hasn't reached is named by no page at all.
        // The contacts the mailbox is said to hold and this listing leaves out are asked for by
        // id before the book may speak of what is gone; a caller that doesn't say what the
        // mailbox holds gets no deletion authority from a listing of several pages
        // (#1270 review).)
        // (Rows this book's own answers said "no such contact" are named gone however whole
        // the rest of the read came out - the server's word about these ids (#1270 review
        // round 21).)
        let gone: Vec<String> = missing;
        // (Though some of those listed weren't read: a server that always refuses one, or answers
        // with others, would else hold back a lost new contact for good.)
        let read = (ids.is_empty() && (listed || unchecked)) || (!gap && !(contacts.is_empty() && gone.is_empty()));
        let mut pending = None;
        if pages > 1 {
            match held {
                None => whole = false,
                Some(held) => {
                    let named: std::collections::HashSet<&str> = ids.iter().map(|(id, _)| id.as_str()).collect();
                    let candidates: Vec<(String, String)> =
                        held.iter().filter(|id| !named.contains(id.as_str())).map(|id| (id.clone(), String::new())).collect();
                    // (Nothing left out: the listing settles it. Otherwise the book isn't whole
                    // until its confirmation says so.)
                    if !candidates.is_empty() {
                        pending = Some(Pending { candidates, cursor, whole, read, delta: String::new() });
                        whole = false;
                    }
                }
            }
        }
        Ok(BookRead { contacts, whole, gone, pending, cut, short, read })
    }

    /// The confirmation of a book's left-out held ids, asked by their own ids: what it brought,
    /// how far its window walked, and whether it settled the book — with the stop that ended it
    /// early, if one did. `share` is the lookups this book may ask of the run's confirmation
    /// allowance, whole: its batches and the one-at-a-time retries behind them draw on it alone,
    /// and what they spend leaves the allowance.
    async fn confirm_part(&mut self, work: &Pending, room: &mut ContactsRoom, share: usize) -> (Confirmed, Option<Asked>) {
        let mut stop_gone: Vec<String> = Vec::new();
        let mut stop_contacts: Vec<RemoteContact> = Vec::new();
        // (Every contact the server answered with, kept or not.)
        let mut stood: Vec<String> = Vec::new();
        let mut walked = 0u32;
        // (More candidates than one run confirms: the window asks at most `MAX_GONE_CONFIRMED`
        // of them, and it rotates with this book's own cursor - the ones the window leaves out
        // stay unverified, so the book isn't whole and says nothing else, and the next refresh
        // reaches behind this window (#1270 review rounds 20 and 40).)
        let mut asked = rotate_window(&work.candidates, work.cursor);
        // (The share counts lookups: a deleted contact costs two of them — its batch's row says
        // only "failed", and its own ask after that says "gone" — so the book asks for half as
        // many candidates as it has lookups. What the share leaves out rides in the left-over
        // window, and the rotation reaches it on a later refresh.)
        asked.truncate(share.div_ceil(2));
        let left_over = work.candidates.len() > asked.len();
        // (The share is a bound, not a hint: the book's batches and the one-at-a-time retries
        // behind them draw on it alone, and what they spend of it leaves the run's allowance. A
        // candidate the share can't reach stays unconfirmed and the window moves on to it
        // later.)
        let outer = self.confirm_at_a_time;
        let own = outer.min(u32::try_from(share).unwrap_or(u32::MAX));
        self.confirm_at_a_time = own;
        let answered =
            self.read_contacts_whole_reporting(&asked, room, true, false, &mut stop_gone, &mut stood, &mut stop_contacts, &mut walked).await;
        self.confirm_at_a_time = outer.saturating_sub(own.saturating_sub(self.confirm_at_a_time));
        match answered {
            Ok((found, found_whole, full, short, missing)) => {
                // (A candidate whose own answer came back as a body that fits is the server's
                // word about that candidate alone: it rides in the book even when a later
                // candidate's refusal, or a candidate the window left unasked, keeps the book
                // from being whole. One candidate's refusal says nothing about another's body,
                // and with the same replies the next refresh would else leave the held copy
                // stale for good (#1270 review round 40). Whole means every asked id was
                // answered: a body or the server's own "not found". Nothing else names an id
                // gone.)
                (Confirmed { contacts: found, gone: missing, walked, settled: found_whole && !left_over, full, short }, None)
            }
            Err(Asked::Stop(stop)) => {
                // (The stop takes nothing of this book with it: every removal word the
                // confirmation's decoded rows already said and every copy they brought ride
                // along, and the caller publishes them as the incomplete read they are - no
                // request goes out after the stop (#1270 review round 34). What the
                // confirmation walked rides along too: the next window heads where this one
                // stopped working (#1270 review round 40).)
                // (One the server answered with that isn't among those kept had no room: that is
                // still to be said (CodeRabbit on #3243).)
                let full = stood.iter().any(|id| !stop_contacts.iter().any(|kept| &kept.id == id));
                let short = std::mem::take(&mut self.stopped_with_hole);
                (Confirmed { contacts: stop_contacts, gone: stop_gone, walked, settled: false, full, short }, Some(Asked::Stop(stop)))
            }
            // (The reader folds every answer it can't use into a hole and a book that isn't whole;
            // an error that still comes out says nothing about the candidates: unsettled.)
            Err(_) => (Confirmed::unsettled(walked), None),
        }
    }

    /// One contacts folder read and confirmed whole in one go, with `confirm_share` lookups for
    /// the confirmation: its contacts, whether the folder's whole list of them is here, the ids
    /// a confirmation read vouched for one by one as gone, and how far this book's confirmation
    /// window walked.
    #[cfg(test)]
    async fn read_book(
        &mut self,
        folder: &FolderInfo,
        mailbox: Option<&str>,
        room: &mut ContactsRoom,
        held: Option<&[String]>,
        cursor: u64,
        confirm_share: usize,
        on_stop: &mut Option<(Vec<RemoteContact>, Vec<String>, u32)>,
    ) -> Result<(Vec<RemoteContact>, bool, Vec<String>, u32), Asked> {
        let mut read = self.read_book_part(folder, mailbox, room, held, cursor, on_stop).await?;
        let mut walked = 0;
        if let Some(work) = read.pending.take() {
            let (confirmed, stopped) = self.confirm_part(&work, room, confirm_share).await;
            walked = confirmed.walked;
            let mut download = ContactsDownload { contacts: read.contacts, gone: read.gone, ..Default::default() };
            confirmed.apply_to(&mut download, work.whole, String::new());
            (read.contacts, read.gone, read.whole) = (download.contacts, download.gone, download.complete);
            if let Some(stop) = stopped {
                *on_stop = Some((read.contacts, read.gone, walked));
                return Err(stop);
            }
        }
        Ok((read.contacts, read.whole, read.gone, walked))
    }

    /// Which contacts one folder has, in its listing order, and whether the list is whole.
    #[cfg(test)]
    pub(crate) async fn list_book(&mut self, folder: &FolderInfo, mailbox: Option<&str>) -> Result<(Vec<(String, String)>, bool), Asked> {
        let (ids, listed, ..) = self.list_book_paged(folder, mailbox).await?;
        Ok((ids, listed))
    }

    /// Which contacts one folder has, in its listing order, whether the list is whole, and in how
    /// many pages the listing was walked: a listing of one page can't have shifted between two
    /// requests, one of several only agrees with itself at the page seams (#1270 review). Then
    /// whether it is not whole only because it was too long to check all of it for a shift. Last,
    /// whether contacts the server has may have gone unnamed though the walk wasn't at its limit:
    /// the listing broke off before its end, moved between two pages or contradicts itself, on any
    /// page (CodeRabbit on #3093). A row that couldn't be read is no such gap, nor is a book longer
    /// than a run lists in contacts: every read of it says the same. A walk that spends its page
    /// allowance without a last page is only free of a gap when the count says it reached the end;
    /// entries counted past where it got to are one (CodeRabbit on #3093).
    pub(crate) async fn list_book_paged(
        &mut self,
        folder: &FolderInfo,
        mailbox: Option<&str>,
    ) -> Result<(Vec<(String, String)>, bool, usize, bool, bool), Asked> {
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
        let mut gap = false;
        // (Whether a page said it was the last, or the walk stepped past the end: without that
        // the walk ended by spending its page allowance, and only the count can say whether it
        // reached the book's end (CodeRabbit on #3093).)
        let mut ended = false;
        // (Rows the pages brought by the server's count, as of its last page: what that count is
        // held to when the walk ends without a last page.)
        let mut walked_all = 0u32;
        // (The entry a page ended with: each later page is asked for one entry back from where
        // the page before ended, so it must lead with exactly that entry. Leading with another
        // one - or with none - means the listing shifted between the two requests: a contact
        // deleted while the book was read lets its successor move up, and whoever moved up is
        // stepped over by the plain step ahead. A list walked over such a shift is not whole:
        // it could say a live contact the merge still holds is gone (#1365 review).)
        let mut back_to = Option::<String>::None;
        // (Whether the page before ended with an item nobody could name while the step back
        // overlapped it: the page after it can't be checked against anything (#1365 review).)
        let mut blind = false;
        // (Whether any page was such a one: only the count can still say that nothing was passed
        // over there.)
        let mut unmet = false;
        // (Every row id the pages named, distribution lists included: its reappearance away from
        // the step back shows the listing moved even though a distribution list stands in no
        // contact list the walk keeps (#1270 review round 28).)
        let mut raw_named: std::collections::HashSet<String> = std::collections::HashSet::new();
        // (What is left of the raw rows' byte budget: past it the repeat check keeps no row and
        // the book stays incomplete ([`MAX_RAW_LISTING_BYTES`], #1270 review round 32).)
        let mut raw_left = MAX_RAW_LISTING_BYTES;
        let mut unchecked = false;
        // (The total the first page with a readable one reported: a later page that reports no
        // count, or one that differs, can't make the count the walk checks the end against
        // unreadable or different - the first page's word stands, and a clash says the listing
        // itself moved (#1270 review round 28).)
        let mut reported = Option::<u32>::None;
        for _ in 0..MAX_PAGES {
            let find = directory::FindContacts::new(folder.id.as_str(), offset, directory::MAX_PAGE);
            let find = match mailbox {
                Some(address) => find.in_mailbox(address),
                None => find,
            };
            let page = match self.ask(&find.element(), &|reply| find.answer(reply)).await {
                Ok(page) => page,
                Err(e) => {
                    // (The pages before a stop had said by then that the list isn't whole, or left the
                    // next one nothing to be checked against: still to be said (CodeRabbit on #3243).)
                    self.stopped_with_hole = matches!(e, Asked::Stop(_)) && (capped || gap || blind);
                    return Err(e);
                }
            };
            pages = pages.saturating_add(1);
            // (A contact the server listed that couldn't be read: the list isn't whole.)
            capped |= page.ids.len() < page.contacts;
            // (A total the server said but that isn't a count, on any page: a later page's good
            // count doesn't make the listing whole again (#1270 review).)
            capped |= page.total_invalid;
            // (Nor can the walk be held against it: the book isn't read through (CodeRabbit on
            // #3093).)
            gap |= page.total_invalid;
            // (A page that carried neither an `Items` container nor a count lists nothing and
            // counts nothing: not the server's word that the book is empty, and no absence may
            // follow from its silence - told on every page, not only the last one: a middle page
            // that split its payload into two containers says so just as surely, and the parser
            // only marks the page it saw it on (#1270 review round 32, on every page
            // round 34).)
            gap |= page.payload_missing;
            // (The count the first page that said one reported is the one the end is held to:
            // a final page that says no total must not erase it, and two pages that say
            // different totals about one listing contradict each other as much as a page that
            // moved mid-walk does (#1270 review round 28).)
            if let Some(total) = page.total {
                match reported {
                    None => reported = Some(total),
                    Some(first) if first != total => gap = true,
                    _ => {}
                }
            }
            // (Against the raw first and last of each page: a distribution list ends one now and
            // then, and the step back re-lists it - the page after leads with it, not with a
            // contact, and only the raw ids tell a steady listing from a shifted one.)
            capped |= blind;
            unmet |= blind;
            gap |= back_to.as_ref().is_some_and(|last| page.first_listed.as_deref().is_none_or(|first| first != last));
            // (The id the page before ended with, kept for the row-by-row check below - `back_to`
            // goes on to carry this page's end for the next seam.)
            let seam = back_to.take();
            back_to = page.last_listed.clone();
            // (A repeat of any listed row away from the step back says the listing moved -
            // distribution lists included, since only the raw rows show their return
            // (#1270 review round 28).)
            for (row, raw) in page.raw.iter().enumerate() {
                let step_back = row == 0 && seam.as_deref() == Some(raw.as_str()) && page.first_listed.as_deref() == Some(raw.as_str());
                if raw_named.contains(raw) {
                    // (A row the walk already holds costs no byte of the budget - the seam's
                    // expected repeat least of all; only a repeat deeper in the page says the
                    // listing moved (#1270 review round 33).)
                    gap |= !step_back;
                    continue;
                }
                if raw.len() > raw_left {
                    // (The budget is spent: the row is read and the pages go on, but what the
                    // raw rows could say about the listing's steadiness is withheld (#1270
                    // review round 32).)
                    unchecked = true;
                    continue;
                }
                raw_named.insert(raw.clone());
                raw_left = raw_left.saturating_sub(raw.len());
            }
            for (row, contact) in page.ids.into_iter().enumerate() {
                // (An id the walk already holds: the only repeat that isn't a shift is the entry
                // the step back asked for again - the page's first, under the very id the page
                // before ended with. A repeat further inside the page says the listing moved
                // between the requests and somebody moved up, exactly the one the plain step
                // ahead steps over; the newer version's key stands, and the id counts toward the
                // cap once (#1270, #1365 reviews).)
                if let Some(&place) = at.get(&contact.0) {
                    gap |= !(row == 0 && seam.as_deref() == Some(contact.0.as_str()));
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
            // (More rows than the count says there are, distribution lists included as the count has
            // them: the listing contradicts itself, wherever the walk ends (CodeRabbit on #3093).)
            let walked = offset.saturating_add(u32::try_from(page.listed).unwrap_or(u32::MAX));
            walked_all = walked;
            gap |= reported.is_some_and(|total| total < walked);
            // (By what the server listed, read or not: a contact that can't be read is neither
            // asked for twice nor the end of the listing.)
            if page.last || page.listed == 0 {
                ended = true;
                // (A walk whose pages promised entries past where it ended has entries no page
                // brought, and a count under what the walk holds contradicts it the other way:
                // entries were taken out of a listing that in fact brought more, so somebody
                // moved - either way the listing says nothing of what the book holds. Held to
                // the count the pages reported, not the last page's own words: a terminal page
                // that says no total must not erase the one an earlier page gave (#1270 review,
                // round 28). The count is of every item, distribution lists too (CodeRabbit on
                // #3243).)
                // (A page that couldn't be checked against the one before, as an empty one after a
                // page of one can't, is made good only by a count of just as many as were walked. So
                // a server that never says which page is the last still has its lists read through,
                // and one that breaks off doesn't (CodeRabbit on #3093).)
                gap |= unmet && reported != Some(walked);
                gap |= reported.is_some_and(|total| total > walked);
                listed = page.last && !capped && !gap && !page.total_invalid;
                break;
            }
            // (One entry back, so the next page leads with this one's last and a shift shows.
            // A page of a single entry can't step one back without standing still - it steps
            // whole, and there is nothing to check on the page after it.)
            let step = if page.listed <= 1 { page.listed } else { page.listed.saturating_sub(1) };
            if page.listed <= 1 {
                // (A page of a single entry steps whole: the page after it starts after that
                // entry with nothing to check it against - if the server deleted the entry
                // between the two requests, its neighbour moves up and the step ahead goes
                // over it. That boundary is unverified and the list isn't whole (#1270 review).)
                back_to = None;
                blind = true;
            } else {
                blind = page.last_listed.is_none();
            }
            offset = offset.saturating_add(u32::try_from(step).unwrap_or(u32::MAX));
        }
        if !ended {
            // (The page allowance is spent and no page said it was the last, empty or past the
            // end: nothing but the count can show that the walk reached the book's end. Entries
            // counted past where the walk got to stand as a gap, and a server that never counted
            // gives no evidence either way (CodeRabbit on #3093).)
            gap |= reported != Some(walked_all);
        }
        Ok((ids, listed && !unchecked, pages, listed && unchecked, gap))
    }

    /// Whether the read of one item at a time may still ask: the run-wide budget for ordinary
    /// reads, the held-apart one for confirmations ([`Run::confirm_at_a_time`]).
    fn single_budget_left(&self, confirm: bool) -> bool {
        (if confirm { self.confirm_at_a_time } else { self.one_at_a_time }) > 0
    }

    /// The contacts `ids` names, read whole, [`directory::GET_BATCH`] to a request and at most
    /// [`MAX_CONTACT_BATCHES`] requests; and whether every one was. One the server says it no
    /// longer has is simply not in the list, which is whole without it. One whose answer can't be
    /// read leaves the list not whole — never the end of the run.
    /// The third answer says the read stopped at the room (`out_of_room`): the rest of the ids
    /// wasn't read. The fourth says the server or the reader left a hole a later pass couldn't
    /// close (`hole`): the list isn't whole, and reading it again this run wouldn't change that
    /// (#1270 review).
    /// The fifth answer names every id the server's own row said it no longer has: one contact's
    /// "not found" stands on its own even when a later batch left a hole, and the caller can
    /// name those gone while the book as a whole stays not whole (#1270 review round 21).
    /// `confirm`: every id is one asked about as possibly gone — a confirmed Gone costs no room,
    /// so these are asked for even when the run's room is spent, and the book's deletions don't
    /// wait for a slot the live contacts already took. A live answer that can't be kept still
    /// leaves the list not whole, never an authorized removal (#1270 review round 19).
    /// Every id a row said the server no longer has goes into `said_gone` as it is read — a stop
    /// of a later fetch takes the fifth answer with it, and a caller that carries partial results
    /// into the merge must keep the server's word about these ids apart from the answer
    /// (#1270 review round 27). And every id whose row came back as a contact goes into `stood`,
    /// whether or not a copy of it fit: the server has this one now, and a caller carrying an
    /// older "no longer there" for the same id hears that through a capacity stop too
    /// (#1270 review round 33). `ask_only`: presence and absence are all the caller is after — a
    /// contact that comes back is reported as standing but never kept and never charged against
    /// the room, so one oversized copy can neither cut a confirmation short nor spend room the
    /// run can't hold (#1270 review round 34). `partial`: when a request stops the read, what was
    /// kept up to there moves into it before the stop goes up — a caller carrying a book across
    /// the error boundary publishes its fetches as an incomplete read instead of losing them with
    /// the answer (#1270 review round 34). `walked`: how many of the `ids` the read walked
    /// through from the front — every id whose answer came, by batch row or by a lookup of its
    /// own, counts, and the first id that was never asked stops the count. It is the distance a
    /// confirmation window's head may move: over positions the server answered or a request of
    /// their own was made for, never over ones the allowance couldn't afford (#1270 review
    /// round 39).
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn read_contacts_whole_reporting(
        &mut self,
        ids: &[(String, String)],
        room: &mut ContactsRoom,
        confirm: bool,
        ask_only: bool,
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
        // read and the list is not whole.)
        let mut out_of_room = false;
        // (An id nobody's answer can bring, or one the run's one-at-a-time budget left unread:
        // a later pass within the run wouldn't close that (#1270 review). Not one a confirmation's
        // allowance left out: that is put off to a later refresh, and no failure (CodeRabbit on #3243).)
        let mut hole = false;
        // (This read's book saw a batch whose one-at-a-time confirmation reads all failed: it
        // asks no more one at a time this run — see the `!any` block below.)
        let mut confirm_refused = false;
        // (What the server's own rows said is no longer there — see the fifth answer.)
        let mut missing: Vec<String> = Vec::new();
        let mut batches = ids.chunks(directory::GET_BATCH);
        'batches: for (batch_no, batch) in batches.by_ref().enumerate().take(MAX_CONTACT_BATCHES) {
            // (Where this batch's rows sit in the window, for the walked prefix below.)
            let base = batch_no.saturating_mul(directory::GET_BATCH);
            if (out_of_room && !confirm) || (!confirm && room.spent()) {
                // (Capacity is why this batch isn't asked for - the same reason a refusal
                // inside a batch says so. A read whose last requested batch filled the room
                // exactly never reaches here, and stays whole. A confirmation read goes on
                // asking even after a live copy stopped being keepable: its gone answers need no
                // slot, and it stops retaining without stopping the asking (#1270 review
                // rounds 19 and 35).)
                out_of_room |= !confirm && room.spent();
                whole = false;
                break;
            }
            // (A confirmation batch reads these ids by id: those are the lookups the run holds
            // apart for confirmations. The batch asks at most what stands of the allowance and
            // spends what it asks for; what the allowance won't cover stays unconfirmed here —
            // not absent: the book isn't whole, and a later refresh's rotation reaches those
            // positions. The one-at-a-time retries of these rows keep their own charge, since
            // each retry sends another lookup (#1270 review).)
            let batch = if confirm {
                let fits = batch.len().min(self.confirm_at_a_time as usize);
                if fits < batch.len() {
                    whole = false;
                }
                batch.get(..fits).unwrap_or(batch)
            } else {
                batch
            };
            let get = directory::GetContactItems::new(batch);
            if get.ids().len() != batch.len() {
                // (An id the reader won't ask for: nobody's answer can bring it.)
                hole = true;
                whole = false;
            }
            if get.ids().is_empty() {
                continue;
            }
            if confirm {
                self.confirm_at_a_time = self.confirm_at_a_time.saturating_sub(get.ids().len() as u32);
            }
            match self.ask(&get.element(), &|reply| get.answer(reply).map(|items| (items, get.carries_extra(reply)))).await {
                Ok((items, extra)) => {
                    if extra {
                        // (The answer carried a contact nobody asked for: the retries below can
                        // settle every asked id on their own, and the stranger's word — maybe
                        // the very contact the listing left out while it stands on the server —
                        // is lost in them. The book stays not whole, so absence takes nothing
                        // away until a listing settles the inventory (#1270 review round 32). A
                        // later pass would get the same answer: a hole, and said as one
                        // (CodeRabbit on #3243).)
                        hole = true;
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
                        // After a capacity stop, an ordinary read only tries to keep fitting
                        // copies from this decoded batch. Further lookups still wait.
                        if out_of_room && !confirm && (room.spent() || !matches!(item, directory::GotContact::Item(_))) {
                            continue;
                        }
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
                                if (!confirm || !out_of_room) && room.spend(&contact) {
                                    out.push(*contact);
                                } else {
                                    out_of_room = true;
                                    whole = false;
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
                                    // (Its own answer said no — a refusal is an answer: the walk
                                    // moves past it while the read stays incomplete and no
                                    // removal word is said for it. A head that never moved
                                    // would pin the window on one refused contact and never
                                    // reach the deletion behind it (#1270 review).)
                                    answered_at.insert(base.saturating_add(row));
                                    hole = true;
                                    whole = false;
                                }
                            }
                        }
                    }
                    if !unread.is_empty() {
                        log::info!("ews contacts: a batch settled nothing per row; its failed rows read one at a time");
                        // (Whether any of this batch's one-at-a-time retries answered: an
                        // answer that isn't a refusal, however the row itself settles.)
                        let mut tried = false;
                        let mut any = false;
                        for id in unread {
                            if confirm && confirm_refused {
                                // (An earlier batch's one-at-a-time reads all failed: this book
                                // asks no more of its own this run — its remaining candidates
                                // would meet the same refusal. The books read after it stand on
                                // their own answers (#1270 review).)
                                hole = true;
                                whole = false;
                                break;
                            }
                            // (No room left for another - or the batch behind this row already
                            // said the room is done with: a capacity stop either way, not a
                            // hole, and not a budget unit spent on a request nothing of this
                            // run could keep. A row refused for size must not win a fresh
                            // request and a retained copy after that stop (#1270 review
                            // round 35) - but these rows settle nothing now, and the list
                            // isn't whole.)
                            if !confirm && (out_of_room || room.spent()) {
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
                                hole |= !confirm;
                                whole = false;
                                break;
                            };
                            *budget = left;
                            tried = true;
                            let one = directory::GetContactItems::new(&[(id.clone(), String::new())]);
                            match self.ask(&one.element(), &|reply| one.answer(reply)).await {
                                Ok(rows) => {
                                    any |= rows.iter().any(|item| !matches!(item, directory::GotContact::Failed));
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
                                                if !out_of_room && room.spend(&contact) {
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
                                    self.stopped_with_hole = hole;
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
                        if confirm && tried && !any {
                            // (Every one-at-a-time retry of this batch failed too: the same word
                            // as the unreadable batch's — this book asks no more of its own this
                            // run, its later candidates would meet the same refusal, and the
                            // run's allowance stands for the books read after it (#1270 review).)
                            confirm_refused = true;
                        }
                    }
                }
                // (What this read kept goes with the stop: a caller that carries the book across
                // the error boundary publishes these fetches as the incomplete read they are,
                // rather than losing them with the answer (#1270 review round 34).)
                Err(Asked::Stop(stop)) => {
                    *walked = (*walked).max(walked_prefix(&answered_at));
                    partial.append(&mut out);
                    self.stopped_with_hole = hole;
                    return Err(Asked::Stop(stop));
                }
                // An answer that can't be used (too big, too many parts, one contact the reader
                // won't take): read again one at a time, as the calendar's read does.
                Err(_) if get.ids().len() > 1 && !confirm_refused && self.single_budget_left(confirm) => {
                    log::info!("ews contacts: a batch of contacts couldn't be read whole; read one at a time");
                    let mut any = false;
                    for id in get.ids() {
                        // (No room left for another: the ids from here on couldn't be kept even
                        // when read - a capacity stop, not a hole, and not one unit of the
                        // run-wide one-at-a-time budget spent on a request nothing of this run
                        // could hold, which a later book with room still needs. A confirmation
                        // read keeps going: a gone answer needs no slot.)
                        if !confirm && room.spent() {
                            out_of_room = true;
                            break;
                        }
                        // (Past what is asked so in a run: the rest isn't read, nor whole. A
                        // later pass within the run would run past the same budget: a hole.
                        // A confirmation read spends the allowance held apart for it, which
                        // the rest of the run never touches (#1270 review round 28).)
                        let budget = if confirm { &mut self.confirm_at_a_time } else { &mut self.one_at_a_time };
                        let Some(left) = budget.checked_sub(1) else {
                            hole |= !confirm;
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
                                            if !out_of_room && room.spend(&contact) {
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
                                self.stopped_with_hole = hole;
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
                        // (Every one-at-a-time read of this batch failed too. An ordinary read's
                        // budget is the run's own: spent for the rest of the run. A confirmation
                        // read's refusal stops its own book asking any more one at a time — its
                        // later candidates would meet the same refusal — while the run's
                        // allowance stands: the books read after a refusing one stand on their
                        // own answers, and a refusing book's window turns back to its refused
                        // ids on every refresh, so spending the whole allowance here would hold
                        // the later books' deletions back on every refresh forever. What a
                        // refusing server is asked stays bounded by the allowance itself — and
                        // each answered refusal costs the window its own retry, no more
                        // (#1270 review).)
                        if confirm {
                            confirm_refused = true;
                        } else {
                            self.one_at_a_time = 0;
                        }
                    }
                }
                Err(_) => {
                    log::info!("ews contacts: a contact couldn't be read whole");
                    // (A batch of one had its own request: the position counts as walked,
                    // whatever the answer was, as it does when the answer decoded — the read
                    // stays incomplete either way, and a head that never moved would pin the
                    // window on one unreadable contact (#1270 review).)
                    if let [only] = get.ids()
                        && let Some(&at) = position.get(only.as_str())
                    {
                        answered_at.insert(at);
                    }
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
        self.read_events_answered(folder, remote_id, from, to, plain, known, &HashSet::new(), room, &mut BTreeSet::new(), &mut BTreeSet::new()).await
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
        // What the caller has a copy, a day or a removal of from an older read: the listing's word
        // on these is told too, and on no other id nobody asked about (#3184 review).
        held: &HashSet<&str>,
        room: &mut EventsRoom,
        answered_out: &mut BTreeSet<String>,
        said_gone: &mut BTreeSet<String>,
    ) -> Result<EventsDownload, Asked> {
        // The series themselves: `FindItem` without a view lists them (and the single items),
        // and their occurrences are the `CalendarView` below. A list says only which they are;
        // each is then read whole ([`Run::read_whole`]).
        let mut series_ids: Vec<String> = Vec::new();
        // (A plain list names every item: one that turns out to be neither a series nor in the
        // stretch is dropped as it comes, or years of old appointments would fill the run's
        // room before the stretch is listed (#1365 review).)
        let wanted = |event: &RemoteEvent| event.kind == RemoteEventKind::SeriesMaster || (event.start < to && event.end >= from);
        let mut offset = 0u32;
        let mut masters_complete = false;
        let mut capped = false;
        let known_ids: std::collections::HashSet<&str> = known.iter().map(String::as_str).collect();
        // (The series whose change of kind is told: those known, and those the listing names. The
        // request knows only the ones with days in the stretch, and the mailbox may hold the
        // others too (#3184 review).)
        let mut expected: BTreeSet<String> = known.iter().cloned().collect();
        for _ in 0..MAX_PAGES {
            let find = directory::FindItems::new(folder.id.as_str(), offset, directory::MAX_PAGE);
            let find = if plain { find.plain() } else { find };
            let page = self.ask(&find.element(), &|reply| find.answer(reply)).await?;
            // (An item the server listed that couldn't be read: the read isn't whole.)
            capped |= page.items.len() < page.listed;
            for item in page.items {
                // (A list that said nothing of the kind: read whole to know.)
                let maybe = item.kind == RemoteEventKind::SeriesMaster || item.id_only;
                // (A series listed as a single appointment now isn't read here, but it stands when
                // it is in the stretch, and that is recorded too. One outside the stretch clears
                // no older removal, as in the answers below (#3184 review).)
                let stands = maybe || (!item.id_only && wanted(&item));
                if !stands {
                    continue;
                }
                // (What the listing itself names is the server's word that it stands, recorded
                // before the reads that follow can stop the retry: a stopped read leaves this with
                // the caller, and its by-name confirmations never get sent. An older read's
                // removal of the same series must not delete what the server just listed
                // (#1270 review round 20) — nor of one the request didn't know, which that read
                // found by itself (#3184 review).)
                // (Of one not known, only where the list says its kind or its days.)
                let said = item.kind == RemoteEventKind::SeriesMaster || !item.id_only;
                if known_ids.contains(item.id.as_str()) || (said && held.contains(item.id.as_str())) {
                    answered_out.insert(item.id.clone());
                }
                if !maybe {
                    continue;
                }
                if series_ids.len() < MAX_SERIES {
                    if item.kind == RemoteEventKind::SeriesMaster {
                        expected.insert(item.id.clone());
                    }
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
        let series_read = self.read_whole(&series_ids, room, by_name, &expected, &mut changed_kind, &wanted, answered_out, said_gone).await;
        let (read, all_read, gone) = series_read?;
        // (What else was read whole to know what it is: not read again below, at that version.)
        let (masters, mut read_already): (Vec<RemoteEvent>, Vec<RemoteEvent>) =
            read.into_iter().partition(|event| event.kind == RemoteEventKind::SeriesMaster);
        let mut by_uid: std::collections::HashMap<String, String> =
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
                // (The view naming an appointment in the stretch is the server's word that it
                // stands, recorded as the listing's is above, before the reads that follow can stop
                // the retry; what those answer is newer, and takes it back (#3184 review). A day of
                // a series has an id of its own, which no removal names.)
                let whole_item = matches!(item.kind, RemoteEventKind::Single | RemoteEventKind::SeriesMaster);
                // (One this read itself said is gone is meant too, known or not.)
                let of_note = known_ids.contains(item.id.as_str()) || held.contains(item.id.as_str()) || said_gone.contains(&item.id);
                // An IdOnly row of a plain view has no time, but its presence in the view is evidence.
                let in_view = (plain && item.id_only) || (!item.id_only && wanted(&item));
                if whole_item && in_view && of_note {
                    answered_out.insert(item.id.clone());
                }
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
        // whole. A single the view merely listed is no master's answer and goes unrecorded,
        // unless an earlier answer had said it stands in the stretch (#3184 review). The
        // window test again, not a plain "keep everything": the view named the id at its own
        // moment, but an answer standing outside the stretch — a series that moved back out
        // between the listing and this read — says nothing that should clear a removal, and
        // keeping its copy would spend room on what the stretch doesn't want (#1270 review).
        // A known or listed series whose read of its own was refused is expected here too: the view
        // listed it, and the answer coming back now is the newest word on its kind just as a
        // held master's would be (#1270 review round 38).)
        expected.extend(read_masters.iter().cloned());
        let mut turned_kind: Vec<String> = Vec::new();
        // (The same recording into `answered_out`, the same retirement taking the id back out:
        // this read's answers are later than everything before them, and a stop inside it must
        // carry that order to the caller unbroken (#1270 review round 37 follow-up).)
        let view_read = self.read_whole(&listed, room, &[], &expected, &mut turned_kind, &wanted, answered_out, said_gone).await;
        let (mut events, all_read, _) = view_read?;
        // (An item that couldn't be read whole is not here: the list isn't whole, so nothing
        // missing from it is taken for gone.)
        download.complete &= all_read;
        // (The id's own answer, as the series read's kind changes are: the tail below keeps it
        // only where no copy or answer of this read stands for it.)
        download.gone.extend(turned_kind.iter().cloned());
        // (An id this read's answers bring back as a master is the newest word on that series:
        // an earlier by-name "not there" or kind change is superseded — the series stands, its
        // gone entry goes with it (a download that carried both would let the removal kill the
        // restored master), and the occurrences the same view sent link to it again instead of
        // riding as appointments of their own. A series the view didn't bring stands retired:
        // the last answer about it still says it is no more, and its occurrences stay unlinked
        // (#1270 review round 40).)
        let restored: Vec<String> = {
            let masters: std::collections::HashSet<&str> =
                events.iter().filter(|event| event.kind == RemoteEventKind::SeriesMaster).map(|event| event.id.as_str()).collect();
            download.gone.iter().filter(|id| masters.contains(id.as_str())).cloned().collect()
        };
        if !restored.is_empty() {
            download.gone.retain(|id| !restored.iter().any(|said| said == id));
            for event in events.iter().filter(|event| event.kind == RemoteEventKind::SeriesMaster && !event.uid.is_empty()) {
                if restored.iter().any(|said| said == &event.id) {
                    by_uid.entry(event.uid.clone()).or_insert_with(|| event.id.clone());
                }
            }
        }
        // (Masters this read has just said are gone — a kind change, or the listing's own by-name
        // deletions. An occurrence may not stay linked to one of those: the download says the
        // series is no more, and a day pointing at its id would ask the engine to keep an event
        // of a series it was told to remove. Such an occurrence stands as an event of its own,
        // like one whose master was never read (#1270 review). Not so for one whose newest answer
        // is that it stands: its removal goes below, and its days stay with it (#3184 review).)
        let retired: std::collections::HashSet<&str> = download.gone.iter().map(String::as_str).filter(|id| !answered_out.contains(*id)).collect();
        // (Charged by the room is every event of this list: the items read now, and the reused
        // ones, which kept their charge — the give back above let go of the copies not taken
        // over, and a reused event was taken out of that set before it.)
        events.append(&mut reused);
        // (Nor to one that came back as an appointment: that copy takes the master's place below.
        // Where the room has none for it, the master comes back, and its days with it (#3184
        // review).)
        let became: std::collections::HashSet<String> = events
            .iter()
            .filter(|event| event.kind != RemoteEventKind::SeriesMaster && read_masters.contains(&event.id))
            .map(|event| event.id.clone())
            .collect();
        // (Those copies go first, so that a series id that doesn't fit below can't cost one its
        // place when the days already stand on their own. The order is kept otherwise.)
        if !became.is_empty() {
            events.sort_by_key(|event| !became.contains(&event.id));
        }
        // (Where the series id of an occurrence stops fitting: from there on nothing is kept.)
        let mut cut = events.len();
        for (at, event) in events.iter_mut().enumerate() {
            if matches!(event.kind, RemoteEventKind::Occurrence | RemoteEventKind::Exception) {
                if let Some(master) = by_uid.get(&event.uid).filter(|master| !retired.contains(master.as_str()) && !became.contains(*master)) {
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
        let retired: Vec<String> = said_gone.difference(answered_out).cloned().collect();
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
                // (A copy refused for want of room stays refused: the read is made again.)
                let full = room.full;
                room.give_back(&leaving);
                room.full = full;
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
                download.events.iter().map(|event| event.id.as_str()).chain(answered_out.iter().map(String::as_str)).collect();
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
    /// every series id the engine asked about or the listing named: an answer naming one as
    /// another kind goes into `changed_kind` — the listing may well have named it (#1270 review).
    /// `answered` collects the ids of every wanted item the server returned, before the room
    /// decides whether the copy fits: an answer is the server saying it has the appointment,
    /// whoever gets to keep a copy of it.
    async fn read_whole(
        &mut self,
        ids: &[String],
        room: &mut EventsRoom,
        by_name: &[String],
        expected: &BTreeSet<String>,
        changed_kind: &mut Vec<String>,
        wanted: &dyn Fn(&RemoteEvent) -> bool,
        answered: &mut BTreeSet<String>,
        said_gone: &mut BTreeSet<String>,
    ) -> Result<(Vec<RemoteEvent>, bool, Vec<String>), Asked> {
        let mut out = Kept::default();
        let mut gone = Vec::new();
        let mut whole = true;
        // (None of a batch's failed rows was answered when asked for by itself: this read asks for
        // no more so, but for those asked about by name, which only such an answer says are gone.
        // What the run may ask stands for the calendars after it.)
        let mut refused_alone = false;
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
                Ok((items, extra)) => {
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
                    // (#1270 review round 20 follow-up). Any row, asked for by the request or
                    // not: the older read may have found the series by itself (#3184 review).)
                    for (id, item) in get.ids().iter().zip(items.iter()) {
                        if let directory::Got::Item(event) = item
                            && wanted(event)
                        {
                            answered.insert(id.clone());
                        }
                        // (And the kind word `took` takes from a matched row, recorded at the
                        // same moment: a series the batch already answers as something the
                        // stretch doesn't want has lost its series word, and a stop behind it —
                        // a 401 on the next row's lookup of its own — must not leave the cached
                        // recurrence standing because `took` never ran (#1270 review round 37).
                        // The retirement takes the id out of what earlier answers said stood —
                        // the listing's own word included: it is the older answer now, and only
                        // a wanted answer behind this one puts the id back (#1270 review
                        // round 38). So it is for an id nobody expected that an earlier answer
                        // of this read said stood (#3184 review).)
                        if let directory::Got::Item(event) = item
                            && !wanted(event)
                            && event.kind != RemoteEventKind::SeriesMaster
                            && (expected.contains(id) || answered.contains(id))
                        {
                            answered.remove(id);
                            said_gone.insert(id.clone());
                        }
                    }
                    // (An answer settles nothing it can't pair: no row it failed, and no
                    // "not found" among several rows — the successes prove their own places,
                    // never an error's, and the server may answer errors out of step with the
                    // request. The rows the read depends on most, the ones asked about by
                    // name, are read again one at a time, where an answer can't be mispaired:
                    // the confirmation's own "not found" says the removal, as an out-of-order
                    // answer once did through its whole batch (#1270 review, round 21).)
                    // (So are the others whose rows failed, while there is room for what they bring: a
                    // row recovered so leaves the read whole, one that fails again or can't be asked
                    // leaves it not whole (#3093).)
                    // (Such an answer is newer than every row of the batch, also one of the same id
                    // further down it, as a listing that shifted names an id twice: they are taken in
                    // after it, CodeRabbit on #3243.)
                    let mut later: Vec<(String, directory::Got)> = Vec::new();
                    let mut settled: HashSet<usize> = HashSet::new();
                    let (mut asked_one, mut any) = (false, false);
                    if get.ids().len() > 1 {
                        let mut failed: Vec<(usize, &String)> = get
                            .ids()
                            .iter()
                            .zip(items.iter())
                            .enumerate()
                            .filter(|(_, (id, item))| matches!(item, directory::Got::Failed) && (!refused_alone || by_name.contains(id)))
                            .map(|(at, (id, _))| (at, id))
                            .collect();
                        // (Those asked about by name first: they have the first claim to what may
                        // be asked so in a run.)
                        failed.sort_by_key(|(_, id)| !by_name.contains(id));
                        for (at, id) in failed {
                            if room.spent() && !by_name.contains(id) {
                                break;
                            }
                            if !asked_one {
                                log::info!("ews calendar: a batch answered some rows as errors; those are read one at a time");
                                asked_one = true;
                            }
                            // (Past what is asked so in a run: the row stays unread.)
                            let Some(left) = self.rows_at_a_time.checked_sub(1) else { break };
                            self.rows_at_a_time = left;
                            let one = directory::GetCalendarItems::new(std::slice::from_ref(id));
                            match self.ask(&one.element(), &|reply| one.answer(reply)).await {
                                Ok(single) => {
                                    if let Some(got) = single.into_iter().next() {
                                        any |= !matches!(got, directory::Got::Failed);
                                        // (The same recording the batch answer's rows get above:
                                        // an id whose row becomes a wanted item only through its
                                        // own confirmation is just as settled to stand — a later
                                        // confirmation stopping the run must not leave this id's
                                        // older removal in force, and the stop still goes up
                                        // whole (#1270 review round 29).)
                                        if let directory::Got::Item(event) = &got
                                            && wanted(event)
                                        {
                                            answered.insert(id.clone());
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
                                            kind_flip = (expected.contains(id) || answered.contains(id))
                                                && !wanted(event)
                                                && event.kind != RemoteEventKind::SeriesMaster;
                                        }
                                        // (A listed one that isn't there no longer stands by the listing's
                                        // word: an older removal of it stays, #3243 review.)
                                        if matches!(got, directory::Got::Gone) {
                                            answered.remove(id);
                                        }
                                        if (matches!(got, directory::Got::Gone) && by_name.contains(id)) || kind_flip {
                                            // (The retirement supersedes every earlier answer
                                            // for this id — a wanted answer behind it here or in
                                            // a later batch puts it back (#1270 review
                                            // round 38).)
                                            answered.remove(id);
                                            said_gone.insert(id.clone());
                                        }
                                        settled.insert(at);
                                        later.push((id.clone(), got));
                                    }
                                }
                                Err(Asked::Stop(stop)) => return Err(Asked::Stop(stop)),
                                Err(_) => {}
                            }
                        }
                        // (This calendar asks no more so in this read. What the run may ask
                        // stands for the calendars after it, CodeRabbit on #3243.)
                        refused_alone |= asked_one && !any;
                    }
                    let rows = get.ids().iter().cloned().zip(items).enumerate().filter(|(at, _)| !settled.contains(at));
                    let batch: (Vec<String>, Vec<directory::Got>) = rows.map(|(_, row)| row).unzip();
                    for (ids, items) in [batch, later.into_iter().unzip()] {
                        whole &= took(&ids, items, &mut out, &mut gone, answered, said_gone, changed_kind, room, by_name, expected, wanted);
                    }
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
        Ok((out.events, whole, gone))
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
        let (items, read_whole, _) =
            self.read_whole(&ids, &mut room, &[], &BTreeSet::new(), &mut Vec::new(), &|_| true, &mut BTreeSet::new(), &mut BTreeSet::new()).await?;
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

/// The items a read keeps, one of an id, each found by it at once: a view may list many thousands,
/// and any of them twice (CodeRabbit on #3243).
#[derive(Default)]
struct Kept {
    events: Vec<RemoteEvent>,
    at: HashMap<String, usize>,
}

impl Kept {
    fn push(&mut self, event: RemoteEvent) {
        self.at.insert(event.id.clone(), self.events.len());
        self.events.push(event);
    }

    /// Take out the one called `id`; the last one takes its place.
    fn take(&mut self, id: &str) -> Option<RemoteEvent> {
        let at = self.at.remove(id).filter(|at| *at < self.events.len())?;
        let event = self.events.swap_remove(at);
        if let Some(moved) = self.events.get(at) {
            self.at.insert(moved.id.clone(), at);
        }
        Some(event)
    }
}

/// Take in what one `GetItem` answer brought for `ids`, as far as `room` lets: whether every one
/// of them was read and kept.
fn took(
    ids: &[String],
    items: Vec<directory::Got>,
    out: &mut Kept,
    gone: &mut Vec<String>,
    answered: &mut BTreeSet<String>,
    said_gone: &mut BTreeSet<String>,
    changed_kind: &mut Vec<String>,
    room: &mut EventsRoom,
    by_name: &[String],
    expected: &BTreeSet<String>,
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
                    // (So does one this very read brought as a series a moment ago, or that an
                    // earlier answer of it said stood, known here before or not (the listing's
                    // word counts for what the caller knows or holds): `said_gone` may have it
                    // already, from the look over the batch. Whatever copy the read kept of the
                    // id is the older word: it goes, and its room comes back (#3184 review).)
                    let older = out.take(id);
                    if let Some(older) = &older {
                        // (A copy refused before this for want of room stays refused: the read is
                        // short, and is made again with the room there is now.)
                        let full = room.full;
                        room.give_back(std::slice::from_ref(older));
                        room.full = full;
                    }
                    let was_series = older.is_some_and(|older| older.kind == RemoteEventKind::SeriesMaster);
                    if event.kind != RemoteEventKind::SeriesMaster
                        && (was_series || answered.contains(id) || said_gone.contains(id) || expected.contains(id))
                    {
                        changed_kind.push(id.clone());
                        // (The same word the caller's `gone` gets from this vector — carried into
                        // the sink that crosses a stop too: a later request can end the read
                        // before the caller ever merges this batch, and the kind the server
                        // reported then must not be lost with it (#1270 review round 36). The
                        // retirement supersedes every earlier answer for the id; a wanted answer
                        // behind this one — here or in a later batch — puts it back
                        // (#1270 review round 38).)
                        answered.remove(id);
                        said_gone.insert(id.clone());
                    }
                    continue;
                }
                // (The server has this appointment, whether or not this run still has room for
                // the copy: a caller that asked because it holds the id clears its own removal
                // from this answer even where the copy doesn't fit (#1270 review).)
                answered.insert(id.clone());
                if refused {
                    continue;
                }
                // (One item per id: a listing that shifted between its pages can name the same
                // series on two pages, and the ask answers it twice - the later row is the
                // newer word. It replaces the copy this read kept of the id, whose room comes
                // back first so only the copy that stands is charged; where the newer one
                // doesn't fit, the older body stands and the read says it isn't whole. Leaving
                // both would hand the engine the older version first, and it skips the later
                // duplicate (#1270 review round 40).)
                // (A copy refused before this for want of room stays refused, as above: only a room
                // that says it was full has the calendar read again in this run (CodeRabbit on
                // #3243).)
                let older = out.take(id);
                let full = room.full && older.is_some();
                if let Some(older) = &older {
                    room.give_back(std::slice::from_ref(older));
                }
                let fits = room.spend(&event);
                room.full |= full;
                if !fits {
                    // (The run has read enough: this and the rest are not kept. The copy this
                    // one was to replace comes back to its place, charged again: the older
                    // body stands (#1270 review round 40).)
                    whole = false;
                    refused = true;
                    if let Some(older) = older {
                        room.take(std::slice::from_ref(&older));
                        out.push(older);
                    }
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
                    // (What listed it no longer says it stands: an older removal of it stays, and
                    // none is made of this (#3184 review).)
                    answered.remove(id);
                } else {
                    // (A by-name "not found" is the server's own word about an id the caller
                    // holds, recorded right here: a later request that stops the read takes the
                    // trial answers with it, and a caller that carries a held download across
                    // that boundary keeps this one (#1270 review round 30). It supersedes any
                    // earlier word that the id stands (#1270 review round 38).)
                    answered.remove(id);
                    said_gone.insert(id.clone());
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

/// The outcome of a change the server didn't take, by why: a code with no words of this
/// program's own is named as the code it is (#2682).
fn refusal(mut outcome: EventOutcome, asked: Asked) -> EventOutcome {
    let (result, error) = match asked {
        Asked::Code(ResponseCode::ItemNotFound | ResponseCode::FolderNotFound) => (EventResult::Gone, ""),
        Asked::Code(ResponseCode::AccessDenied) => (EventResult::Denied, ""),
        Asked::Code(
            ResponseCode::ServerBusy
            | ResponseCode::InternalServerError { .. }
            | ResponseCode::MailboxUnavailable { .. }
            | ResponseCode::TimeoutExpired,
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
        // (Any other code is named, as the short identifier it is, and the log says the refusal
        // with the kind of change: the next refusal of a new kind names itself, #2682. The log
        // names the code only when it is one of the service's published list
        // (`ResponseCode::logged`). Nothing else the server wrote is kept, and nothing of the
        // event is logged.)
        Asked::Code(code) => {
            log::warn!("ews calendar: the server refused an event change ({:?}) with {}", outcome.op.kind, code.logged());
            outcome.result = EventResult::Refused;
            outcome.error = Error::Server(code).to_string();
            return outcome;
        }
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

/// The outcome of a contact change the server didn't take, by why, as [`refusal`] says it.
fn refusal_contact(mut outcome: ContactOutcome, asked: Asked) -> ContactOutcome {
    let (result, error) = match asked {
        Asked::Code(ResponseCode::ItemNotFound | ResponseCode::FolderNotFound) => (ContactResult::Gone, ""),
        // (Logged as any refusal below is: a contact not taken leaves a trace, #2747.)
        Asked::Code(code @ ResponseCode::AccessDenied) => {
            log::warn!("ews contacts: the server refused a contact change ({:?}) with {}", outcome.op.kind, code.logged());
            (ContactResult::Denied, "")
        }
        Asked::Code(
            ResponseCode::ServerBusy
            | ResponseCode::InternalServerError { .. }
            | ResponseCode::MailboxUnavailable { .. }
            | ResponseCode::TimeoutExpired,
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
        // (Any other code is named and logged as an event's is, #2682.)
        Asked::Code(code) => {
            log::warn!("ews contacts: the server refused a contact change ({:?}) with {}", outcome.op.kind, code.logged());
            outcome.result = ContactResult::Refused;
            outcome.error = Error::Server(code).to_string();
            return outcome;
        }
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
        reminder_minutes: fields.reminder.as_ref().filter(|reminder| reminder.on).map(|reminder| reminder.minutes),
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

#[cfg(test)]
#[path = "directory_changes_tests.rs"]
mod changes_tests;

#[cfg(test)]
#[path = "contact_address_tests.rs"]
mod contact_address_tests;
