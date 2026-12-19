// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! #2594: where an Exchange server account's calendars and address books were read up to goes
//! with its next request, a calendar or a folder the server found unchanged changes nothing
//! here, and where a calendar is at is kept from a run that went through, for this opening of the
//! mailbox alone.

use mailcraft_model::Rights;
use mailcraft_model::contact_sync::RemoteContactFolder;
use mailcraft_model::remote::{CalendarsDownload, ContactsDownload, EventsDownload, RemoteCalendar, RemoteContact, RemoteEvent, RemoteEventKind};
use mailcraft_model::sync::EwsCalendarState;
use serde_json::json;

use super::*;

const ME: &str = "ada@example.org";
const URL: &str = "https://exchange.example.org/EWS/Exchange.asmx";

fn session() -> (Session, Id) {
    let mut s = Session::empty();
    let added = s.run("account.add", &json!({"email": ME, "kind": "exchange", "ews": {"url": URL}})).unwrap();
    (s, added["id"].as_u64().unwrap())
}

fn state(state: &str, from: i64, to: i64) -> EwsCalendarState {
    EwsCalendarState { calendar: String::new(), state: state.into(), from, to }
}

/// A run's result: the main calendar with one event (or found unchanged), and the main address
/// book with one contact (or found unchanged), each read up to `at`.
fn result(account: Id, unchanged: bool, at: &str, from: i64, to: i64) -> EwsDirectoryResult {
    let calendars = CalendarsDownload {
        account,
        email: ME.into(),
        complete: true,
        calendars: vec![RemoteCalendar { id: "AAMkCalendar".into(), main: true, rights: Rights::Edit, ..Default::default() }],
        ..Default::default()
    };
    let event = RemoteEvent {
        id: "event-1".into(),
        title: "Budget review".into(),
        start: from + 100,
        end: from + 700,
        kind: RemoteEventKind::Single,
        ..Default::default()
    };
    let events = EventsDownload {
        account,
        email: ME.into(),
        from,
        to,
        complete: true,
        unchanged,
        events: if unchanged { Vec::new() } else { vec![event] },
        ..Default::default()
    };
    let book = RemoteContactFolder { name: "Contacts".into(), writable: true, ..Default::default() };
    let contact = RemoteContact { id: "contact-1".into(), display_name: "Kit Lee".into(), ..Default::default() };
    let contacts = ContactsDownload {
        account,
        email: ME.into(),
        complete: !unchanged,
        contacts: if unchanged { Vec::new() } else { vec![contact] },
        folder: Some(book),
        delta: at.into(),
        ..Default::default()
    };
    EwsDirectoryResult {
        account,
        email: ME.into(),
        calendars: Some(calendars),
        events: vec![events],
        contacts: vec![contacts],
        calendar_states: vec![state(at, from, to)],
        ..Default::default()
    }
}

#[test]
fn what_was_found_unchanged_changes_nothing_and_where_it_is_at_goes_with_the_next_request() {
    let (mut s, account) = session();
    let first = ews_directory_request(&s, account, Some(1_000), Some(9_000), Part::Whole, false).unwrap();
    assert!(first.calendar_states.is_empty() && first.contact_states.is_empty(), "nothing read yet");
    let applied = apply_ews_directory(&mut s, &result(account, false, "S1", 1_000, 9_000)).unwrap();
    assert_eq!(applied["calendarsTaken"], true);
    let (events, contacts) = (s.mailbox.events.len(), s.mailbox.contacts.len());
    assert_eq!((events, contacts), (1, 1));
    let next = ews_directory_request(&s, account, Some(1_600), Some(9_600), Part::Whole, false).unwrap();
    assert_eq!(next.calendar_states, vec![state("S1", 1_000, 9_000)]);
    assert_eq!(next.contact_states.iter().map(|c| (c.folder.as_str(), c.state.as_str())).collect::<Vec<_>>(), [("", "S1")]);
    // Found unchanged: the event and the contact stay, as they are.
    let before = (s.mailbox.events.clone(), s.mailbox.contacts.clone());
    let applied = apply_ews_directory(&mut s, &result(account, true, "S1", 1_600, 9_600)).unwrap();
    assert_eq!(applied["calendarsTaken"], true, "the stretch counts as read");
    assert_eq!((s.mailbox.events.clone(), s.mailbox.contacts.clone()), before);
}

#[test]
fn a_read_of_less_of_the_calendar_doesnt_take_the_place_of_one_of_more() {
    let (mut s, account) = session();
    apply_ews_directory(&mut s, &result(account, false, "S1", 1_000, 9_000)).unwrap();
    // The days on screen, read later: where it is at then is not kept in place of the wider read.
    apply_ews_directory(&mut s, &result(account, false, "S2", 4_000, 5_000)).unwrap();
    let next = ews_directory_request(&s, account, Some(1_000), Some(9_000), Part::Whole, false).unwrap();
    assert_eq!(next.calendar_states, vec![state("S1", 1_000, 9_000)]);
    // A whole read again, later: it is.
    apply_ews_directory(&mut s, &result(account, false, "S3", 1_500, 9_500)).unwrap();
    let next = ews_directory_request(&s, account, Some(1_500), Some(9_500), Part::Whole, false).unwrap();
    assert_eq!(next.calendar_states, vec![state("S3", 1_500, 9_500)]);
}

#[test]
fn a_run_that_didnt_go_through_or_another_opening_keeps_nothing() {
    let (mut s, account) = session();
    let mut failed = result(account, false, "S1", 1_000, 9_000);
    failed.errors.push("Couldn't read a calendar from the server".into());
    apply_ews_directory(&mut s, &failed).unwrap();
    assert!(ews_directory_request(&s, account, Some(1_000), Some(9_000), Part::Whole, false).unwrap().calendar_states.is_empty());
    apply_ews_directory(&mut s, &result(account, false, "S1", 1_000, 9_000)).unwrap();
    // Another opening of the mailbox: its days may be other days.
    s.ews_calendar_states.get_mut(&account).unwrap().0 = s.openings().wrapping_add(1);
    assert!(ews_directory_request(&s, account, Some(1_000), Some(9_000), Part::Whole, false).unwrap().calendar_states.is_empty());
}
