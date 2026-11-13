// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A directory run for an Exchange server account: the calendar changes, contact changes and
//! to-do changes made here go up, then the account's calendars, address books and to-do lists
//! (and those it was given by address) come down ([MS-OXWSCORE], [MS-OXWSCAL], [MS-OXWSCONT],
//! [MS-OXWSTASK]).
//!
//! It speaks through a [`Client`] over any [`HttpExchange`] and reads no clock and starts no
//! thread. A busy server is waited for as in a mail run ([`crate::run::sync_mail`]).
//!
//! **The calendar** is read as a `CalendarView` for the stretch asked for: a recurring series
//! comes as its occurrences, and the series itself is read beside them in a second pass so that
//! a rule the mailbox can keep is kept. **The contacts and to-dos** are read whole, a page at a
//! time.
//!
//! **Another mailbox's calendar or address book** is read with the owner's sign-in by putting its
//! address in every folder request (`t:Mailbox`, [MS-OXWSFOLD]), never by an administrator's
//! right: the server answers only what the owner was given access to.

use std::sync::atomic::AtomicBool;

use mailcraft_model::CalendarOwner;
use mailcraft_model::contact_sync::{
    ContactChangeKind, ContactOp, ContactOutcome, ContactResult, ContactsUploaded, FolderOwner, MAIN_FOLDER_NAME, MAX_CONTACT_FOLDERS,
    RemoteContactFolder,
};
use mailcraft_model::remote::{
    CalendarsDownload, ContactsDownload, EventOutcome, EventResult, EventsDownload, EventsUploaded, RemoteCalendar, RemoteEvent, RemoteEventKind,
};
use mailcraft_model::remote_tasks::{RemoteTask, RemoteTaskList, TaskOpKind, TaskOutcome, TaskResult, TasksDownload, TasksUploaded};

use crate::client::Client;
use crate::directory::{self, Answer, Item, Kind};
use crate::error::ResponseCode;
use crate::folder::{DistinguishedFolder, FindFolder, FolderInfo, GetFolder};
use crate::http::HttpExchange;
use crate::run::{Asked, Run, Stop};
use crate::soap::Element;

