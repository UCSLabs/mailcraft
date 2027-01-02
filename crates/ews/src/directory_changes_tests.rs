// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! #2594: a calendar or contacts folder the server says nothing changed in since the last run
//! read it isn't read again. The run asks where each is at first (`SyncFolderItems`, by ids); one
//! unchanged comes back as a list that changes nothing, and keeps where it is at. A change, a
//! stretch moved by a day, or a server that can't say, and it is read whole, as before.

use std::future::Future;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use mailcraft_model::sync::{EwsCalendarState, EwsDirectoryRequest, EwsDirectoryResult, EwsFolderState};

use super::*;

const DAY: i64 = 86_400;
const FROM: i64 = 1_791_000_000;
const TO: i64 = 1_793_000_000;

/// The stand-in, whose calendar and contacts folders are at `version`: asked from a state it gave
/// at that version, nothing changed; from any other, one change. As an Exchange server does, it
/// gives a new state with every answer (`S{version}.{answer}`), when nothing changed too, and goes
/// on answering for the older ones. Every request is written down.
struct Versioned {
    standin: crate::standin::StandIn,
    version: AtomicU32,
    answers: AtomicU32,
    /// `SyncFolderItems` is refused, as by a server that won't sync those folders.
    refuse: AtomicBool,
    /// How many answers it takes to go through a folder's items from the start (each but the last
    /// goes as far as `P{n}`).
    pages: AtomicU32,
    bodies: Mutex<Vec<String>>,
}

impl Versioned {
    fn new() -> Self {
        Self {
            standin: crate::standin::StandIn::new(),
            version: AtomicU32::new(1),
            answers: AtomicU32::new(0),
            refuse: AtomicBool::new(false),
            pages: AtomicU32::new(1),
            bodies: Mutex::new(Vec::new()),
        }
    }

    /// How many requests since the last time asked had `what` in them.
    fn asked(&self, what: &str) -> usize {
        let mut bodies = self.bodies.lock().unwrap();
        let n = bodies.iter().filter(|b| b.contains(what)).count();
        bodies.clear();
        n
    }
}

