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
    // Nor one that ends where it does but starts later.
    apply_ews_directory(&mut s, &result(account, false, "S2", 4_000, 9_000)).unwrap();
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

/// A change sent that a download hasn't shown yet is looked for in the next downloads: while one
/// waits, the account's calendars are read, not found unchanged (#3027 review).
#[test]
fn a_change_still_looked_for_has_the_calendars_read() {
    let (mut s, account) = session();
    apply_ews_directory(&mut s, &result(account, false, "S1", 1_000, 9_000)).unwrap();
    s.mailbox.event_checks.push(mailcraft_model::remote::EventCheck { account, made: s.now(), ..Default::default() });
    let next = ews_directory_request(&s, account, Some(1_000), Some(9_000), Part::Whole, false).unwrap();
    assert!(next.calendar_states.is_empty());
    assert!(!next.contact_states.is_empty(), "the address book isn't the calendar's business");
    // Once it is settled: found unchanged again.
    s.mailbox.event_checks.clear();
    let next = ews_directory_request(&s, account, Some(1_000), Some(9_000), Part::Whole, false).unwrap();
    assert_eq!(next.calendar_states, vec![state("S1", 1_000, 9_000)]);
}

/// A new contact the server said it made without naming it is settled only by a whole read of
/// its folder made after that: the folder is read whole, not found unchanged (#3027 review).
#[test]
fn a_new_contact_the_server_didnt_name_has_its_folder_read_whole() {
    use mailcraft_model::contact_sync::{ContactChange, ContactChangeKind};
    let (mut s, account) = session();
    apply_ews_directory(&mut s, &result(account, false, "S1", 1_000, 9_000)).unwrap();
    let folder = s.mailbox.contact_folders.iter().find(|f| f.account == account && !f.delta.is_empty()).map(|f| f.id).unwrap();
    s.mailbox.contact_changes.push(ContactChange {
        account,
        folder,
        kind: ContactChangeKind::Create,
        unconfirmed: 5,
        sent: true,
        ..Default::default()
    });
    let next = ews_directory_request(&s, account, Some(1_000), Some(9_000), Part::Whole, false).unwrap();
    assert!(next.contact_states.is_empty());
    assert!(!next.calendar_states.is_empty(), "the calendar isn't the address book's business");
    // Sent, and its answer lost: the same.
    s.mailbox.contact_changes[0].unconfirmed = 0;
    assert!(ews_directory_request(&s, account, Some(1_000), Some(9_000), Part::Whole, false).unwrap().contact_states.is_empty());
    // Not sent yet: nothing to settle.
    s.mailbox.contact_changes[0].sent = false;
    assert!(!ews_directory_request(&s, account, Some(1_000), Some(9_000), Part::Whole, false).unwrap().contact_states.is_empty());
}

/// A Send/Receive's stretch is the same all day, so that a calendar read in it stands for the
/// next run's; it moves on a day at a time (#3027 review).
#[test]
fn a_send_receive_reads_the_same_stretch_all_day() {
    const DAY: i64 = 86_400;
    let (mut s, _) = session();
    // (The days on screen are well inside the stretch: it is the wide one alone.)
    let morning = mailcraft_time::DateTime::at_midnight(s.view.date).to_timestamp(0) + 3_600;
    s.clock.now = Some(morning);
    let stretch = send_receive_stretch(&s);
    assert!(stretch.0 <= morning - 31 * DAY && stretch.1 >= morning + 366 * DAY);
    s.clock.now = Some(morning + 20 * 3_600);
    assert_eq!(send_receive_stretch(&s), stretch);
    s.clock.now = Some(morning + DAY);
    let next = send_receive_stretch(&s);
    assert_eq!(next, (stretch.0 + DAY, stretch.1 + DAY));
}

/// Forgetting what was downloaded of the account forgets where its calendars were read up to as
/// well: the next run reads them again, rather than be told nothing changed and bring nothing
/// back (#3027 review).
#[test]
fn forgetting_the_downloaded_calendars_has_them_read_again() {
    let (mut s, account) = session();
    apply_ews_directory(&mut s, &result(account, false, "S1", 1_000, 9_000)).unwrap();
    assert!(!ews_directory_request(&s, account, Some(1_000), Some(9_000), Part::Whole, false).unwrap().calendar_states.is_empty());
    s.run("sync.forgetRemote", &json!({"account": account})).unwrap();
    assert!(s.mailbox.events.is_empty());
    assert!(ews_directory_request(&s, account, Some(1_000), Some(9_000), Part::Whole, false).unwrap().calendar_states.is_empty());
}

/// A run asked for before the downloaded calendars and contacts were forgotten, and answered
/// after: what it says is unchanged stood on what was read before, which is gone. It is not taken
/// in, the days don't count as read, and the next run reads the calendar and the address book
/// whole (#3027 review).
#[test]
fn what_was_found_unchanged_before_a_forget_is_not_taken_in_after_it() {
    let (mut s, account) = session();
    apply_ews_directory(&mut s, &result(account, false, "S1", 1_000, 9_000)).unwrap();
    let asked = ews_directory_request(&s, account, Some(1_000), Some(9_000), Part::Whole, false).unwrap();
    assert!(!asked.calendar_states.is_empty() && !asked.contact_states.is_empty());
    s.run("sync.forgetRemote", &json!({"account": account})).unwrap();
    let applied = apply_ews_directory(&mut s, &result(account, true, "S2", 1_000, 9_000)).unwrap();
    assert_eq!(applied["calendarsTaken"], false, "the days don't count as read");
    assert!(s.mailbox.contact_folders.iter().all(|f| f.account != account || f.delta.is_empty()), "no folder keeps where it was at");
    let next = ews_directory_request(&s, account, Some(1_000), Some(9_000), Part::Whole, false).unwrap();
    assert!(next.calendar_states.is_empty() && next.contact_states.is_empty());
    // Read whole by that run: all of it is back.
    apply_ews_directory(&mut s, &result(account, false, "S3", 1_000, 9_000)).unwrap();
    assert_eq!((s.mailbox.events.len(), s.mailbox.contacts.len()), (1, 1));
    // And from then on, found unchanged changes nothing again.
    let before = (s.mailbox.events.clone(), s.mailbox.contacts.clone());
    let applied = apply_ews_directory(&mut s, &result(account, true, "S3", 1_000, 9_000)).unwrap();
    assert_eq!(applied["calendarsTaken"], true);
    assert_eq!((s.mailbox.events.clone(), s.mailbox.contacts.clone()), before);
}
