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
/// Most `GetItem` requests one contacts folder's read makes ([`Run::read_contacts_whole`]):
/// every contact a read keeps, and no more.
const MAX_CONTACT_BATCHES: usize = mailcraft_model::remote::MAX_CONTACTS.div_ceil(directory::GET_BATCH);

/// What one run may hold of the contacts it reads: their number across all its folders, and
/// the bytes of everything kept of them together. What a broken or hostile server can make a run read, it
/// would otherwise make it hold; a person's own address books stay far below this. Once a
/// budget is spent, what is left is not read and no folder's list is taken as whole.
const MAX_CONTACTS_RUN: usize = 10_000;
const MAX_CONTACT_BYTES_RUN: usize = 32 * 1024 * 1024;
/// (Id/key pairs of first-pass listings the run may hold for its continuation pass; a listing
/// past what's left keeps its book incomplete rather than costing the run its memory.)
const MAX_LISTING_RETAIN: usize = 10_000;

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

    /// Take one contact's room: false when the run has read enough, and then the room is spent
    /// whole, so that nothing more is read in this run. The account's own reads (`own`) stop
    /// where the picked public books' share begins.
    pub(crate) fn spend(&mut self, contact: &RemoteContact, own: bool) -> bool {
        let bytes = kept_bytes(contact);
        if self.contacts == 0 || bytes > self.bytes {
            self.contacts = 0;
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
        sends: 0,
        send_cap: usize::MAX,
        route: None,
        route_retry_spent: 0,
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
    out.public_browsed |= request.browse_public;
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
        let mut room = ContactsRoom::new(public_books);
        let mut main_remote: Option<String> = None;
        let mut first_listed: std::collections::HashMap<String, Option<Vec<(String, String)>>> = std::collections::HashMap::new();
        if request.contacts {
            match self.read_contacts(request, mailbox, out, &mut room, public_books > 0).await {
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
            let whole = |cut: &CutCalendar| out.events.iter().any(|d| d.group.is_empty() && d.calendar == cut.calendar && d.complete);
            if only_room
                && cut_calendars.iter().all(whole)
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
        if request.contacts && public_books > 0 && !room.spent() {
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
        let short = |folder: &FolderInfo, calendar: String| CutCalendar { folder: folder.clone(), calendar, group: String::new(), from, to, plain };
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
            let known: &[String] = request.series.iter().find(|ask| ask.calendar == remote_id).map(|ask| ask.series.as_slice()).unwrap_or_default();
            // (Read against a copy of the room, committed only when the download is kept: what a
            // read asked for and then lost — a series read, a view refused — must not leave the
            // later calendars of this run short (#1365 review).)
            let mut trial = *room;
            match self.read_events(folder, &remote_id, from, to, mailbox.is_some(), known, &[], &mut Vec::new(), &mut Vec::new(), &mut trial).await {
                Ok(mut download) => {
                    *room = trial;
                    download.account = request.account;
                    download.email = request.email.clone();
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
    ) -> Result<(Option<String>, std::collections::HashMap<String, Option<Vec<(String, String)>>>), Asked> {
        let (default, folders, listed) = self.folders_of(DistinguishedFolder::Contacts, directory::CONTACTS_CLASS, mailbox).await?;
        // (Which folder physically stood under the Contacts name in this lookup: the one the
        // main book, named by nothing of its own, stands for.)
        let main_remote = default.as_ref().map(|f| f.id.as_str().to_owned());
        // (More folders than one read keeps: which are missing is not known, so no folder's list
        // may remove contacts here.)
        let whole_books = listed && folders.len() <= mailcraft_model::contact_sync::MAX_CONTACT_FOLDERS;
        let mut listed_books: Vec<String> = Vec::new();
        // (What the continuation pass may check books against: `Some` is a walked listing, `None`
        // a book whose listing the run couldn't retain. A hostile server names tens of thousands
        // of ids per book and fails every item read, and the run would otherwise hold every
        // listing it walked while keeping no contact at all (#1270 review).)
        let mut first_listed: std::collections::HashMap<String, Option<Vec<(String, String)>>> = std::collections::HashMap::new();
        let mut retain = MAX_LISTING_RETAIN;
        for folder in folders.iter().take(mailcraft_model::contact_sync::MAX_CONTACT_FOLDERS) {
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
            match self.read_book(folder, mailbox, &mut *room).await {
                Ok((contacts, complete, listed)) => {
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
                        complete: whole_books && complete,
                        contacts,
                        folder: Some(book),
                        read_at: request.read_at,
                        ..Default::default()
                    });
                }
                Err(Asked::Stop(stop)) => return Err(Asked::Stop(stop)),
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
            let known: &[String] =
                request.series.iter().find(|ask| ask.calendar == short.calendar).map(|ask| ask.series.as_slice()).unwrap_or_default();
            // (The cut read's confirmed deletions are what this retry is also here to settle:
            // a sighting of one of them — a listing that names it, a view, a read that brings
            // it — is the evidence that vetoes carrying the deletion further (#1365 review).)
            let settle: Vec<String> = at.and_then(|at| out.events.get(at)).map(|d| d.gone.clone()).unwrap_or_default();
            self.route = self.routes.get(&short.calendar).cloned();
            let mut sightings = Vec::new();
            let mut confirmed = Vec::new();
            let read = self
                .read_events(
                    &short.folder,
                    &short.calendar,
                    short.from,
                    short.to,
                    short.plain,
                    known,
                    &settle,
                    &mut sightings,
                    &mut confirmed,
                    &mut again,
                )
                .await;
            self.route = None;
            let mut download = match read {
                Ok(download) => download,
                // (The retry fell — over busy, or otherwise — but what it saw the server has: a
                // carried deletion for a sighted id is no longer the newest word, and the engine
                // applies a download's deletions whatever else the read brought. A by-name "no
                // such item" the retry heard is the later word on that id and keeps the deletion.
                // Deletions the retry saw nothing about stand — and what it saw stands for the
                // results gathered so far, stop or no stop: the caller hands those on just the
                // same (#1365 review).)
                Err(asked) => {
                    let saw: std::collections::HashSet<&str> = sightings.iter().map(String::as_str).collect();
                    let heard_gone: std::collections::HashSet<&str> = confirmed.iter().map(String::as_str).collect();
                    match at.and_then(|at| out.events.get_mut(at)) {
                        Some(old) => {
                            old.gone.retain(|gone| heard_gone.contains(gone.as_str()) || !saw.contains(gone.as_str()));
                            // (A by-name "no such item" the retry heard is the server's word on that
                            // id even where the cut read said nothing about it: the engine applies a
                            // download's deletions whatever else the read brought, so the confirmation
                            // travels with the results gathered so far, fell the rest or not
                            // (#1365 review).)
                            for said in confirmed.iter() {
                                if !old.gone.iter().any(|kept| kept == said) {
                                    old.gone.push(said.clone());
                                }
                            }
                            // (The confirmation speaks about the copy the cut read kept too: a
                            // master still in the retained download rebuilds its shape in the
                            // merge, and the deletion is ignored for that shape — the cached
                            // series would stand though the retry confirmed it gone. The master
                            // goes, and with it the days that refer to it; only the bodies that
                            // actually leave the retained download give their place back, and
                            // the failed trial's charges stay uncommitted (#1365 review).)
                            let masters = confirmed_master_uids(&old.events, &heard_gone);
                            let mut leaving: Vec<RemoteEvent> = Vec::new();
                            old.events.retain(|held| {
                                let goes = held_leaves_for_the_heard(held, &heard_gone, &masters);
                                if goes {
                                    leaving.push(held.clone());
                                }
                                !goes
                            });
                            if !leaving.is_empty() {
                                room.give_back(&leaving);
                            }
                        }
                        // (The confirmation stands on its own without a first-pass download too:
                        // the pass that ran out of its share may have queued this calendar before
                        // ever emitting one, and the engine applies a download's deletions
                        // whatever else the read brought. It goes out as an incomplete read with
                        // the calendar's identity; the trial room stays uncommitted, as with any
                        // failed retry (#1365 review).)
                        None if !confirmed.is_empty() => {
                            out.events.push(EventsDownload {
                                account: request.account,
                                email: request.email.clone(),
                                calendar: short.calendar.clone(),
                                group: short.group.clone(),
                                from: short.from,
                                to: short.to,
                                complete: false,
                                gone: confirmed,
                                sighted: sightings,
                                ..Default::default()
                            });
                        }
                        None => {}
                    }
                    if let Asked::Stop(stop) = asked {
                        return Err(Asked::Stop(stop));
                    }
                    continue;
                }
            };
            download.account = request.account;
            download.email = request.email.clone();
            download.group.clone_from(&short.group);
            match at.and_then(|at| out.events.get_mut(at)) {
                // (A complete retry stands for the whole stretch and replaces. An incomplete one
                // replaces when its answer accounts for every held event the way the cut read
                // held it - present, or a deletion it confirmed - whether or not its count grew:
                // a held series the by-name lookup answered "no such item" is a confirmed
                // deletion, and a retry that brings nothing but that deletion must not be
                // discarded for bringing fewer events (#1365 review). An event the retry leaves
                // unaccounted for stands until a complete read speaks.)
                Some(old) => {
                    let fresh: std::collections::HashSet<&str> = download.events.iter().map(|made| made.id.as_str()).collect();
                    let accounted = |held: &str| fresh.contains(held) || download.gone.iter().any(|gone| gone == held);
                    if !(download.complete || old.events.iter().all(|held| accounted(held.id.as_str()))) {
                        // (The retry's list may not stand for the stretch, but a series its
                        // by-name probe confirmed gone stands on its own: that is the server
                        // saying the series is gone, whatever else the retry couldn't read
                        // (#1270 review). The leaving copy's place comes back to the run's
                        // room itself — the trial room's refund of the held events is thrown
                        // away with the rejected retry, and the shared room still carries the
                        // cut read's charges (#1270 review).)
                        // (The same rule as for a retry that fell outright: a confirmed master
                        // leaves with the days that refer to it — a kept day would rebuild its
                        // master's shape in the merge and swallow the deletion the retry just
                        // confirmed — and each body actually leaving refunds its place exactly
                        // once (#1365 review).)
                        let heard_gone: std::collections::HashSet<&str> = download.gone.iter().map(String::as_str).collect();
                        let masters = confirmed_master_uids(&old.events, &heard_gone);
                        let mut leaving: Vec<RemoteEvent> = Vec::new();
                        old.events.retain(|held| {
                            let goes = held_leaves_for_the_heard(held, &heard_gone, &masters);
                            if goes {
                                leaving.push(held.clone());
                            }
                            !goes
                        });
                        if !leaving.is_empty() {
                            room.give_back(&leaving);
                        }
                        // (The confirmation travels with or without a held copy: the cut read
                        // may have said nothing about the id and the retry's probe was the first
                        // to hear the server disown it (#1365 review).)
                        for said in &download.gone {
                            if !old.gone.iter().any(|kept| kept == said) {
                                old.gone.push(said.clone());
                            }
                        }
                        // (The retry can't speak for the cut read — but it saw the server. An id
                        // it saw without confirming gone again is no longer a deletion the cut
                        // read may authorize: the engine applies a download's deletions whatever
                        // else the read brought. The bodies kept here stand; each such deletion
                        // waits for a read that speaks for the calendar (#1365 review).)
                        let confirmed: std::collections::HashSet<&str> = download.gone.iter().map(String::as_str).collect();
                        let saw: std::collections::HashSet<&str> = download.sighted.iter().map(String::as_str).chain(fresh.iter().copied()).collect();
                        old.gone.retain(|gone| confirmed.contains(gone.as_str()) || !saw.contains(gone.as_str()));
                        continue;
                    }
                    // (A deletion the cut read confirmed stands: the retry says nothing about
                    // such an item unless it saw it again - an answer that couldn't reach it
                    // must not bring it back (#1365 review). A later sighting vetoes the carry
                    // even when the retry couldn't bring the item itself: the server showed it
                    // in a listing or a view, so the earlier "gone" is no longer the newest
                    // word, and deleting the cached copy on its strength would empty a calendar
                    // from an incomplete answer (#1365 review). An item the retry read but
                    // couldn't pay a place for is such an answer too: the server has the
                    // series and a later read brings the copy, while carrying the older removal
                    // over would delete it in the meantime (#2753).)
                    let sighted: std::collections::HashSet<&str> = download.sighted.iter().map(String::as_str).collect();
                    for gone in &old.gone {
                        if !fresh.contains(gone.as_str()) && !download.gone.contains(gone) && !sighted.contains(gone.as_str()) {
                            download.gone.push(gone.clone());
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
    /// The candidates are read into a staging room first and the run's room then says who fits:
    /// a shared pool of the old charges would let one large new version spend bytes another
    /// candidate still needs, and the answer's order would decide who stayed stale. Answers
    /// whether all of them are now as the server has them, and whether the room — not the
    /// server — is why they aren't: a contact that outgrew its place while it was held can fit
    /// once other books hand their bytes back (#1270, #1365 reviews).
    pub(crate) async fn reread_contacts(
        &mut self,
        kept: &mut Vec<RemoteContact>,
        changed: &[(String, String)],
        room: &mut ContactsRoom,
    ) -> Result<(bool, bool), Asked> {
        if changed.is_empty() {
            return Ok((true, false));
        }
        let named: std::collections::HashSet<&str> = changed.iter().map(|(id, _)| id.as_str()).collect();
        let old: std::collections::HashMap<String, usize> =
            kept.iter().filter(|c| named.contains(c.id.as_str())).map(|c| (c.id.clone(), kept_bytes(c))).collect();
        // (Room for every named candidate: reading one is bounded by `changed` itself, and the
        // run's room below is what decides who fits. A trial pool made of the old charges spent
        // as the answers came in let a large replacement consume another contact's share before
        // that one was even asked — and the adoption then refused the large one anyway, so the
        // smaller neighbour lost its place to a replacement that was never kept (#1365 review).
        // The staging's bytes are capped at what a whole run may hold: the server may answer a
        // batch with notes no single old copy ever had, and an uncapped staging would gather
        // all of them before the run's room got a say (#1365 review). A candidate that can't
        // fit is left where it is — the old copy stands and the read says it isn't whole —
        // while the rest of the bounded batches are still scanned for replacements that fit.)
        let mut places = ContactsRoom { contacts: changed.len(), bytes: MAX_CONTACT_BYTES_RUN, reserve_contacts: 0, reserve_bytes: 0 };
        let (fresh, whole, out_of_room, hole) =
            self.read_contacts_whole(changed, &mut places, false, true, changed.len(), MAX_CONTACT_BYTES_RUN).await?;
        let fitted = room.adopt(kept, &old, fresh, whole);
        Ok((whole && fitted, (out_of_room || !fitted) && !hole))
    }

    /// One contacts folder: its contacts, whether the folder's whole list of them is here, and
    /// the ids the listing named — what a later pass merges against, since a contact listed but
    /// never brought is still a contact the book has.
    async fn read_book(
        &mut self,
        folder: &FolderInfo,
        mailbox: Option<&str>,
        room: &mut ContactsRoom,
    ) -> Result<(Vec<RemoteContact>, bool, Vec<(String, String)>), Asked> {
        if room.own_spent() {
            // (The own books have taken all their books may take: this one isn't listed either —
            // the requests would fetch contacts the run can't keep, and what the run holds
            // belongs to the picked public books (#1270 review).)
            return Ok((Vec::new(), false, Vec::new()));
        }
        // A list says only which contacts the folder has; each is then read whole.
        let (ids, listed) = self.list_book(folder, mailbox).await?;
        if room.spent() {
            // (The run has read enough: the listed contacts are left, and the list is not whole.)
            return Ok((Vec::new(), false, ids));
        }
        let (contacts, whole, _capped, _hole) = self.read_contacts_whole(&ids, room, true, false, usize::MAX, usize::MAX).await?;
        Ok((contacts, listed && whole, ids))
    }

    /// Which contacts one folder has, in its listing order, and whether the list is whole.
    pub(crate) async fn list_book(&mut self, folder: &FolderInfo, mailbox: Option<&str>) -> Result<(Vec<(String, String)>, bool), Asked> {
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
        for _ in 0..MAX_PAGES {
            let find = directory::FindContacts::new(folder.id.as_str(), offset, directory::MAX_PAGE);
            let find = match mailbox {
                Some(address) => find.in_mailbox(address),
                None => find,
            };
            let page = self.ask(&find.element(), &|reply| find.answer(reply)).await?;
            // (A contact the server listed that couldn't be read: the list isn't whole.)
            capped |= page.ids.len() < page.contacts;
            // (Against the raw first and last of each page: a distribution list ends one now and
            // then, and the step back re-lists it — the page after leads with it, not with a
            // contact, and only the raw ids tell a steady listing from a shifted one.)
            capped |= blind;
            capped |= back_to.as_ref().is_some_and(|last| page.first_listed.as_deref().is_none_or(|first| first != last));
            // (The id the page before ended with, kept for the row-by-row check below — `back_to`
            // goes on to carry this page's end for the next seam.)
            let seam = back_to.take();
            back_to = page.last_listed.clone();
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
                // (A terminal page whose reported total promises entries past where the walk
                // ended has entries no page brought: as in the public reader's rule, a listing
                // missing entries may not say what became of what stands in it (#1270 review).)
                capped |= page.total.is_some_and(|total| total > offset.saturating_add(u32::try_from(page.listed).unwrap_or(u32::MAX)));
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
        Ok((ids, listed))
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
            let (ids, list_whole) = match self.list_book(folder, mailbox).await {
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
            let listed_ids: std::collections::HashSet<&String> = ids.iter().map(|(id, _)| id).collect();
            // (A contact the first pass brought that the second listing no longer names: the
            // download may carry it, but can't claim to be the book whole. A contact the first
            // pass listed but never brought needs the same check just as much — its first
            // listing is the only record the book held it, and a download that claimed to be
            // whole would have the engine remove a cached copy the shifted second listing
            // stepped over (#1270 review).)
            let first_still_listed = match first_listed.get(&book_id) {
                Some(Some(before)) => before.iter().all(|(id, _)| listed_ids.contains(id)),
                // (The first pass walked this book's listing but the run couldn't retain it:
                // a download the continuation can't check against that listing isn't whole.)
                Some(None) => false,
                None => have.keys().all(|id| listed_ids.contains(id)),
            };
            let (contacts, whole, _capped, _hole) = match self.read_contacts_whole(&rest, room, true, false, usize::MAX, usize::MAX).await {
                Ok(answer) => answer,
                Err(Asked::Stop(stop)) => return Err(Asked::Stop(stop)),
                Err(_) => continue,
            };
            download.contacts.extend(contacts);
            let whole = match self.reread_contacts(&mut download.contacts, &changed, room).await {
                // (The own books have no round to wait for: whether the room or the server cut
                // the re-read changes nothing here.)
                Ok((again, _cut)) => whole && again,
                Err(Asked::Stop(stop)) => return Err(Asked::Stop(stop)),
                Err(_) => false,
            };
            download.complete = whole_books && list_whole && whole && first_still_listed;
        }
        Ok(())
    }

    /// The contacts `ids` names, read whole, [`directory::GET_BATCH`] to a request and at most
    /// [`MAX_CONTACT_BATCHES`] requests; and whether every one was. One the server says it no
    /// longer has is simply not in the list, which is whole without it. One whose answer can't be
    /// read leaves the list not whole — never the end of the run.
    /// The third answer says the read stopped at the room or the book's share: the rest of the
    /// ids wasn't read (`out_of_room`). The fourth says the server or the reader left a hole a
    /// later pass couldn't close (`hole`): the list isn't whole, and reading it again this run
    /// wouldn't change that (#1270 review).
    pub(crate) async fn read_contacts_whole(
        &mut self,
        ids: &[(String, String)],
        room: &mut ContactsRoom,
        own: bool,
        // (A replacement read: every named contact is worth its answer even when one of them
        // outgrew its old copy's place - a contact that shrank behind it can still fit, and
        // must not stay stale because a neighbour grew (#1365 review). A first read of a book
        // keeps the old stop: its order is the list's, and a contact that doesn't fit says the
        // run is through with the room.)
        keep_scanning: bool,
        cap_contacts: usize,
        cap_bytes: usize,
    ) -> Result<(Vec<RemoteContact>, bool, bool, bool), Asked> {
        let mut out = Vec::new();
        let mut whole = true;
        // (The run holds as many contacts as one run may: what is left of the folder is not
        // read and the list is not whole. A public book stops at its share of the room, so a
        // large pick leaves the later ones room of their own (#1270 review).)
        let mut out_of_room = false;
        // (An id nobody's answer can bring, or one the run's one-at-a-time budget left unread:
        // a later pass within the run wouldn't close that (#1270 review).)
        let mut hole = false;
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
        'batches: for batch in batches.by_ref().take(MAX_CONTACT_BATCHES) {
            let stop_now = room.spent() || (own && room.own_spent()) || !fits(taken, taken_bytes);
            if stop_now || (out_of_room && !keep_scanning) {
                // (Capacity is why this batch isn't asked for - the same reason a refusal
                // inside a batch says so. A read whose last requested batch filled the room
                // exactly never reaches here, and stays whole (#1365 review).)
                out_of_room |= stop_now || out_of_room;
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
            match self.ask(&get.element(), &|reply| get.answer(reply)).await {
                Ok(items) => {
                    for item in items {
                        match item {
                            directory::GotContact::Item(contact) => {
                                // (A contact that outgrew its old copy's place: in a replacement
                                // read the rest of the answer is still worth scanning - a contact
                                // that shrank behind it can fit. The room is asked first, not
                                // spent: a refusal bricks the room for every later one, which is
                                // right for a first read and wrong here (#1365 review).)
                                if keep_scanning && kept_bytes(&contact) > room.bytes {
                                    out_of_room = true;
                                    continue;
                                }
                                if fits_one(taken, taken_bytes, &contact) && room.spend(&contact, own) {
                                    taken = taken.saturating_add(1);
                                    taken_bytes = taken_bytes.saturating_add(kept_bytes(&contact));
                                    out.push(*contact);
                                } else {
                                    out_of_room = true;
                                    if !keep_scanning {
                                        break;
                                    }
                                }
                            }
                            // (Listed a moment ago and gone now: the server hasn't it, and a
                            // whole list says so.)
                            directory::GotContact::Gone => {}
                            // (The server has it and wouldn't say how: the list isn't whole.)
                            directory::GotContact::Failed => {
                                hole = true;
                                whole = false;
                            }
                        }
                    }
                }
                Err(Asked::Stop(stop)) => return Err(Asked::Stop(stop)),
                // An answer that can't be used (too big, too many parts, one contact the reader
                // won't take): read again one at a time, as the calendar's read does.
                Err(_) if get.ids().len() > 1 && self.one_at_a_time > 0 => {
                    log::info!("ews contacts: a batch of contacts couldn't be read whole; read one at a time");
                    let mut any = false;
                    for id in get.ids() {
                        // (No room left for another: the ids from here on couldn't be kept even
                        // when read - a capacity stop, not a hole, and not one unit of the
                        // run-wide one-at-a-time budget spent on a request nothing of this run
                        // could hold, which a later book with room still needs (#1365 review).)
                        if room.spent() || (own && room.own_spent()) || !fits(taken, taken_bytes) {
                            out_of_room = true;
                            break;
                        }
                        // (Past what is asked so in a run: the rest isn't read, nor whole. A
                        // later pass within the run would run past the same budget: a hole.)
                        let Some(left) = self.one_at_a_time.checked_sub(1) else {
                            hole = true;
                            whole = false;
                            break;
                        };
                        self.one_at_a_time = left;
                        let one = directory::GetContactItems::new(&[(id.clone(), String::new())]);
                        match self.ask(&one.element(), &|reply| one.answer(reply)).await {
                            Ok(items) => {
                                any |= items.iter().any(|item| !matches!(item, directory::GotContact::Failed));
                                for item in items {
                                    match item {
                                        directory::GotContact::Item(contact) => {
                                            if keep_scanning && kept_bytes(&contact) > room.bytes {
                                                out_of_room = true;
                                                continue;
                                            }
                                            if fits_one(taken, taken_bytes, &contact) && room.spend(&contact, own) {
                                                taken = taken.saturating_add(1);
                                                taken_bytes = taken_bytes.saturating_add(kept_bytes(&contact));
                                                out.push(*contact);
                                            } else {
                                                out_of_room = true;
                                                if !keep_scanning {
                                                    break;
                                                }
                                            }
                                        }
                                        directory::GotContact::Gone => {}
                                        directory::GotContact::Failed => {
                                            hole = true;
                                            whole = false;
                                        }
                                    }
                                }
                            }
                            Err(Asked::Stop(stop)) => return Err(Asked::Stop(stop)),
                            // (One id the reader wouldn't take even alone: the list isn't whole.)
                            Err(_) => {
                                hole = true;
                                whole = false;
                            }
                        }
                        if out_of_room && !keep_scanning {
                            break;
                        }
                    }
                    if !any {
                        self.one_at_a_time = 0;
                    }
                }
                Err(_) => {
                    log::info!("ews contacts: a contact couldn't be read whole");
                    hole = true;
                    whole = false;
                }
            }
            if out_of_room {
                // (What the room left out isn't gone from the server; a replacement read keeps
                // asking for the rest (#1365 review).)
                whole = false;
                if !keep_scanning {
                    break 'batches;
                }
            }
        }
        // (More than are read in one run: the rest wait for the next.)
        whole &= batches.next().is_none();
        Ok((out, whole, out_of_room, hole))
    }

    /// One calendar's events in `from..to`: the series themselves (their rules, and the days
    /// changed or left out of them), then a `CalendarView` of the stretch. `known`: the series
    /// the mailbox expects in it, which are asked about by name when the read doesn't bring them.
    /// `settle`: ids of earlier deletions this read should settle — beside `known`, the only ids
    /// whose sighting it records. `sightings`: every id the read came to see on the
    /// server — answered by a whole read or named by a listing or view — before any request of
    /// its own failed; the download's `sighted` is the candidates among them on a whole answer,
    /// and all a failed one left behind. `confirmed`: the ids a whole read heard "no such item"
    /// for, likewise surviving a later failure (#1365 review). `room`: what the run may still
    /// hold; a read it cuts short is not whole.
    pub(crate) async fn read_events(
        &mut self,
        folder: &FolderInfo,
        remote_id: &str,
        from: i64,
        to: i64,
        plain: bool,
        known: &[String],
        settle: &[String],
        sightings: &mut Vec<String>,
        confirmed: &mut Vec<String>,
        room: &mut EventsRoom,
    ) -> Result<EventsDownload, Asked> {
        // The series themselves: `FindItem` without a view lists them (and the single items),
        // and their occurrences are the `CalendarView` below. A list says only which they are;
        // each is then read whole ([`Run::read_whole`]).
        let mut series_ids: Vec<String> = Vec::new();
        // (An id a shifted listing names twice: one slot, one read. The second copy would
        // spend probe room and a GetItem place on what is queued already, and leave a series
        // the run could have read unasked (#1365 review).)
        let mut queued: std::collections::HashSet<String> = std::collections::HashSet::new();
        // (The ids this read is here to settle: the expected series and the earlier deletions a
        // merge would carry across it. Only their sightings are recorded — a hostile listing of
        // megabytes of ids must not pile up in the download, and a sighting of anything else
        // says nothing the merge needs (#1365 review).)
        let mut candidates: std::collections::HashSet<&str> = known.iter().map(String::as_str).collect();
        candidates.extend(settle.iter().map(String::as_str));
        let mut sighted: std::collections::HashSet<String> = std::collections::HashSet::new();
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
                // (Whatever the listing says it is: the server named an id this read is here to
                // settle, so an earlier "gone" for it is no longer the newest word — a listing
                // that shows an expected series as an out-of-window single is a sighting, and
                // the kind filter below must not hide it (#1365 review).)
                if sighted.len() < candidates.len() && candidates.contains(item.id.as_str()) && sighted.insert(item.id.clone()) {
                    sightings.push(item.id.clone());
                }
                // (A list that said nothing of the kind: read whole to know.)
                let maybe = item.kind == RemoteEventKind::SeriesMaster || (plain && item.start == 0);
                if !maybe {
                    continue;
                }
                if series_ids.len() < MAX_SERIES {
                    // (An id a shifted listing names twice: one slot, one read. Past the queue's
                    // end nothing is asked for, so nothing needs holding back either — the set
                    // stays bounded with the queue (#1365 review).)
                    if queued.insert(item.id.clone()) {
                        series_ids.push(item.id);
                    }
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
        // (`sightings` and `confirmed` fill as each batch answers: what the read saw stands even
        // when a later request fails.)
        let mut changed_kind = Vec::new();
        // (The by-name read's live answers stand as this read's word on those ids — kept or
        // not — and the final filter reads them from here: an earlier "no such item" for the
        // same id in one read may not outvote the answer that says the server has it.)
        let mut answered_by_name: Vec<String> = Vec::new();
        let probe = self.read_whole(&series_ids, room, by_name, known, &mut changed_kind, &wanted, &mut answered_by_name, sightings, confirmed).await;
        // (A live answer retires the "no such item" the same read heard for that id, kept or
        // not — and this reconciliation cannot wait for the final filter: the retry's failure
        // path reads `confirmed` on its own, and an id this read answered alive may not go out
        // as deleted from there (#1365 review).)
        if !answered_by_name.is_empty() {
            confirmed.retain(|said| !answered_by_name.iter().any(|live| live == said));
        }
        let (read, all_read, gone) = probe?;
        // (An id the whole read got an answer for is a sighting of the strongest kind: the
        // server has it now, in whatever shape, kept or not (#1365 review).)
        for id in sightings.iter() {
            if sighted.len() < candidates.len() && candidates.contains(id.as_str()) {
                sighted.insert(id.clone());
            }
        }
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
        // left for the next read. Series that answered as another kind go too — the kind change
        // is their answer, however the listing brought their id (#1270 review).)
        let named_gone: Vec<String> = gone.into_iter().filter(|id| by_name.contains(id)).collect();
        download.gone = named_gone.iter().cloned().chain(changed_kind).collect();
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
        // (The candidate ids the view itself named, kept apart from the probe's sightings: the
        // probe's listing came before the by-name reads that settle those ids, so only a
        // sighting from here on can say an earlier confirmation isn't the newest word
        // (#1365 review).)
        let mut view_sighted: std::collections::HashSet<String> = std::collections::HashSet::new();
        // (The room ran out mid-page: the rows still in hand are walked against the ids this
        // read came to settle — a confirmation the page contradicts further down is no
        // deletion to send — but no more item bodies are queued (#1365 review).)
        let mut no_room = false;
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
                // (The page keeps being walked after the room gave out, for the ids this read
                // came to settle only: their sighting and the standing of a confirmation are
                // what the server says here, and nothing more is queued (#1365 review).)
                if no_room {
                    if candidates.contains(item.id.as_str()) {
                        view_sighted.insert(item.id.clone());
                        if sighted.len() < candidates.len() && sighted.insert(item.id.clone()) {
                            sightings.push(item.id.clone());
                        }
                    }
                    confirmed.retain(|gone| *gone != item.id);
                    continue;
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
                // (A view that names an id this read is here to settle is a sighting too, of
                // whatever it shows it as — and a view sighting on its own, whether or not the
                // probe's listing saw the id before the by-name reads (#1365 review).)
                if candidates.contains(item.id.as_str()) {
                    view_sighted.insert(item.id.clone());
                    if sighted.len() < candidates.len() && sighted.insert(item.id.clone()) {
                        sightings.push(item.id.clone());
                    }
                }
                // (A view naming the id comes after any by-name "no such item" of the same
                // read - the two readings conflict and the later stands, as it does on the
                // whole answer: every confirmation of the id steps aside and the deletion
                // waits. Independent of the sighting dedup and clearing every copy: the probe
                // may have sighted the id before the confirmation, and a doubled ask confirms
                // it twice (#1365 review).)
                confirmed.retain(|gone| *gone != item.id);
                if listed.len().saturating_add(reused.len()) >= left {
                    // (No more is taken: the rest of the stretch isn't read, and isn't whole.
                    // The rows this page already returned are still walked — an id this read
                    // came to settle that the page names further down is contradicted by that
                    // sighting and must not go out as a deletion — but no item body is queued
                    // from here on (#1365 review).)
                    download.complete = false;
                    no_room = true;
                    continue;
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
            if no_room {
                break 'pages;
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
        // (No sightings to record here: every listed id was sighted as the view walked past it.)
        let mut answered: Vec<String> = Vec::new();
        // (The masters this read holds are expected here: one that answers as another kind is a
        // kind change the way the series read records one — the server has said the series is no
        // more, and the obsolete master may not stand again below while the download says it is
        // whole. A single the view merely listed is no master's answer and goes unrecorded. The
        // window test again, not a plain "keep everything": the view named the id at its own
        // moment, but an answer standing outside the stretch — a series that moved back out
        // between the listing and this read — says nothing that should clear a removal, and
        // keeping its copy would spend room on what the stretch doesn't want (#1270 review).)
        let held_masters: Vec<String> = read_masters.iter().cloned().collect();
        let mut turned_kind: Vec<String> = Vec::new();
        let (mut events, all_read, view_gone) =
            self.read_whole(&listed, room, &[], &held_masters, &mut turned_kind, &wanted, &mut answered, &mut Vec::new(), &mut Vec::new()).await?;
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
        // (Masters this read held whose view copy came back while the read was already through
        // with the room: dropped without being current, so their days wait below (#1365 review).)
        let mut flipped: std::collections::HashSet<String> = std::collections::HashSet::new();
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
                if event.kind == RemoteEventKind::SeriesMaster {
                    if !read_masters.contains(&event.id) {
                        // (An appointment that turned recurring after the listing above: its master
                        // stands in no list this download is checked against, and dropping it whole
                        // would leave a complete download that misses the appointment — the merge
                        // would take the copy kept here for gone. The master is the listing's to
                        // bring; this read stays incomplete until it does (#1365 review).)
                        download.complete = false;
                    } else {
                        // (A master this read already held came back from the view as a master
                        // again: it flipped kind between the two reads, so neither the held copy
                        // nor this one is known to be current. The read waits for the next
                        // listing to settle it, and the held copy is not restored (#1365
                        // review).)
                        flipped.insert(event.id.clone());
                        download.complete = false;
                    }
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
        // (An occurrence whose series this read turned from recurring to single, or whose flipped
        // master it dropped without restoring: this download has no master to keep it with, so it
        // waits for the next read, which brings it with the settled series; its room goes back
        // meanwhile. Left here, the engine could store the day on its own for a series whose
        // shape isn't known yet (#1365 review).)
        let stray_series = |id: &str| turned.contains(id) || flipped.contains(id);
        let (stay, stray): (Vec<RemoteEvent>, Vec<RemoteEvent>) = kept
            .drain(..)
            .partition(|event| !(matches!(event.kind, RemoteEventKind::Occurrence | RemoteEventKind::Exception) && stray_series(&event.series)));
        kept = stay;
        if !stray.is_empty() {
            download.complete = false;
            room.give_back(&stray);
            if budget_stop {
                room.full = true;
            }
        }
        // (A master whose copy didn't come stands again where the room still pays for it;
        // where the read's other copies took the room it stepped aside for, it waits for the
        // next read and the download says it isn't whole (#1365 review). One whose own answer
        // said it is no longer a series stays down for good, one whose held copy the view
        // answered as a kind that doesn't settle waits with it, and one the view brought back
        // as a newer master stands at that newer version (#1270 review).)
        for master in stepped.into_iter().filter(|master| {
            !turned.contains(&master.id) && !flipped.contains(&master.id) && !turned_kind.contains(&master.id) && !replaced.contains(&master.id)
        }) {
            if room.restore(&master) {
                download.events.push(master);
            } else {
                download.complete = false;
            }
        }
        download.events.extend(kept);
        // (The ids this read came to settle that it saw on the server — listed whatever they
        // turned out to be, viewed, or read whole, kept or not: a merge that carries an earlier
        // deletion across this read must not carry it past a sighting the server gave here.
        // Only those, so a hostile listing bounds nothing of the download's size (#1365
        // review).)
        download.sighted = sighted.into_iter().collect();
        // (A kind change told from the listing's read is the id's answer only while the stretch
        // didn't bring it: a single that moved into the stretch between the two reads stands
        // here as this download's own newer copy, and the earlier removal must not take that
        // copy back — the merge would apply it and delete it again. The view's answer counts
        // even where the room couldn't pay for the copy: the server has the appointment and a
        // later read brings it, while the removal would delete it meanwhile. One that stayed
        // outside keeps its removal (#1270 review).)
        if !download.gone.is_empty() {
            // (Kept copies and whole answers alike: every answer this read got that said the
            // server has the id, whoever got to keep a copy of it. A by-name answer counts only
            // where the view's read said nothing later on the id — the view walked after the
            // probes, and its answer, a kind change or a confirmation of its own, is the newer
            // word (#1365 review).)
            let view_spoke: std::collections::HashSet<&str> =
                answered.iter().chain(view_gone.iter()).chain(turned_kind.iter()).map(String::as_str).collect();
            let held: std::collections::HashSet<&str> = download
                .events
                .iter()
                .map(|event| event.id.as_str())
                .chain(answered.iter().chain(answered_by_name.iter().filter(|id| !view_spoke.contains(id.as_str()))).map(|id| id.as_str()))
                .collect();
            // (A by-name "no such item" and the view listing the id a moment later: the read
            // behind that listing either disowns the id again — the second "no such item" is a
            // confirmation and the removal stands — or says nothing usable about it: a failed
            // read, or one the room or a failed request couldn't finish. That silence is no
            // newer word than the disowning was, while the listing says the server still shows
            // the id: the removal waits for a read that speaks for it. Only the view's own
            // sightings count here, and not only the ids that reached the read queue: the view
            // may name an id and stop before taking it — the item limit or the room gave no
            // slot — and the server showed the id just the same. The probe's listing doesn't:
            // it came before the by-name reads that answered "no such item", so it can't be
            // the newer word on them (#1365 review).)
            let denied: std::collections::HashSet<&str> = view_gone.iter().map(String::as_str).collect();
            let shown: std::collections::HashSet<&str> = listed.iter().map(String::as_str).chain(view_sighted.iter().map(String::as_str)).collect();
            let disowned: std::collections::HashSet<&str> = named_gone.iter().map(String::as_str).collect();
            download.gone.retain(|id| {
                !held.contains(id.as_str()) && !(disowned.contains(id.as_str()) && shown.contains(id.as_str()) && !denied.contains(id.as_str()))
            });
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
    /// whoever gets to keep a copy of it. `saw` collects every item the server returned at all,
    /// and `confirmed` every by-name denial, as each batch returns — kept or not, and kept by
    /// the caller even when a later request of this read fails (#1365 review).
    async fn read_whole(
        &mut self,
        ids: &[String],
        room: &mut EventsRoom,
        by_name: &[String],
        expected: &[String],
        changed_kind: &mut Vec<String>,
        wanted: &dyn Fn(&RemoteEvent) -> bool,
        answered: &mut Vec<String>,
        saw: &mut Vec<String>,
        confirmed: &mut Vec<String>,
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
            // (Whether this batch's answer names its items out of place — see
            // [`directory::GetCalendarItems::misaligned`].)
            let mis = std::cell::Cell::new(false);
            match self
                .ask(&get.element(), &|reply| {
                    mis.set(get.misaligned(reply));
                    get.answer(reply)
                })
                .await
            {
                Ok(mut items) => {
                    // (An out-of-order answer settles nothing per item — not even a "not
                    // found", which could name a living item's neighbour. The rows the read
                    // depends on most, the ones asked about by name, are read again one at a
                    // time, where an answer can't be mispaired; the rest stay unread and keep
                    // the read from claiming to be whole (#1270 review).)
                    if mis.get() {
                        log::info!("ews calendar: a batch answered out of order; its by-name items read one at a time");
                        for (id, item) in get.ids().iter().zip(items.iter_mut()) {
                            if !matches!(item, directory::Got::Failed) || !by_name.contains(id) {
                                continue;
                            }
                            // (Past what is asked so in a run: the row stays unread.)
                            let Some(left) = self.one_at_a_time.checked_sub(1) else { break };
                            self.one_at_a_time = left;
                            let one = directory::GetCalendarItems::new(std::slice::from_ref(id));
                            match self.ask(&one.element(), &|reply| one.answer(reply)).await {
                                Ok(single) => {
                                    if let Some(got) = single.into_iter().next() {
                                        *item = got;
                                    }
                                }
                                Err(Asked::Stop(stop)) => return Err(Asked::Stop(stop)),
                                Err(_) => {}
                            }
                        }
                    }
                    whole &= took(get.ids(), items, &mut out, &mut gone, changed_kind, answered, saw, confirmed, room, by_name, expected, wanted)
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
                                whole &= took(
                                    one.ids(),
                                    items,
                                    &mut out,
                                    &mut gone,
                                    changed_kind,
                                    answered,
                                    saw,
                                    confirmed,
                                    room,
                                    by_name,
                                    expected,
                                    wanted,
                                );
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
        let (items, read_whole, _) =
            self.read_whole(&ids, &mut room, &[], &[], &mut Vec::new(), &|_| true, &mut Vec::new(), &mut Vec::new(), &mut Vec::new()).await?;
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

/// Take in what one `GetItem` answer brought for `ids`, as far as `room` lets: whether every one
/// of them was read and kept.
fn took(
    ids: &[String],
    items: Vec<directory::Got>,
    out: &mut Vec<RemoteEvent>,
    gone: &mut Vec<String>,
    changed_kind: &mut Vec<String>,
    answered: &mut Vec<String>,
    saw: &mut Vec<String>,
    confirmed: &mut Vec<String>,
    room: &mut EventsRoom,
    by_name: &[String],
    expected: &[String],
    wanted: &dyn Fn(&RemoteEvent) -> bool,
) -> bool {
    let mut whole = true;
    // (Once the room refused one copy, this batch is through for copying: what comes after it
    // is still read for what it says — an item the server no longer has, one the caller clears
    // its own removal with, or one the server has all the same, sighted here — but no further
    // copy is taken (#1270 review).)
    let mut refused = false;
    for (id, item) in ids.iter().zip(items) {
        match item {
            directory::Got::Item(event) => {
                // (The server has the item, in whatever shape and whether or not this read's
                // room keeps it: an earlier "gone" for an id answered like this is no longer
                // the newest word (#1365 review).)
                saw.push(id.clone());
                if !wanted(&event) {
                    // (A series the read expected — by name or from a listing — that came back
                    // as something it isn't any more, an out-of-window single, is a kind the
                    // merge cannot see: a recurring series is never removed for standing outside
                    // the stretch, so the read says the server no longer has it as a series and
                    // the cached occurrences go with it (#1270 review). Every expected id counts,
                    // not only the ones asked about by name: a plain listing can still name a
                    // series that has since turned single, and the whole read is the later word
                    // on it (#1365 review).)
                    if event.kind != RemoteEventKind::SeriesMaster && expected.iter().any(|k| k == id) {
                        changed_kind.push(id.clone());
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
                    // (The run has read enough: this and the rest are not kept. What the answer
                    // still names beyond this point the server has all the same: each later item
                    // is sighted as it comes, no place taken for any of them (#1365 review).)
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
                let named = by_name.iter().any(|k| k == id);
                if !named {
                    whole = false;
                }
                // (Recorded as the read's, and with the sightings: a request that fails after
                // this answer must not discard the confirmation it already got. Only one asked
                // about by name confirms: a probe-listed miss is a listing that shifted, which
                // the whole answer keeps out of `gone` too (#1365 review).)
                if named {
                    confirmed.push(id.clone());
                }
                gone.push(id.clone());
            }
            directory::Got::Failed => whole = false,
        }
    }
    whole
}

/// The uids of the retained masters a retry's confirmations disown: a day stored without a
/// series link is judged by them (#1365 review).
fn confirmed_master_uids(held_events: &[RemoteEvent], heard_gone: &std::collections::HashSet<&str>) -> Vec<String> {
    held_events
        .iter()
        .filter(|held| heard_gone.contains(held.id.as_str()) && held.kind == RemoteEventKind::SeriesMaster && !held.uid.is_empty())
        .map(|held| held.uid.clone())
        .collect()
}

/// Whether a body the earlier read kept leaves the retained download when a retry confirmed
/// `heard_gone`: the body the server disowned itself, or a day of a series the confirmation
/// covers. A day that carries its series id is judged by that link alone — a uid two masters
/// share must not pull a day out while the series it names stands; only a day stored without a
/// link falls back to the uid of a confirmed master (#1365 review).
fn held_leaves_for_the_heard(held: &RemoteEvent, heard_gone: &std::collections::HashSet<&str>, masters: &[String]) -> bool {
    heard_gone.contains(held.id.as_str())
        || (matches!(held.kind, RemoteEventKind::Occurrence | RemoteEventKind::Exception)
            && if held.series.is_empty() { masters.contains(&held.uid) } else { heard_gone.contains(held.series.as_str()) })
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