/// How many pages of one listing are followed, and how many items one run takes in.
const MAX_PAGES: usize = 200;
const MAX_ITEMS: usize = 20_000;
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
        read_unsaid: false,
        own: Default::default(),
        reread_folders: false,
        needs_change_key: false,
        recipients_unsaid: false,
        store: Default::default(),
    };
    let mut out = mailcraft_model::sync::EwsDirectoryResult {
        account: request.account,
        email: request.email.clone(),
        url: request.url.clone(),
        ..Default::default()
    };
    if let Err(stop) = run.directory(request, &mut out).await {
        // The remaining shared folders might already have cached items on this device.
        if let Some(list) = out.calendars.as_mut() {
            list.complete = false;
        }
        for list in &mut out.contacts {
            list.complete = false;
        }
        match stop {
            Asked::Stop(why) => stop_line(why, &mut out),
            Asked::Code(_) | Asked::Bad | Asked::Lost | Asked::Unreadable => {
                out.errors.push("The server's answer for the calendar, contacts or to-dos couldn't be used".to_owned());
            }
        }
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
    /// Whether this run may ask for the plain text body. Whatever the first request of a run is,
    /// the client steps the version down when the server doesn't know it, so by the time any
    /// listing is built the version asked for now is the one the server answers in.
    fn takes_text_body(&self) -> bool {
        self.client.version().has_text_body()
    }

    async fn directory(
        &mut self,
        request: &mailcraft_model::sync::EwsDirectoryRequest,
        out: &mut mailcraft_model::sync::EwsDirectoryResult,
    ) -> Result<(), Asked> {
        let mailbox = request.mailbox.trim();
        let mailbox = (!mailbox.is_empty()).then_some(mailbox);
        // What was changed here goes first, as mail does. A stop that ends the run — a refused
        // sign-in, a busy server past its retries, the line gone — keeps the outcomes made so far
        // and ends the directory: the next upload must not start with fresh retry counters, and
        // the reads that follow would only meet the same stop. `sync_directory` says it.
        let mut halted: Option<Stop> = None;
        if let Some(upload) = &request.changes {
            let mut uploaded = EventsUploaded { account: request.account, email: request.email.clone(), ..Default::default() };
            for op in upload.ops.iter().take(MAX_CHANGES) {
                let (outcome, stop) = self.push_event(op, &upload.zone, &request.email).await;
                uploaded.outcomes.push(outcome);
                if let Some(stop) = stop {
                    halted = Some(stop);
                    break;
                }
            }
            out.uploaded = Some(uploaded);
        }
        if halted.is_none()
            && let Some(upload) = &request.contact_changes
        {
            let mut uploaded = ContactsUploaded { account: request.account, email: request.email.clone(), ..Default::default() };
            for op in upload.ops.iter().take(MAX_CHANGES) {
                let (outcome, stop) = self.push_contact(op, mailbox).await;
                uploaded.outcomes.push(outcome);
                if let Some(stop) = stop {
                    halted = Some(stop);
                    break;
                }
            }
            out.contacts_uploaded = Some(uploaded);
        }
        if halted.is_none()
            && let Some(upload) = &request.task_changes
        {
            let mut uploaded = TasksUploaded { account: request.account, email: request.email.clone(), ..Default::default() };
            for op in upload.ops.iter().take(MAX_CHANGES) {
                let (outcome, stop) = self.push_task(op).await;
                uploaded.outcomes.push(outcome);
                if let Some(stop) = stop {
                    halted = Some(stop);
                    break;
                }
            }
            out.tasks_uploaded = Some(uploaded);
        }
        if let Some(stop) = halted {
            return Err(Asked::Stop(stop));
        }
        // One budget per kind over all the mailboxes this run reads: the apply side counts the
        // lists of one account together, and two reads each within their own bound would turn
        // the whole answer away. What a mailbox leaves in the budget, the next may take.
        let mut calendar_room = mailcraft_model::remote::MAX_REMOTE_CALENDARS;
        let mut book_room = MAX_CONTACT_FOLDERS;
        // The account's own calendars, books and to-dos.
        if request.calendars {
            match self.read_calendars(request, mailbox, None, false, &mut calendar_room).await {
                Ok((list, events)) => {
                    out.calendars = Some(list);
                    out.events.extend(events);
                }
                Err(Asked::Stop(stop)) => return Err(Asked::Stop(stop)),
                Err(_) => out.errors.push("Couldn't read the calendars from the server".to_owned()),
            }
        }
        if request.contacts {
            match self.read_contacts(request.account, &request.email, mailbox, FolderOwner::Own, request.read_at, &mut book_room).await {
                Ok(downloads) => out.contacts.extend(downloads),
                Err(Asked::Stop(stop)) => return Err(Asked::Stop(stop)),
                Err(_) => out.errors.push("Couldn't read the contacts from the server".to_owned()),
            }
        }
        if request.tasks {
            match self.read_tasks(request.account, &request.email, mailbox).await {
                Ok(download) => out.tasks = Some(download),
                Err(Asked::Stop(stop)) => return Err(Asked::Stop(stop)),
                Err(_) => out.errors.push("Couldn't read the to-dos from the server".to_owned()),
            }
        }
        // Calendars and address books given by another mailbox's address.
        for shared in &request.shared {
            let address = shared.address.trim();
            if address.is_empty() {
                continue;
            }
            if shared.calendar {
                match self.read_calendars(request, Some(address), Some(address), true, &mut calendar_room).await {
                    Ok((mut list, events)) => {
                        if let Some(own) = out.calendars.as_mut() {
                            own.complete &= list.complete;
                            own.calendars.append(&mut list.calendars);
                        } else {
                            // Shared folders alone never describe the whole account.
                            list.complete = false;
                            out.calendars = Some(list);
                        }
                        out.events.extend(events);
                    }
                    Err(Asked::Stop(stop)) => return Err(Asked::Stop(stop)),
                    Err(_) => {
                        if let Some(list) = out.calendars.as_mut() {
                            list.complete = false;
                        }
                        out.errors.push("Couldn't read a calendar that was shared with the account".to_owned());
                    }
                }
            }
            if shared.contacts {
                match self
                    .read_contacts(
                        request.account,
                        &request.email,
                        Some(address),
                        FolderOwner::Person(address.to_owned()),
                        request.read_at,
                        &mut book_room,
                    )
                    .await
                {
                    Ok(downloads) => out.contacts.extend(downloads),
                    Err(Asked::Stop(stop)) => return Err(Asked::Stop(stop)),
                    Err(_) => out.errors.push("Couldn't read an address book that was shared with the account".to_owned()),
                }
            }
        }
        // The public folders' calendars and books the owner picked, and their listing when asked.
        if mailbox.is_none() {
            self.public_folders(request, out).await?;
        }
        Ok(())
    }

    /// The folder lists of a kind: the default folder, and every folder of that class below the
    /// top of the mailbox.
    async fn directory_folders(&mut self, kind: Kind, mailbox: Option<&str>) -> Result<(Option<FolderInfo>, Vec<FolderInfo>, bool), Asked> {
        let mut get = GetFolder::new(&[kind.distinguished()]).full();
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
        let mut all: Vec<FolderInfo> = Vec::new();
        let mut complete = false;
        let mut offset = 0u32;
        // Whether any page so far left a folder out unreadable: one dropped folder on an early
        // page must not be forgotten by a last page that read everything.
        let mut dropped = false;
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
            let before = page.folders.len();
            let next = page.next;
            dropped |= page.dropped;
            all.extend(page.folders.into_iter().filter(|folder| folder.class.eq_ignore_ascii_case(kind.class())));
            if page.last || before == 0 {
                // an unreadable folder would look like one the account no longer has
                complete = page.last && !dropped;
                break;
            }
            // The server's own offset: it counts what it sent, not just what could be read.
            offset = next.unwrap_or_else(|| offset.saturating_add(u32::try_from(before).unwrap_or(u32::MAX)));
        }
        if let Some(default) = &default
            && !all.iter().any(|folder| folder.id == default.id)
        {
            all.insert(0, default.clone());
        }
        Ok((default, all, complete))
    }

    /// The calendars of one mailbox, taking at most `room` of the account's remaining bound —
    /// own and shared mailboxes read into one account, and the apply side counts them together.
    async fn read_calendars(
        &mut self,
        request: &mailcraft_model::sync::EwsDirectoryRequest,
        mailbox: Option<&str>,
        owner_address: Option<&str>,
        shared: bool,
        room: &mut usize,
    ) -> Result<(CalendarsDownload, Vec<EventsDownload>), Asked> {
        let (default, folders, complete) = self.directory_folders(Kind::Calendar, mailbox).await?;
        let mut list = CalendarsDownload {
            account: request.account,
            email: request.email.clone(),
            complete: complete && folders.len() <= *room,
            ..Default::default()
        };
        let mut events = Vec::new();
        for folder in folders.iter().take(*room) {
            let main = default.as_ref().is_some_and(|default| default.id == folder.id);
            let remote_id = match (owner_address, main) {
                (Some(address), true) => mailcraft_model::remote::opened_id(address),
                (Some(_), false) => folder.id.as_str().to_owned(),
                (None, true) => String::new(),
                (None, false) => folder.id.as_str().to_owned(),
            };
            let name = if main && !shared { String::new() } else { clean_name(&folder.display_name, owner_address) };
            // (The list names a calendar by a real id even when its events come as the account's
            // main one, whose remote id is empty; `apply_calendars` still makes the main one's
            // origin empty.)
            let list_id = if main && !shared { folder.id.as_str().to_owned() } else { remote_id.clone() };
            list.calendars.push(RemoteCalendar {
                id: list_id,
                name,
                group: if shared { "Shared Calendars".to_owned() } else { "My Calendars".to_owned() },
                rights: folder.rights,
                owner: owner_address.map(|address| CalendarOwner { address: address.to_owned(), name: address.to_owned() }),
                main: !shared && main,
                ..Default::default()
            });
            let from = request.from.max(1);
            let to = request.to.max(from.saturating_add(1));
            let (mut download, complete) = self.read_events(folder, &remote_id, from, to, shared).await?;
            if !complete {
                list.complete = false;
            }
            download.account = request.account;
            download.email = request.email.clone();
            download.has_categories = true;
            download.has_options = true;
            events.push(download);
        }
        // Each calendar read costs one place of the account's budget.
        *room = room.saturating_sub(events.len());
        Ok((list, events))
    }

    pub(crate) async fn read_events(
        &mut self,
        folder: &FolderInfo,
        remote_id: &str,
        from: i64,
        to: i64,
        plain: bool,
    ) -> Result<(EventsDownload, bool), Asked> {
        let mut masters: Vec<RemoteEvent> = Vec::new();
        let mut by_uid: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        // The series themselves: `FindItem` without a view returns them, and their occurrences
        // are the `CalendarView` below.
        let mut offset = 0u32;
        let mut masters_complete = false;
        let mut unreadable = false;
        for _ in 0..MAX_PAGES {
            let find = directory::FindItems::new(Kind::Calendar, folder.id.as_str(), offset, 512).body(self.takes_text_body());
            let find = if plain { find.plain() } else { find };
            let page = self.ask(&find.element(), &|reply| find.answer(reply)).await?;
            let before = page.items.len();
            let last = page.last;
            let next = page.next;
            unreadable |= page.dropped;
            // Whether this page held a master that had to be left out: a list that ends exactly
            // at the bound on the last page left nothing out and may still call itself whole.
            let mut skipped = false;
            for item in page.items {
                if let Item::Event(event) = item
                    && event.kind == RemoteEventKind::SeriesMaster
                {
                    if masters.len() >= MAX_ITEMS {
                        skipped = true;
                        break;
                    }
                    if !event.uid.is_empty() {
                        by_uid.insert(event.uid.clone(), event.id.clone());
                    }
                    masters.push(*event);
                }
            }
            if last || before == 0 {
                // an unreadable master would look like a series the server dropped, and so would
                // one the bound left out
                masters_complete = last && !unreadable && !skipped;
                break;
            }
            if skipped || masters.len() >= MAX_ITEMS {
                // More series than this device keeps: take what came so far and ask for
                // no further page — a list over the bound would be thrown away whole
                // rather than kept cut. The download stays marked not whole.
                break;
            }
            offset = next.unwrap_or_else(|| offset.saturating_add(u32::try_from(before).unwrap_or(u32::MAX)));
        }
        let mut download = EventsDownload {
            account: 0,
            email: String::new(),
            calendar: remote_id.to_owned(),
            from,
            to,
            complete: masters_complete,
            events: Vec::new(),
            has_categories: true,
            has_options: true,
            ..Default::default()
        };
        download.events.extend(masters.into_iter().filter(|event| event.recurrence.is_some()));
        // CalendarView has no offset. A long appointment can overlap both halves of a
        // truncated view, so cover both time ranges and keep each returned item only once.
        let mut windows = vec![(from, to)];
        let mut seen = std::collections::HashSet::new();
        for _ in 0..MAX_PAGES {
            let Some((start, end)) = windows.pop() else { break };
            let find = directory::FindItems::new(Kind::Calendar, folder.id.as_str(), 0, 512).view(start, end).body(self.takes_text_body());
            let find = if plain { find.plain() } else { find };
            let page = self.ask(&find.element(), &|reply| find.answer(reply)).await?;
            if page.dropped {
                // an occurrence that couldn't be read must not read as one the server removed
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
                if let Item::Event(mut event) = item {
                    if !seen.insert(event.id.clone()) {
                        continue;
                    }
                    if matches!(event.kind, RemoteEventKind::Occurrence | RemoteEventKind::Exception) {
                        if let Some(master) = by_uid.get(&event.uid) {
                            event.series.clone_from(master);
                        } else {
                            // (A series master that could not be read: what is here is an event of
                            // its own, so that it is never taken for a day of a series that isn't
                            // known here.)
                            event.kind = RemoteEventKind::Single;
                        }
                    }
                    if event.kind != RemoteEventKind::SeriesMaster {
                        if download.events.len() >= MAX_ITEMS {
                            // cut, and said so: a list over the bound would be thrown away whole
                            download.complete = false;
                            return Ok((download, false));
                        }
                        download.events.push(*event);
                    }
                }
            }
        }
        download.complete &= windows.is_empty();
        let complete = download.complete;
        Ok((download, complete))
    }

    /// Every contacts folder of one mailbox, each as a list of its own. `read_at` is when the
    /// run started: a whole list read after a new contact was sent can say the server didn't
    /// make it ([`ContactsDownload::read_at`]). At most `room` of the account's remaining bound
    /// of folders is taken — own and shared mailboxes read into one account.
    async fn read_contacts(
        &mut self,
        account: mailcraft_model::Id,
        email: &str,
        mailbox: Option<&str>,
        owner: FolderOwner,
        read_at: i64,
        room: &mut usize,
    ) -> Result<Vec<ContactsDownload>, Asked> {
        let (default, folders, listed) = self.directory_folders(Kind::Contacts, mailbox).await?;
        let mut out = Vec::new();
        for folder in folders.iter().take(*room) {
            let main = default.as_ref().is_some_and(|default| default.id == folder.id);
            let name = if main && mailbox.is_none() { MAIN_FOLDER_NAME.to_owned() } else { clean_name(&folder.display_name, mailbox) };
            let mut download = ContactsDownload {
                account,
                email: email.to_owned(),
                complete: listed && folders.len() <= *room,
                contacts: Vec::new(),
                folder: Some(RemoteContactFolder {
                    id: if main { String::new() } else { folder.id.as_str().to_owned() },
                    name,
                    parent: String::new(),
                    owner: owner.clone(),
                    writable: folder.rights.can_edit(),
                }),
                read_at,
                ..Default::default()
            };
            let mut offset = 0u32;
            let mut finished = false;
            let mut unreadable = false;
            for _ in 0..MAX_PAGES {
                let find = directory::FindItems::new(Kind::Contacts, folder.id.as_str(), offset, 512).body(self.takes_text_body());
                let find = if mailbox.is_some() { find.plain() } else { find };
                let page = self.ask(&find.element(), &|reply| find.answer(reply)).await?;
                let before = page.items.len();
                let last = page.last;
                let next = page.next;
                unreadable |= page.dropped;
                for item in page.items {
                    if let Item::Contact(contact) = item {
                        download.contacts.push(*contact);
                        if download.contacts.len() >= mailcraft_model::remote::MAX_CONTACTS {
                            download.complete = false;
                            break;
                        }
                    }
                }
                if last || before == 0 || download.contacts.len() >= mailcraft_model::remote::MAX_CONTACTS {
                    // an unreadable cached contact would look like one the server deleted
                    finished = last && !unreadable && download.contacts.len() < mailcraft_model::remote::MAX_CONTACTS;
                    break;
                }
                offset = next.unwrap_or_else(|| offset.saturating_add(u32::try_from(before).unwrap_or(u32::MAX)));
            }
            download.complete &= finished;
            out.push(download);
        }
        // Each book read costs one place of the account's budget.
        *room = room.saturating_sub(out.len());
        Ok(out)
    }

    async fn read_tasks(&mut self, account: mailcraft_model::Id, email: &str, mailbox: Option<&str>) -> Result<TasksDownload, Asked> {
        let (_, folders, complete) = self.directory_folders(Kind::Tasks, mailbox).await?;
        let mut download = TasksDownload {
            account,
            email: email.to_owned(),
            complete: complete && folders.len() <= mailcraft_model::remote_tasks::MAX_TASK_LISTS,
            lists: Vec::new(),
            tasks: Vec::new(),
        };
        for folder in folders.iter().take(mailcraft_model::remote_tasks::MAX_TASK_LISTS) {
            download.lists.push(RemoteTaskList { id: folder.id.as_str().to_owned(), complete: false, shared: false });
            let mut offset = 0u32;
            let mut finished = false;
            let mut unreadable = false;
            for _ in 0..MAX_PAGES {
                let find = directory::FindItems::new(Kind::Tasks, folder.id.as_str(), offset, 512).body(self.takes_text_body());
                let find = if mailbox.is_some() { find.plain() } else { find };
                let page = self.ask(&find.element(), &|reply| find.answer(reply)).await?;
                let before = page.items.len();
                let last = page.last;
                let next = page.next;
                unreadable |= page.dropped;
                for item in page.items {
                    if let Item::Task(mut task) = item {
                        task.list = folder.id.as_str().to_owned();
                        download.tasks.push(*task);
                        if download.tasks.len() >= mailcraft_model::remote_tasks::MAX_TASKS {
                            download.complete = false;
                            return Ok(download);
                        }
                    }
                }
                if last || before == 0 {
                    // an unreadable task would look like one the server deleted
                    finished = last && !unreadable;
                    break;
                }
                offset = next.unwrap_or_else(|| offset.saturating_add(u32::try_from(before).unwrap_or(u32::MAX)));
            }
            if let Some(list) = download.lists.last_mut() {
                list.complete = finished;
            }
            download.complete &= finished;
        }
        Ok(download)
    }

    /// One event change to the server. Alongside the outcome it says whether the server stopped
    /// the run for good (a refused sign-in, a busy server past its retries, the line gone): the
    /// next upload must not start with fresh retry counters then.
    async fn push_event(&mut self, op: &mailcraft_model::remote::EventOp, zone: &str, email: &str) -> (EventOutcome, Option<Stop>) {
        let zone = op.fields.zones.as_ref().map(|zones| zones.start.as_str()).filter(|zone| !zone.trim().is_empty()).unwrap_or(zone);
        let mut outcome = EventOutcome { op: op.clone(), ..Default::default() };
        if op.remote.is_empty() && op.kind != mailcraft_model::remote::EventChangeKind::Create {
            outcome.result = EventResult::Refused;
            outcome.error = "the server's copy of this event is not known here".to_owned();
            return (outcome, None);
        }
        if matches!(op.kind, mailcraft_model::remote::EventChangeKind::Create | mailcraft_model::remote::EventChangeKind::Update)
            && let Some(why) = yearly_cadence_refused(op)
        {
            outcome.result = EventResult::Refused;
            outcome.error = why;
            return (outcome, None);
        }
        // A terminal stop met by the sender's follow-up after a create, kept for the run.
        let mut follow_stop: Option<Stop> = None;
        let result = match op.kind {
            mailcraft_model::remote::EventChangeKind::Respond => {
                if op.remote.is_empty() {
                    Err(Asked::Bad)
                } else {
                    let answer = match op.response {
                        mailcraft_model::Response::Accepted => Answer::Accept,
                        mailcraft_model::Response::Tentative => Answer::Tentative,
                        mailcraft_model::Response::Declined => Answer::Decline,
                        mailcraft_model::Response::None => Answer::Tentative,
                    };
                    let element = directory::meeting_answer(answer, &op.remote, &op.comment, op.send, op.proposed);
                    self.ask_once(&element, &|reply| directory::answered(reply)).await.map(|()| (op.remote.clone(), String::new()))
                }
            }
            mailcraft_model::remote::EventChangeKind::Forward => {
                if op.remote.is_empty() || op.to.is_empty() {
                    Err(Asked::Bad)
                } else {
                    let element = forward_item(&op.remote, &op.to, &op.comment, op.send);
                    self.ask_once(&element, &|reply| directory::answered(reply)).await.map(|()| (op.remote.clone(), String::new()))
                }
            }
            mailcraft_model::remote::EventChangeKind::Delete => {
                let element = directory::delete_item(Kind::Calendar, &op.remote, "", op.cancel, false);
                self.ask(&element, &|reply| directory::deleted(reply)).await.map(|()| (String::new(), String::new()))
            }
            mailcraft_model::remote::EventChangeKind::Create | mailcraft_model::remote::EventChangeKind::Update => {
                let event = event_from_fields(op, zone);
                if op.kind == mailcraft_model::remote::EventChangeKind::Create {
                    let folder = (!op.calendar.is_empty()).then_some(op.calendar.as_str());
                    // The appointment is the account's own: its organizer is its owner, which a
                    // server doesn't always fill in by itself (see `calendar_item`).
                    let sender = mailcraft_model::Address::new(email, email);
                    let element =
                        directory::create_item(Kind::Calendar, folder, None, directory::calendar_item(&event, zone, Some(&sender)), op.send);
                    let made = self.ask_once(&element, &|reply| directory::saved(reply, "CreateItem")).await;
                    let made = match made {
                        // A server that doesn't take those properties still takes the appointment.
                        Err(Asked::Code(
                            ResponseCode::InvalidPropertyRequest | ResponseCode::InvalidPropertyForOperation | ResponseCode::SchemaValidation,
                        )) => {
                            log::info!("ews calendar: the server refused an appointment's sender properties; it is made without them");
                            let element = directory::create_item(Kind::Calendar, folder, None, directory::calendar_item(&event, zone, None), op.send);
                            self.ask_once(&element, &|reply| directory::saved(reply, "CreateItem")).await
                        }
                        other => other,
                    };
                    match made {
                        // Once more as a change: a server that ignored them in the create (some
                        // Grommunio versions do) then keeps the organizer, and the appointment is
                        // not left without one. The appointment stands even when this fails — but
                        // a terminal stop is kept for the run, which must not go on into it.
                        Ok((id, key)) if !id.is_empty() => {
                            let change = directory::sender_change(&id, &key, &sender);
                            match self.ask_once(&change, &|reply| directory::saved(reply, "UpdateItem")).await {
                                // A confirmed follow-up moved the item: the version kept is the
                                // one it confirmed, so the next change doesn't start from a key
                                // the server has already turned.
                                Ok((_, fresh)) if !fresh.is_empty() => Ok((id, fresh)),
                                Ok(_) => Ok((id, key)),
                                Err(Asked::Stop(stop)) => {
                                    follow_stop = Some(stop);
                                    Ok((id, key))
                                }
                                Err(_) => Ok((id, key)),
                            }
                        }
                        other => other,
                    }
                } else {
                    let element = directory::update_event(&op.fields, &op.remote, "", op.send, zone);
                    self.ask(&element, &|reply| directory::acknowledged(reply, "UpdateItem")).await.map(|()| (String::new(), String::new()))
                }
            }
        };
        let mut stopped = None;
        match result {
            Ok((id, key)) => {
                outcome.result = EventResult::Done;
                if !id.is_empty() {
                    outcome.remote = id;
                } else if op.kind == mailcraft_model::remote::EventChangeKind::Create {
                    // (A create always gives an id; without one nothing can find it again.)
                    outcome.result = EventResult::Failed;
                    outcome.error = "the server didn't say which event it made".to_owned();
                }
                outcome.change_key = key;
            }
            Err(Asked::Code(ResponseCode::ItemNotFound | ResponseCode::FolderNotFound)) => outcome.result = EventResult::Gone,
            Err(Asked::Code(ResponseCode::AccessDenied)) => outcome.result = EventResult::Denied,
            Err(Asked::Code(ResponseCode::ServerBusy)) => outcome.result = EventResult::Failed,
            Err(Asked::Stop(stop)) => {
                outcome.result = EventResult::Failed;
                match stop {
                    Stop::Busy(seconds) => outcome.retry_after = Some(seconds.max(1)),
                    Stop::Auth => outcome.error = "the server turned the sign-in down".to_owned(),
                    Stop::Unreachable | Stop::Tls => outcome.error = "the server couldn't be reached".to_owned(),
                    Stop::Cancelled => outcome.error = "the run was stopped".to_owned(),
                    Stop::Line(text) => outcome.error = text.to_owned(),
                }
                stopped = Some(stop);
            }
            Err(Asked::Code(_)) => {
                outcome.result = EventResult::Refused;
                outcome.error = "the server won't do it".to_owned();
            }
            Err(_) => {
                outcome.result = EventResult::Failed;
                outcome.error = "the server's answer couldn't be used".to_owned();
            }
        }
        // The outcome says what became of this change; the follow-up's stop says the run ends here.
        let stopped = stopped.or(follow_stop);
        (outcome, stopped)
    }

    /// Tell the server about one contact change. A change writes only the fields the note names
    /// (see [`directory::update_contact`]); a new contact is sent whole, and its answer names the
    /// id the server made it under. The run's `mailbox` is the mailbox opened under this account,
    /// if any: its main contacts folder is the account's own for everything else, and the one
    /// asked for here.
    async fn push_contact(&mut self, op: &ContactOp, mailbox: Option<&str>) -> (ContactOutcome, Option<Stop>) {
        let mut outcome = ContactOutcome { op: op.clone(), ..Default::default() };
        let result = match op.kind {
            ContactChangeKind::Create => {
                let folder = (!op.folder.is_empty()).then_some(op.folder.as_str());
                let in_mailbox = op.owner.address().or(mailbox);
                let element = directory::create_item(Kind::Contacts, folder, in_mailbox, directory::contact_item(&op.values), false);
                self.ask_once(&element, &|reply| directory::saved(reply, "CreateItem")).await
            }
            ContactChangeKind::Change | ContactChangeKind::Delete if op.remote.is_empty() => Err(Asked::Bad),
            ContactChangeKind::Change => {
                let element = directory::update_contact(&op.fields, &op.values, &op.remote, &op.values.change_key);
                self.ask(&element, &|reply| directory::saved(reply, "UpdateItem")).await
            }
            ContactChangeKind::Delete => {
                let element = directory::delete_item(Kind::Contacts, &op.remote, &op.values.change_key, false, false);
                self.ask(&element, &|reply| directory::deleted(reply)).await.map(|()| (String::new(), String::new()))
            }
        };
        let mut stopped = None;
        match result {
            Ok((id, key)) => {
                outcome.result = ContactResult::Done;
                outcome.remote = id;
                outcome.change_key = key;
            }
            Err(Asked::Code(ResponseCode::ItemNotFound | ResponseCode::FolderNotFound | ResponseCode::NonExistentMailbox)) => {
                outcome.result = ContactResult::Gone
            }
            Err(Asked::Code(ResponseCode::AccessDenied)) => outcome.result = ContactResult::Denied,
            // the server has a newer copy, or can't reconcile this one: put its own back here
            Err(Asked::Code(ResponseCode::StaleObject | ResponseCode::IrresolvableConflict)) => {
                outcome.result = ContactResult::Refused;
                outcome.error = "the server's copy changed since it was read here".to_owned();
            }
            Err(Asked::Code(ResponseCode::ChangeKeyRequired | ResponseCode::InvalidChangeKey)) => {
                outcome.result = ContactResult::Failed;
                outcome.error = "the server wants a newer copy of this contact".to_owned();
            }
            Err(Asked::Code(ResponseCode::ServerBusy)) => outcome.result = ContactResult::Failed,
            Err(Asked::Stop(stop)) => {
                outcome.result = ContactResult::Failed;
                match stop {
                    Stop::Busy(seconds) => outcome.retry_after = Some(seconds.max(1)),
                    Stop::Auth => outcome.error = "the server turned the sign-in down".to_owned(),
                    Stop::Unreachable | Stop::Tls => outcome.error = "the server couldn't be reached".to_owned(),
                    Stop::Cancelled => outcome.error = "the run was stopped".to_owned(),
                    Stop::Line(text) => outcome.error = text.to_owned(),
                }
                stopped = Some(stop);
            }
            Err(Asked::Code(_)) => {
                outcome.result = ContactResult::Refused;
                outcome.error = "the server won't do it".to_owned();
            }
            Err(_) => {
                outcome.result = ContactResult::Failed;
                outcome.error = "the server's answer couldn't be used".to_owned();
            }
        }
        (outcome, stopped)
    }

    async fn push_task(&mut self, op: &mailcraft_model::remote_tasks::TaskOp) -> (TaskOutcome, Option<Stop>) {
        let mut outcome = TaskOutcome { kind: op.kind, task: op.task, patch: op.patch.clone(), ..Default::default() };
        if op.id.is_empty() && op.kind != TaskOpKind::Create {
            outcome.result = TaskResult::Refused;
            outcome.error = "the server's copy of this to-do is not known here".to_owned();
            return (outcome, None);
        }
        let task = task_from_patch(op);
        let result = match op.kind {
            TaskOpKind::Delete => {
                let element = directory::delete_item(Kind::Tasks, &op.id, "", false, false);
                self.ask(&element, &|reply| directory::deleted(reply)).await.map(|()| (String::new(), String::new()))
            }
            TaskOpKind::Create => {
                let folder = (!op.list.is_empty()).then_some(op.list.as_str());
                let element = directory::create_item(Kind::Tasks, folder, None, directory::task_item(&task), false);
                self.ask_once(&element, &|reply| directory::saved(reply, "CreateItem")).await
            }
            TaskOpKind::Update => {
                let element = directory::update_task(&op.patch, &op.id, "");
                self.ask(&element, &|reply| directory::acknowledged(reply, "UpdateItem")).await.map(|()| (String::new(), String::new()))
            }
        };
        let mut stopped = None;
        match result {
            Ok((id, key)) => {
                outcome.result = TaskResult::Done;
                if !id.is_empty() {
                    outcome.id = id;
                } else if op.kind == TaskOpKind::Create {
                    outcome.result = TaskResult::Failed;
                    outcome.error = "the server didn't say which to-do it made".to_owned();
                }
                outcome.change_key = key;
                // (A to-do made in the server's default list has no id of its own for the list
                // here; the next download gives it the folder's id.)
                outcome.list = if op.list.is_empty() { "tasks".to_owned() } else { op.list.clone() };
            }
            Err(Asked::Code(ResponseCode::ItemNotFound | ResponseCode::FolderNotFound)) => outcome.result = TaskResult::Gone,
            Err(Asked::Code(ResponseCode::AccessDenied)) => outcome.result = TaskResult::Denied,
            Err(Asked::Stop(stop)) => {
                outcome.result = TaskResult::Failed;
                match stop {
                    // (A to-do outcome carries no wait of its own; the run says how long.)
                    Stop::Busy(_) => {}
                    Stop::Auth => outcome.error = "the server turned the sign-in down".to_owned(),
                    Stop::Unreachable | Stop::Tls => outcome.error = "the server couldn't be reached".to_owned(),
                    Stop::Cancelled => outcome.error = "the run was stopped".to_owned(),
                    Stop::Line(text) => outcome.error = text.to_owned(),
                }
                stopped = Some(stop);
            }
            Err(Asked::Code(_)) => {
                outcome.result = TaskResult::Refused;
                outcome.error = "the server won't do it".to_owned();
            }
            Err(_) => {
                outcome.result = TaskResult::Failed;
                outcome.error = "the server's answer couldn't be used".to_owned();
            }
        }
        (outcome, stopped)
    }
}

