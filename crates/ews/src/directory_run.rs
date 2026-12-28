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
/// Most `GetItem` requests one contacts folder's read makes ([`Run::read_contacts_whole`]):
/// every contact a read keeps, and no more.
const MAX_CONTACT_BATCHES: usize = mailcraft_model::remote::MAX_CONTACTS.div_ceil(directory::GET_BATCH);

/// What one run may hold of the contacts it reads: their number across all its folders, and
/// the bytes of everything kept of them together. What a broken or hostile server can make a run read, it
/// would otherwise make it hold; a person's own address books stay far below this. Once a
/// budget is spent, what is left is not read and no folder's list is taken as whole.
const MAX_CONTACTS_RUN: usize = 10_000;
const MAX_CONTACT_BYTES_RUN: usize = 32 * 1024 * 1024;

/// What a folder's changes came to ([`Run::changes_since`]): the state gone through to, whether
/// anything had changed, and whether that is where the folder is at now.
struct Since {
    state: String,
    changed: bool,
    reached: bool,
}

/// What a run still has room for, spent as contacts come in.
#[derive(Clone, Copy)]
struct ContactsRoom {
    contacts: usize,
    bytes: usize,
}

impl ContactsRoom {
    fn new() -> ContactsRoom {
        ContactsRoom { contacts: MAX_CONTACTS_RUN, bytes: MAX_CONTACT_BYTES_RUN }
    }

    /// Take one contact's room: false when the run has read enough, and then the room is spent
    /// whole, so that nothing more is read in this run.
    fn spend(&mut self, contact: &RemoteContact) -> bool {
        let bytes = kept_bytes(contact);
        if self.contacts == 0 || bytes > self.bytes {
            self.contacts = 0;
            return false;
        }
        self.contacts = self.contacts.saturating_sub(1);
        self.bytes = self.bytes.saturating_sub(bytes);
        true
    }

    /// Whether no contact at all fits any more: none may be taken, or no room is left for the
    /// smallest one.
    fn spent(&self) -> bool {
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
/// run is bounded all the same (#3184 review).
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
        self.directory_within(request, out, &mut EventsRoom::new(), &mut EventsRoom::of_public()).await
    }