impl crate::http::HttpExchange for Versioned {
    fn exchange(&self, request: &crate::http::HttpRequest) -> impl Future<Output = Result<crate::http::HttpResponse, crate::http::TransportError>> {
        let body = String::from_utf8_lossy(request.body()).into_owned();
        self.bodies.lock().unwrap().push(body.clone());
        let answer = body.contains("<m:SyncFolderItems").then(|| {
            if self.refuse.load(Ordering::Relaxed) {
                return crate::standin::response(
                    "SyncFolderItems",
                    r#"<m:SyncFolderItemsResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorInvalidOperation</m:ResponseCode></m:SyncFolderItemsResponseMessage>"#,
                );
            }
            let at = body.split("<m:SyncState>").nth(1).and_then(|rest| rest.split('<').next()).unwrap_or_default();
            let through = at.strip_prefix('P').map_or(0, |n| n.parse::<u32>().unwrap()) + 1;
            if !at.starts_with('S') && through < self.pages.load(Ordering::Relaxed) {
                return crate::standin::response(
                    "SyncFolderItems",
                    &format!(
                        r#"<m:SyncFolderItemsResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:SyncState>P{through}</m:SyncState><m:IncludesLastItemInRange>false</m:IncludesLastItemInRange><m:Changes><t:Create><t:CalendarItem><t:ItemId Id="any" /></t:CalendarItem></t:Create></m:Changes></m:SyncFolderItemsResponseMessage>"#
                    ),
                );
            }
            let version = format!("S{}.", self.version.load(Ordering::Relaxed));
            let now = format!("{version}{}", self.answers.fetch_add(1, Ordering::Relaxed));
            let changes = if body.contains(&format!("<m:SyncState>{version}")) { "" } else { r#"<t:Create><t:CalendarItem><t:ItemId Id="any" /></t:CalendarItem></t:Create>"# };
            crate::standin::response(
                "SyncFolderItems",
                &format!(
                    r#"<m:SyncFolderItemsResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:SyncState>{now}</m:SyncState><m:IncludesLastItemInRange>true</m:IncludesLastItemInRange><m:Changes>{changes}</m:Changes></m:SyncFolderItemsResponseMessage>"#
                ),
            )
        });
        // (A contact of another device's, whose address the last read left out.)
        let answer = answer.or_else(|| {
            let has = r#"<t:PhysicalAddresses><t:Entry Key="Home"><t:Street>2 Mill Lane</t:Street></t:Entry></t:PhysicalAddresses>"#;
            let contact = format!(r#"<t:Contact><t:ItemId Id="left-out" ChangeKey="k-1"/>{has}</t:Contact>"#);
            let changed = r#"<t:Contact><t:ItemId Id="left-out" ChangeKey="k-2"/></t:Contact>"#;
            let answers = [("GetItem", contact.as_str()), ("UpdateItem", changed)];
            let asked = answers.into_iter().find(|(operation, _)| body.contains(&format!("<m:{operation}")) && body.contains(r#"Id="left-out""#));
            asked.map(|(operation, contact)| super::rules_tests::ok(operation, contact))
        });
        let standin = &self.standin;
        async move {
            match answer {
                Some(reply) => Ok(crate::http::HttpResponse::new(200, reply.into_bytes())),
                None => standin.exchange(request).await,
            }
        }
    }
}

fn request(calendar_states: Vec<EwsCalendarState>, contact_states: Vec<EwsFolderState>, from: i64, to: i64) -> EwsDirectoryRequest {
    EwsDirectoryRequest {
        account: 1,
        email: "ada@example.org".into(),
        url: "http://127.0.0.1/EWS/Exchange.asmx".into(),
        calendars: true,
        contacts: true,
        from,
        to,
        calendar_states,
        contact_states,
        ..Default::default()
    }
}

fn run(server: &Versioned, request: &EwsDirectoryRequest) -> EwsDirectoryResult {
    let client = crate::Client::new("http://127.0.0.1/EWS/Exchange.asmx", crate::Secret::new(crate::standin::AUTHORIZATION)).unwrap();
    let cancel = AtomicBool::new(false);
    let result = crate::standin::block_on(sync_directory(&client, server, request, &cancel, &mut |_| true)).unwrap();
    assert!(result.errors.is_empty(), "{}", result.errors.join("; "));
    assert!(result.check().is_ok());
    result
}

/// What a run says it is read up to, as the next run is asked with it.
fn kept(result: &EwsDirectoryResult) -> (Vec<EwsCalendarState>, Vec<EwsFolderState>) {
    let contacts = result
        .contacts
        .iter()
        .filter(|d| !d.delta.is_empty())
        .map(|d| EwsFolderState { folder: d.folder.as_ref().map(|f| f.id.clone()).unwrap_or_default(), state: d.delta.clone() })
        .collect();
    (result.calendar_states.clone(), contacts)
}

#[test]
fn an_unchanged_calendar_and_address_book_are_not_read_again() {
    let server = Versioned::new();
    // The first run reads everything, and says where each folder is at.
    let first = run(&server, &EwsDirectoryRequest { read_at: 1_800_000_000, ..request(Vec::new(), Vec::new(), FROM, TO) });
    assert!(server.asked("<m:FindItem") > 0, "read whole");
    assert!(first.events.iter().all(|d| d.read_at == 1_800_000_000), "each says when the run started");
    assert!(!first.events.is_empty() && first.events.iter().all(|d| !d.unchanged && d.complete));
    assert_eq!(first.calendar_states.len(), first.events.len());
    assert!(first.calendar_states.iter().all(|c| c.state.starts_with("S1.") && (c.from, c.to) == (FROM, TO)));
    assert!(!first.contacts.is_empty() && first.contacts.iter().all(|d| d.delta.starts_with("S1.") && d.complete));
    let (calendars, contacts) = kept(&first);

    // Nothing changed: nothing is read, and nothing here changes. (A stretch within the one read.)
    let second = run(&server, &EwsDirectoryRequest { read_at: 1_800_000_900, ..request(calendars.clone(), contacts.clone(), FROM + 600, TO) });
    assert_eq!(server.asked("<m:FindItem") + server.asked("<m:GetItem"), 0, "nothing read");
    assert!(second.events.iter().all(|d| d.read_at == 1_800_000_900), "one that didn't change too");
    assert!(second.events.iter().all(|d| d.unchanged && d.complete && d.events.is_empty() && (d.from, d.to) == (FROM + 600, TO)));
    assert_eq!(second.events.len(), first.events.len());
    assert!(second.calendar_states.iter().all(|c| (c.from, c.to) == (FROM, TO)), "still read for the stretch it was read for");
    assert_eq!(second.calendars_unchanged_since, calendars, "each with where it was asked from");
    assert!(second.contacts.iter().all(|d| !d.complete && d.contacts.is_empty() && d.folder.is_some()));
    assert_eq!(second.contacts.len(), first.contacts.len());
    assert_eq!(second.contacts_unchanged_since, contacts, "each with the position it was asked from");
    // (The server gave a new state all the same. An address book's is kept in the mailbox, which a
    // run that found nothing is not to change: it stays at the one it was asked from.)
    let (calendars, positions) = kept(&second);
    assert_eq!(positions, contacts, "where each address book is at doesn't move while nothing changes");

    // A change there, since that older position: read whole again.
    server.version.store(2, Ordering::Relaxed);
    let third = run(&server, &request(calendars.clone(), contacts.clone(), FROM, TO));
    assert!(server.asked("<m:FindItem") > 0);
    assert!(third.events.iter().all(|d| !d.unchanged) && third.calendar_states.iter().all(|c| c.state.starts_with("S2.")));
    assert!(third.contacts.iter().all(|d| d.complete && d.delta.starts_with("S2.")), "and each is at its new position");
}

/// #3464: a change that waits because the server has a postal address the last read left out waits
/// for a read that brings it. The address book is read then, though nothing in it changed: nothing
/// else would bring the address, and the change would wait until something did (CodeRabbit on #3473).
#[test]
fn an_address_book_with_a_change_that_waits_for_an_address_is_read_though_unchanged() {
    use mailcraft_model::contact_sync::{ContactChangeKind, ContactField, ContactOp, ContactResult, ContactsUpload};
    use mailcraft_model::{PostalAddress, remote::RemoteContact};

    let server = Versioned::new();
    let (calendars, contacts) = kept(&run(&server, &request(Vec::new(), Vec::new(), FROM, TO)));
    server.asked("");
    let street = |label: &str, street: &str| PostalAddress { label: label.into(), street: street.into(), ..Default::default() };
    for (known, waits) in [(vec![], true), (vec![street("home", "2 Mill Lane")], false)] {
        let op = ContactOp {
            kind: ContactChangeKind::Change,
            contact: 8,
            remote: "left-out".into(),
            known_addresses: Some(known),
            fields: [ContactField::Addresses].into(),
            values: RemoteContact { change_key: "k-1".into(), addresses: vec![street("work", "1 Navy Yard")], ..Default::default() },
            ..Default::default()
        };
        let upload = ContactsUpload { account: 1, email: "ada@example.org".into(), ops: vec![op] };
        let result = run(&server, &EwsDirectoryRequest { contact_changes: Some(upload), ..request(calendars.clone(), contacts.clone(), FROM, TO) });
        let outcome = &result.contacts_uploaded.as_ref().unwrap().outcomes[0];
        let (result_wanted, change_key) = if waits { (ContactResult::Failed, "") } else { (ContactResult::Done, "k-2") };
        assert_eq!((outcome.result, outcome.change_key.as_str(), outcome.error.as_str()), (result_wanted, change_key, ""), "{outcome:?}");
        // The main address book, which the contact is in, is read whole; everything else is left.
        let (main, others): (Vec<_>, Vec<_>) = result.contacts.iter().partition(|d| d.folder.as_ref().is_some_and(|f| f.id.is_empty()));
        assert_eq!((main.len(), main[0].complete), (1, waits));
        assert!(others.iter().all(|d| !d.complete && d.contacts.is_empty()) && result.events.iter().all(|d| d.unchanged));
        assert_eq!(result.contacts_unchanged_since.iter().any(|since| since.folder.is_empty()), !waits);
        assert_eq!(server.asked("<m:FindItem") > 0, waits);
    }
}

#[test]
fn a_calendar_is_read_again_once_its_stretch_has_moved_a_day_or_reaches_further() {
    let server = Versioned::new();
    let (calendars, contacts) = kept(&run(&server, &request(Vec::new(), Vec::new(), FROM, TO)));
    server.asked("");
    // (A second further on was never read: what is in it may be missing here, #3027 review.)
    for (from, to) in [(FROM + DAY, TO + DAY), (FROM - 1, TO), (FROM, TO + 1)] {
        let result = run(&server, &request(calendars.clone(), contacts.clone(), from, to));
        assert!(result.events.iter().all(|d| !d.unchanged), "{from}..{to}");
        // (The address books have no stretch: still unchanged.)
        assert!(result.contacts.iter().all(|d| !d.complete && d.contacts.is_empty()));
    }
}

#[test]
fn a_server_that_cant_say_what_changed_is_read_whole_and_nothing_is_kept() {
    let server = Versioned::new();
    let (calendars, contacts) = kept(&run(&server, &request(Vec::new(), Vec::new(), FROM, TO)));
    server.refuse.store(true, Ordering::Relaxed);
    let result = run(&server, &request(calendars, contacts, FROM, TO));
    assert!(result.events.iter().all(|d| !d.unchanged && d.complete));
    assert!(result.calendar_states.is_empty());
    assert!(result.contacts.iter().all(|d| d.complete && d.delta.is_empty()));
}

/// `request` with no state of what was read, as while a change is looked for or after an undo, but
/// with where the server said each folder was.
fn read_anyway(last: &EwsDirectoryResult) -> EwsDirectoryRequest {
    EwsDirectoryRequest {
        calendar_places: last.calendar_places.clone(),
        contact_places: last.contact_places.clone(),
        ..request(Vec::new(), Vec::new(), FROM, TO)
    }
}

#[test]
fn a_folder_read_whatever_changed_isnt_gone_through_from_the_start_each_time() {
    let server = Versioned::new();
    server.pages.store(5, Ordering::Relaxed);
    let first = run(&server, &request(Vec::new(), Vec::new(), FROM, TO));
    let folders = first.events.len() + first.contacts.len();
    assert_eq!(server.asked("<m:SyncFolderItems"), 5 * folders, "the first time there is no other way");
    let second = run(&server, &read_anyway(&first));
    assert_eq!(server.asked("<m:SyncFolderItems"), folders, "asked once of each, from where it was");
    // Read whole all the same, though nothing had changed, and kept as read up to where it is.
    assert!(second.events.iter().all(|d| !d.unchanged && d.complete) && second.contacts.iter().all(|d| d.complete));
    assert!(second.contacts_unchanged_since.is_empty() && second.calendars_unchanged_since.is_empty());
    assert_eq!((second.calendar_states.len(), kept(&second).1.len()), (first.events.len(), first.contacts.len()));
}

#[test]
fn a_folder_with_more_in_it_than_one_run_goes_through_is_gone_on_with_by_the_next() {
    let server = Versioned::new();
    server.pages.store(250, Ordering::Relaxed);
    let first = run(&server, &request(Vec::new(), Vec::new(), FROM, TO));
    let folders = first.events.len() + first.contacts.len();
    assert_eq!(server.asked("<m:SyncFolderItems"), 200 * folders);
    assert!(first.calendar_states.is_empty() && kept(&first).1.is_empty(), "where it is at isn't known yet");
    let second = run(&server, &read_anyway(&first));
    assert_eq!(server.asked("<m:SyncFolderItems"), 50 * folders, "the rest, not all of it again");
    assert_eq!((second.calendar_states.len(), kept(&second).1.len()), (first.events.len(), first.contacts.len()));
}

#[test]
fn a_place_the_server_wont_answer_from_is_not_asked_from_again() {
    let server = Versioned::new();
    let first = run(&server, &request(Vec::new(), Vec::new(), FROM, TO));
    server.refuse.store(true, Ordering::Relaxed);
    let refused = run(&server, &read_anyway(&first));
    let places = [refused.calendar_places, refused.contact_places].concat();
    assert_eq!(places.len(), first.events.len() + first.contacts.len());
    assert!(places.iter().all(|place| place.state.is_empty()));
}

/// What is asked for of a contact, by the reader that asks for it. When this fails, what a contact
/// is read as has changed: raise [`mailcraft_model::contact_sync::EWS_CONTACT_READER`] with it (for
/// a change in how an answer is read or merged too, which this can't see), or a contacts folder
/// nothing changes in keeps what the reader before made of it (#3027 review).
#[test]
fn another_field_asked_for_of_a_contact_is_another_reader() {
    let op = directory::GetContactItems::new(&[("contact-1".to_owned(), "CK1".to_owned())]);
    let asked = op.element().write();
    let fields: Vec<&str> = asked.split("FieldURI=\"").skip(1).filter_map(|rest| rest.split('"').next()).collect();
    let of_reader_2 = "item:Body item:Categories item:LastModifiedTime contacts:DisplayName contacts:GivenName contacts:MiddleName \
        contacts:Surname contacts:Nickname contacts:CompanyName contacts:JobTitle contacts:Department contacts:EmailAddresses \
        contacts:PhoneNumbers contacts:PhysicalAddresses contacts:Birthday contacts:BusinessHomePage";
    // (Each part of an address, under each of its three keys.)
    let parts = " contacts:PhysicalAddress:Street contacts:PhysicalAddress:City contacts:PhysicalAddress:State \
        contacts:PhysicalAddress:PostalCode contacts:PhysicalAddress:CountryOrRegion";
    assert_eq!((mailcraft_model::contact_sync::EWS_CONTACT_READER, fields.join(" ")), (2, format!("{of_reader_2}{}", parts.repeat(3))));
}