/// A name a folder is shown under; a shared one says whose it is.
fn clean_name(name: &str, owner: Option<&str>) -> String {
    let name = name.chars().filter(|c| !c.is_control()).take(255).collect::<String>();
    match owner {
        Some(address) if !name.is_empty() => format!("{name} ({address})"),
        Some(address) => address.to_owned(),
        None if name.is_empty() => "Calendar".to_owned(),
        None => name,
    }
}

/// An event from the fields an upload says.
/// Why this event's repeat rule has no shape an Exchange server knows, if it has none: neither
/// yearly pattern in the schema carries an `Interval` — a rule every two years sent as a yearly
/// one would quietly repeat too often. Such a rule is refused; an annual one (`interval` 0 or 1)
/// goes through.
fn yearly_cadence_refused(op: &mailcraft_model::remote::EventOp) -> Option<String> {
    let rule = op.fields.repeat.as_ref().and_then(|repeat| repeat.rule.as_ref())?;
    (matches!(rule.freq, mailcraft_model::Freq::Yearly) && rule.interval > 1)
        .then(|| format!("a rule that repeats every {} years is not one an Exchange server can keep", rule.interval))
}

fn event_from_fields(op: &mailcraft_model::remote::EventOp, _zone: &str) -> RemoteEvent {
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
        // The event's own zones go with it (the end's only when it names one of its own); the
        // mailbox's zone is the fallback in `calendar_item`.
        start_zone: fields.zones.as_ref().map(|zones| zones.start.clone()).unwrap_or_default(),
        end_zone: fields.zones.as_ref().filter(|zones| zones.end != zones.start).map(|zones| zones.end.clone()).unwrap_or_default(),
        ..RemoteEvent::default()
    }
}