    /// [`Run::directory`], with the room there is for the events of the account's own calendars and,
    /// beside what those leave of it, for the picked public ones'.
    async fn directory_within(
        &mut self,
        request: &mailcraft_model::sync::EwsDirectoryRequest,
        out: &mut mailcraft_model::sync::EwsDirectoryResult,
        own_room: &mut EventsRoom,
        public_room: &mut EventsRoom,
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
            match self.read_contacts(request, mailbox, out).await {
                Ok(()) => {}
                Err(Asked::Stop(stop)) => return Err(Asked::Stop(stop)),
                Err(_) => out.errors.push("Couldn't read the contacts from the server".to_owned()),
            }
        }
        // The public folders' calendars the owner picked, and their listing when asked: the
        // public folders belong to the account's own mailbox, never to one opened by address.
        if mailbox.is_none() {
            public_room.add_left(own_room);
            self.public_folders(request, out, public_room, &own_unlisted).await?;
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

    /// The account's contacts, folder by folder, into `out`. A folder whose contacts can't be
    /// read is said and left as it is here; the others are read. No list says the whole mailbox
    /// was read — when the folders or a folder's contacts aren't whole, its downloads say so.
    async fn read_contacts(
        &mut self,
        request: &mailcraft_model::sync::EwsDirectoryRequest,
        mailbox: Option<&str>,
        out: &mut mailcraft_model::sync::EwsDirectoryResult,
    ) -> Result<(), Asked> {
        let (default, folders, listed) = self.folders_of(DistinguishedFolder::Contacts, directory::CONTACTS_CLASS, mailbox).await?;
        // (More folders than one read keeps: which are missing is not known, so no folder's list
        // may remove contacts here.)
        let whole_books = listed && folders.len() <= mailcraft_model::contact_sync::MAX_CONTACT_FOLDERS;
        let mut listed_books: Vec<String> = Vec::new();
        let mut room = ContactsRoom::new();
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
            // As a calendar is (#2594): where the folder is at, asked before it is read; and when
            // nothing in it changed since it was last read, a list that changes nothing here (the
            // folder's name and rights are still taken from it). It stays at the position it was
            // asked from, though the server gives a new one with every answer: that is kept in
            // the mailbox, which would be another, to be saved, after each run that found nothing
            // (#3027 review).
            let kept = request.contact_states.iter().find(|kept| kept.folder == book.id && !kept.state.is_empty());
            let since = kept.map(|kept| kept.state.as_str());
            let synced = self.where_at(folder.id.as_str(), &book.id, since, &request.contact_places, &mut out.contact_places).await?;
            if let (Some(kept), Some((_, false))) = (kept, &synced) {
                // (With the position it was asked from: taken in only while the folder is still
                // there, #3027 review.)
                out.contacts_unchanged_since.push(kept.clone());
                out.contacts.push(ContactsDownload {
                    account: request.account,
                    email: request.email.clone(),
                    complete: false,
                    contacts: Vec::new(),
                    folder: Some(book),
                    delta: kept.state.clone(),
                    read_at: request.read_at,
                    ..Default::default()
                });
                continue;
            }
            match self.read_book(folder, mailbox, &mut room).await {
                Ok((contacts, complete)) => out.contacts.push(ContactsDownload {
                    account: request.account,
                    email: request.email.clone(),
                    complete: whole_books && complete,
                    contacts,
                    folder: Some(book),
                    read_at: request.read_at,
                    // (Kept only with a whole list: one cut short is read again next time.)
                    delta: synced.filter(|_| whole_books && complete).map(|(state, _)| state).unwrap_or_default(),
                    ..Default::default()
                }),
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

    /// One contacts folder: its contacts, and whether the folder's whole list of them is here.
    async fn read_book(&mut self, folder: &FolderInfo, mailbox: Option<&str>, room: &mut ContactsRoom) -> Result<(Vec<RemoteContact>, bool), Asked> {
        // A list says only which contacts the folder has; each is then read whole.
        let mut ids: Vec<(String, String)> = Vec::new();
        let mut offset = 0u32;
        let mut capped = false;
        let mut listed = false;
        for _ in 0..MAX_PAGES {
            let find = directory::FindContacts::new(folder.id.as_str(), offset, directory::MAX_PAGE);
            let find = match mailbox {
                Some(address) => find.in_mailbox(address),
                None => find,
            };
            let page = self.ask(&find.element(), &|reply| find.answer(reply)).await?;
            // (A contact the server listed that couldn't be read: the list isn't whole.)
            capped |= page.ids.len() < page.contacts;
            for contact in page.ids {
                if ids.len() < mailcraft_model::remote::MAX_CONTACTS {
                    ids.push(contact);
                } else {
                    // (More than are read: the list is not whole.)
                    capped = true;
                }
            }
            // (By what the server listed, read or not: a contact that can't be read is neither
            // asked for twice nor the end of the listing.)
            if page.last || page.listed == 0 {
                listed = page.last && !capped;
                break;
            }
            offset = offset.saturating_add(u32::try_from(page.listed).unwrap_or(u32::MAX));
        }
        if room.spent() {
            // (The run has read enough: the listed contacts are left, and the list is not whole.)
            return Ok((Vec::new(), false));
        }
        let (contacts, whole) = self.read_contacts_whole(&ids, room).await?;
        Ok((contacts, listed && whole))
    }

    /// The contacts `ids` names, read whole, [`directory::GET_BATCH`] to a request and at most
    /// [`MAX_CONTACT_BATCHES`] requests; and whether every one was. One the server says it no
    /// longer has is simply not in the list, which is whole without it. One whose answer can't be
    /// read leaves the list not whole — never the end of the run.
    async fn read_contacts_whole(&mut self, ids: &[(String, String)], room: &mut ContactsRoom) -> Result<(Vec<RemoteContact>, bool), Asked> {
        let mut out = Vec::new();
        let mut whole = true;
        // (The run holds as many contacts as one run may: what is left of the folder is not
        // read and the list is not whole.)
        let mut out_of_room = false;
        let mut batches = ids.chunks(directory::GET_BATCH);
        'batches: for batch in batches.by_ref().take(MAX_CONTACT_BATCHES) {
            if out_of_room || room.spent() {
                whole = false;
                break;
            }
            let get = directory::GetContactItems::new(batch);
            whole &= get.ids().len() == batch.len();
            if get.ids().is_empty() {
                continue;
            }
            match self.ask(&get.element(), &|reply| get.answer(reply)).await {
                Ok(items) => {
                    for item in items {
                        match item {
                            directory::GotContact::Item(contact) => {
                                if room.spend(&contact) {
                                    out.push(*contact);
                                } else {
                                    out_of_room = true;
                                    break;
                                }
                            }
                            // (Listed a moment ago and gone now: the server hasn't it, and a
                            // whole list says so.)
                            directory::GotContact::Gone => {}
                            // (The server has it and wouldn't say how: the list isn't whole.)
                            directory::GotContact::Failed => whole = false,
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
                        // (Past what is asked so in a run: the rest isn't read, nor whole.)
                        let Some(left) = self.one_at_a_time.checked_sub(1) else {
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
                                            if room.spend(&contact) {
                                                out.push(*contact);
                                            } else {
                                                out_of_room = true;
                                                break;
                                            }
                                        }
                                        directory::GotContact::Gone => {}
                                        directory::GotContact::Failed => whole = false,
                                    }
                                }
                            }
                            Err(Asked::Stop(stop)) => return Err(Asked::Stop(stop)),
                            Err(_) => whole = false,
                        }
                        if out_of_room {
                            break;
                        }
                    }
                    if !any {
                        self.one_at_a_time = 0;
                    }
                }
                Err(_) => {
                    log::info!("ews contacts: a contact couldn't be read whole");
                    whole = false;
                }
            }
            if out_of_room {
                whole = false;
                break 'batches;
            }
        }
        // (More than are read in one run: the rest wait for the next.)
        whole &= batches.next().is_none();
        Ok((out, whole))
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
                let maybe = item.kind == RemoteEventKind::SeriesMaster || (plain && item.start == 0);
                // (A series listed as a single appointment now isn't read here, but it stands when
                // it is in the stretch, and that is recorded too. One outside the stretch clears
                // no older removal, as in the answers below (#3184 review).)
                let stands = maybe || (item.start != 0 && wanted(&item));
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
                let said = item.kind == RemoteEventKind::SeriesMaster || item.start != 0;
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
                if whole_item && item.start != 0 && wanted(&item) && of_note {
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
                    // answer once did through its whole batch; the rest stay unread and keep
                    // the read from claiming to be whole (#1270 review, round 21).)
                    // (Such an answer is newer than every row of the batch, so they are taken in after
                    // it: were an id asked for twice in one batch, its other row would be the older
                    // word, CodeRabbit on #3243.)
                    let mut later: Vec<(String, directory::Got)> = Vec::new();
                    let mut settled: HashSet<usize> = HashSet::new();
                    let mut asked_one = false;
                    if get.ids().len() > 1 {
                        for (at, (id, item)) in get.ids().iter().zip(items.iter()).enumerate() {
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
                                        if expected.contains(id)
                                            && let directory::Got::Item(event) = &got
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
                                            kind_flip = expected.contains(id) && !wanted(event) && event.kind != RemoteEventKind::SeriesMaster;
                                        }
                                        if matches!(got, directory::Got::Gone) || kind_flip {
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

#[cfg(test)]
#[path = "directory_changes_tests.rs"]
mod changes_tests;

#[cfg(test)]
#[path = "contact_address_tests.rs"]
mod contact_address_tests;