/// A to-do from the patch an upload says.
fn task_from_patch(op: &mailcraft_model::remote_tasks::TaskOp) -> RemoteTask {
    let patch = &op.patch;
    RemoteTask {
        id: op.id.clone(),
        list: op.list.clone(),
        title: patch.title.clone().unwrap_or_default(),
        notes: patch.notes.clone().unwrap_or_default(),
        start: patch.start.flatten(),
        due: patch.due.flatten(),
        completed: patch.completed.flatten(),
        importance: patch.importance.unwrap_or_default(),
        categories: patch.categories.clone().unwrap_or_default(),
        reminder: patch.reminder.flatten(),
        change_key: String::new(),
    }
}

/// `CreateItem` with a `ForwardItem` for a meeting sent on to other people: it goes out when
/// `send` says so — a `CreateItem` without a disposition is saved and never sent. The parts come
/// in the schema's order: who to, the item forwarded, the note as the new body.
fn forward_item(id: &str, to: &[mailcraft_model::Address], comment: &str, send: bool) -> Element {
    let mut item = Element::new("t:ForwardItem");
    let people: Vec<&mailcraft_model::Address> = to.iter().filter(|address| !address.email.trim().is_empty()).collect();
    if !people.is_empty() {
        let recipients = people.into_iter().fold(Element::new("t:ToRecipients"), |list, address| {
            let mut mailbox = Element::new("t:Mailbox");
            if !address.name.trim().is_empty() {
                mailbox = mailbox.child(Element::new("t:Name").text(address.name.trim()));
            }
            list.child(mailbox.child(Element::new("t:EmailAddress").text(address.email.trim())))
        });
        item = item.child(recipients);
    }
    item = item.child(Element::new("t:ReferenceItemId").attr("Id", id));
    if !comment.trim().is_empty() {
        // (`NewBodyContent`, not `Body`: the note is new, the forwarded item's own body stays.)
        item = item.child(Element::new("t:NewBodyContent").attr("BodyType", "Text").text(comment.trim()));
    }
    Element::new("m:CreateItem")
        .attr("MessageDisposition", if send { "SendAndSaveCopy" } else { "SaveOnly" })
        .child(Element::new("m:Items").child(item))
}

#[cfg(test)]
#[path = "directory_run_tests.rs"]
mod tests;
