// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! An Exchange server account's calendars and address books as the engine works them out and
//! takes them in, with results made by hand.

use mailcraft_model::Labeled;
use mailcraft_model::Rights;
use mailcraft_model::contact_sync::{ContactChange, ContactChangeKind, ContactOutcome, ContactResult, ContactsUploaded, RemoteContactFolder};
use mailcraft_model::remote::{CalendarsDownload, ContactsDownload, EventsDownload, RemoteCalendar, RemoteContact, RemoteEvent, RemoteEventKind};
use serde_json::json;

use super::*;

const ME: &str = "ada@example.org";
const URL: &str = "https://exchange.example.org/EWS/Exchange.asmx";

fn session() -> (Session, Id) {
    let mut s = Session::empty();
    let added = s.run("account.add", &json!({"email": ME, "kind": "exchange", "ews": {"url": URL}})).unwrap();
    (s, added["id"].as_u64().unwrap())
}

#[test]
fn a_request_names_the_calendar_window_and_what_waits_to_go() {
    let (s, account) = session();
    let request = ews_directory_request(&s, account, Some(1_000), Some(2_000), Part::Whole, false).unwrap();
    assert_eq!((request.from, request.to), (1_000, 2_000));
    assert!(request.calendars);
    assert!(request.changes.is_none());
}

const NOW: i64 = 1_791_993_600;
const DAY: i64 = 86_400;

/// An Exchange server account with an appointment made here (waiting to go), at [`NOW`].
fn busy_session() -> (Session, Id) {
    let mut s = Session::at(mailcraft_model::Mailbox::default(), NOW, 0);
    let added = s.run("account.add", &json!({"email": ME, "kind": "exchange", "ews": {"url": URL}})).unwrap();
    let account = added["id"].as_u64().unwrap();
    let main = RemoteCalendar { id: "cal-main".into(), main: true, rights: Rights::Edit, ..Default::default() };
    crate::cmd::remote::apply_calendars(
        &mut s,
        &CalendarsDownload { account, email: ME.into(), complete: true, calendars: vec![main], ..Default::default() },
    )
    .unwrap();
    s.run("calendar.new", &json!({"title": "Planning", "start": "2026-10-20T10:00"})).unwrap();
    (s, account)
}

/// The calendar alone, for the days on screen (#1274): nothing goes up with it.
#[test]
fn a_calendar_read_reads_the_calendars_alone_and_sends_nothing() {
    let (mut s, account) = busy_session();
    let whole = ews_directory_request(&s, account, None, None, Part::Whole, false).unwrap();
    assert!(whole.changes.is_some(), "the appointment made here waits to go with a Send/Receive");
    let calendar = ews_directory_request(&s, account, None, None, Part::Calendar, true).unwrap();
    assert!(calendar.calendars && calendar.changes.is_none());
    assert!(calendar.background);
    // The days on screen and a margin either side, as a Send/Receive used to read.
    assert_eq!((calendar.from, calendar.to), (whole.from, whole.to));
    assert!(calendar.from < NOW && calendar.to > NOW);
    assert!(calendar.to - calendar.from < 60 * DAY);
    // The command says the same.
    let v = s.run("sync.ewsDirectoryRequest", &json!({"account": account, "calendarOnly": true})).unwrap();
    assert_eq!(v["changes"], json!(null));
    assert_eq!(v["calendars"], json!(true));
}

/// A Send/Receive reads a month back and a year ahead (#1274), with the days on screen when they
/// are not too far off, and never more than two years at once.
#[test]
fn a_send_receive_reads_a_month_back_and_a_year_ahead() {
    let (mut s, account) = busy_session();
    let (from, to) = send_receive_stretch(&s);
    assert!(from <= NOW - 31 * DAY && from > NOW - 60 * DAY, "{}", (NOW - from) / DAY);
    assert!((NOW + 366 * DAY..NOW + 400 * DAY).contains(&to), "{}", (to - NOW) / DAY);
    let request = crate::cmd::ews_mail::ews_mail_request(&s, account, false).unwrap();
    let directory = request.directory.expect("a full run reads the directory");
    assert_eq!((directory.from, directory.to), (from, to));
    // The owner looks at the days a year and a half ahead: they come with it.
    s.run("view.goToDate", &json!({"date": "2028-04-10"})).unwrap();
    let (_, later) = send_receive_stretch(&s);
    assert!(later > NOW + 540 * DAY, "{}", (later - NOW) / DAY);
    // Ten years ahead: the wide stretch alone, and the days on screen are read when they are shown.
    s.run("view.goToDate", &json!({"date": "2036-04-10"})).unwrap();
    assert_eq!(send_receive_stretch(&s), (from, to));
    // A stretch asked for is never longer than two years.
    let far = ews_directory_request(&s, account, Some(NOW), Some(NOW + 3_000 * DAY), Part::Calendar, true).unwrap();
    assert_eq!(far.to - far.from, 730 * DAY);
}

#[test]
fn a_download_is_taken_in_exactly_as_a_microsoft_accounts_is() {
    let (mut s, account) = session();
    let calendars = CalendarsDownload {
        account,
        email: ME.into(),
        complete: true,
        calendars: vec![RemoteCalendar { id: String::new(), name: String::new(), main: true, rights: Rights::Edit, ..Default::default() }],
        ..Default::default()
    };
    let event = RemoteEvent {
        id: "event-1".into(),
        title: "Budget review".into(),
        start: 1_000,
        end: 1_600,
        kind: RemoteEventKind::Single,
        ..Default::default()
    };
    let events = EventsDownload { account, email: ME.into(), from: 0, to: 2_000, complete: true, events: vec![event], ..Default::default() };
    let result = EwsDirectoryResult { account, email: ME.into(), calendars: Some(calendars), events: vec![events], ..Default::default() };
    let applied = apply_ews_directory(&mut s, &result).unwrap();
    assert_eq!(applied["events"], 1);
    assert_eq!(s.mailbox.events.len(), 1);
    assert!(s.mailbox.calendars.iter().any(|calendar| calendar.origin.account == account && calendar.origin.id.is_empty()));
}

#[test]
fn a_second_directory_run_keeps_the_same_event_and_reminder() {
    let (mut s, account) = session();
    let calendars = CalendarsDownload {
        account,
        email: ME.into(),
        complete: true,
        calendars: vec![RemoteCalendar { id: String::new(), name: String::new(), main: true, rights: Rights::Edit, ..Default::default() }],
        ..Default::default()
    };
    let event = RemoteEvent {
        id: "event-1".into(),
        change_key: "ck-1".into(),
        title: "Budget review".into(),
        start: 1_000,
        end: 1_600,
        kind: RemoteEventKind::Single,
        reminder_minutes: Some(15),
        ..Default::default()
    };
    let events = EventsDownload { account, email: ME.into(), from: 0, to: 2_000, complete: true, events: vec![event], ..Default::default() };
    let result = EwsDirectoryResult { account, email: ME.into(), calendars: Some(calendars), events: vec![events], ..Default::default() };
    apply_ews_directory(&mut s, &result).unwrap();
    let first = s.mailbox.events.values().next().map(|event| (event.id, event.start, event.reminder_minutes)).unwrap();
    apply_ews_directory(&mut s, &result).unwrap();
    let second = s.mailbox.events.values().next().map(|event| (event.id, event.start, event.reminder_minutes)).unwrap();
    assert_eq!(first, second, "a second read is the same event, at the same reminder time");
}

#[test]
fn a_result_for_another_account_is_refused_whole() {
    let (mut s, account) = session();
    let result = EwsDirectoryResult { account, email: "eve@example.org".into(), ..Default::default() };
    assert!(apply_ews_directory(&mut s, &result).is_err());
}

/// A change goes up naming the version of the event it was made to (the change key the server
/// gave it), so that a server with a newer one refuses it rather than lose that (#962).
#[test]
fn a_change_goes_up_with_the_version_it_was_made_to() {
    let (mut s, account) = session();
    let calendars = CalendarsDownload {
        account,
        email: ME.into(),
        complete: true,
        calendars: vec![RemoteCalendar { id: "cal-main".into(), main: true, rights: Rights::Edit, ..Default::default() }],
        ..Default::default()
    };
    let event = RemoteEvent {
        id: "event-1".into(),
        change_key: "ck-1".into(),
        title: "Budget review".into(),
        start: 1_000,
        end: 1_600,
        kind: RemoteEventKind::Single,
        ..Default::default()
    };
    let events = EventsDownload {
        account,
        email: ME.into(),
        calendar: "cal-main".into(),
        from: 0,
        to: 2_000,
        complete: true,
        events: vec![event],
        ..Default::default()
    };
    apply_ews_directory(
        &mut s,
        &EwsDirectoryResult { account, email: ME.into(), calendars: Some(calendars), events: vec![events], ..Default::default() },
    )
    .unwrap();
    let id = s.mailbox.events.values().next().unwrap().id;
    s.run("calendar.edit", &json!({"id": id, "title": "Budget"})).unwrap();
    let request = ews_directory_request(&s, account, Some(0), Some(2_000), Part::Whole, false).unwrap();
    let ops = request.changes.unwrap().ops;
    assert_eq!((ops[0].remote.as_str(), ops[0].change_key.as_str()), ("event-1", "ck-1"));
}

/// A new meeting goes up with the owner's yes to the invitations, which the server sends; an
/// appointment with nobody invited goes up without one (#962).
#[test]
fn a_meeting_goes_up_with_the_owner_s_yes_to_its_invitations() {
    let (mut s, account) = busy_session();
    s.run("calendar.new", &json!({"title": "Review", "start": "2026-10-21T10:00", "attendees": "bo@example.org", "send": true})).unwrap();
    let request = ews_directory_request(&s, account, Some(NOW - DAY), Some(NOW + 30 * DAY), Part::Whole, false).unwrap();
    let ops = request.changes.unwrap().ops;
    let sends: Vec<(String, bool)> = ops.iter().map(|op| (op.fields.title.clone().unwrap_or_default(), op.send)).collect();
    assert!(sends.contains(&("Review".to_owned(), true)) && sends.contains(&("Planning".to_owned(), false)), "{sends:?}");
}

/// A change, deletion or answer of one occurrence of a series goes up naming the version of the
/// series it was made to: a server whose series is another by then refuses it (#962 review).
#[test]
fn a_change_to_one_occurrence_goes_up_with_the_series_version_it_was_made_to() {
    let (mut s, account) = session();
    let calendars = CalendarsDownload {
        account,
        email: ME.into(),
        complete: true,
        calendars: vec![RemoteCalendar { id: "cal-main".into(), main: true, rights: Rights::Edit, ..Default::default() }],
        ..Default::default()
    };
    // Daily from Monday 2026-10-12 09:00 UTC.
    let start = 1_791_795_600;
    let series = RemoteEvent {
        id: "series-1".into(),
        change_key: "sk-1".into(),
        uid: "uid-1".into(),
        title: "Stand-up".into(),
        start,
        end: start + 900,
        kind: RemoteEventKind::SeriesMaster,
        recurrence: Some(mailcraft_model::Recurrence { freq: mailcraft_model::Freq::Daily, interval: 1, ..Default::default() }),
        ..Default::default()
    };
    let events = EventsDownload {
        account,
        email: ME.into(),
        from: start - DAY,
        to: start + 10 * DAY,
        // (Not whole: the days of the series aren't here, and none is taken for skipped.)
        complete: false,
        events: vec![series],
        ..Default::default()
    };
    apply_ews_directory(
        &mut s,
        &EwsDirectoryResult { account, email: ME.into(), calendars: Some(calendars), events: vec![events], ..Default::default() },
    )
    .unwrap();
    let id = s.mailbox.events.values().find(|e| e.recurrence.is_some()).unwrap().id;
    s.run("calendar.edit", &json!({"id": id, "scope": "occurrence", "occurrence": "2026-10-13", "title": "Stand-up, later"})).unwrap();
    s.run("calendar.delete", &json!({"id": id, "scope": "occurrence", "occurrence": "2026-10-14"})).unwrap();
    let request = ews_directory_request(&s, account, Some(start - DAY), Some(start + 10 * DAY), Part::Whole, false).unwrap();
    let ops = request.changes.unwrap().ops;
    let keys: Vec<(&str, &str)> = ops.iter().map(|op| (op.series.as_str(), op.change_key.as_str())).collect();
    assert_eq!(keys, [("series-1", "sk-1"), ("series-1", "sk-1")], "{ops:?}");
    // And the series it expects in the stretch are asked about by name, so that one deleted
    // there goes here too.
    assert!(request.series.iter().any(|ask| ask.series.contains(&"series-1".to_owned())), "{:?}", request.series);
}

fn a_result(account: Id) -> EwsDirectoryResult {
    let calendars = CalendarsDownload {
        account,
        email: ME.into(),
        complete: true,
        calendars: vec![RemoteCalendar { id: "cal-main".into(), main: true, rights: Rights::Edit, ..Default::default() }],
        ..Default::default()
    };
    EwsDirectoryResult { account, email: ME.into(), url: URL.into(), calendars: Some(calendars), ..Default::default() }
}

/// A result is taken in only whole for the account and the server it was asked of: a part for
/// another account, or a result from the server the account had before, changes nothing (#962
/// review).
#[test]
fn a_result_for_another_account_or_server_changes_nothing() {
    let (mut s, account) = session();
    let other = s.run("account.add", &json!({"email": "bo@example.org", "kind": "exchange", "ews": {"url": URL}})).unwrap();
    let other = other["id"].as_u64().unwrap();
    let mut result = a_result(account);
    if let Some(list) = result.calendars.as_mut() {
        list.account = other;
    }
    assert!(apply_ews_directory(&mut s, &result).is_err());
    let mut result = a_result(account);
    result.events.push(EventsDownload { account: other, ..Default::default() });
    assert!(apply_ews_directory(&mut s, &result).is_err());
    let result = EwsDirectoryResult { url: "https://old.example.org/EWS/Exchange.asmx".into(), ..a_result(account) };
    assert!(apply_ews_directory(&mut s, &result).is_err());
    // Nor one signed in as the user name the account had before.
    let result = EwsDirectoryResult { username: "someone-else".into(), ..a_result(account) };
    assert!(apply_ews_directory(&mut s, &result).is_err());
    assert!(!s.mailbox.calendars.iter().any(|c| c.origin.account == account), "nothing taken in");
    assert!(apply_ews_directory(&mut s, &a_result(account)).is_ok());
}

/// A calendar the merge refuses is counted apart from what is only said (#962 review).
#[test]
fn a_calendar_the_merge_refuses_is_counted() {
    let (mut s, account) = session();
    let mut result = a_result(account);
    result.events.push(EventsDownload { account, email: ME.into(), calendar: "no such id".into(), from: 0, to: 10, ..Default::default() });
    let said = apply_ews_directory(&mut s, &result).unwrap();
    assert_eq!(said["refused"], 1);
}

/// The organizer's name on an appointment made there is the owner's own name, else the address
/// (#962 review): not what the folder pane calls the account.
#[test]
fn a_request_carries_the_owner_s_own_name() {
    let (mut s, account) = session();
    let request = ews_directory_request(&s, account, Some(0), Some(2_000), Part::Whole, false).unwrap();
    assert_eq!(request.name, ME);
    let a = s.mailbox.account_mut(account).unwrap();
    a.name = "Work".into();
    a.display_name = "Ada Lovelace".into();
    let request = ews_directory_request(&s, account, Some(0), Some(2_000), Part::Whole, false).unwrap();
    assert_eq!(request.name, "Ada Lovelace");
}

/// Two days of a series changed here: once the first went up, the second is made to the version
/// of the series that change left, not refused for it (#962 review). A version the server says
/// without this account's change is never taken so.
#[test]
fn a_change_waiting_for_a_series_follows_this_account_s_own_change_to_it() {
    let (mut s, account, id, start) = a_series();
    s.run("calendar.delete", &json!({"id": id, "scope": "occurrence", "occurrence": "2026-10-13"})).unwrap();
    s.run("calendar.delete", &json!({"id": id, "scope": "occurrence", "occurrence": "2026-10-14"})).unwrap();
    let ops = ews_directory_request(&s, account, Some(start - DAY), Some(start + 10 * DAY), Part::Whole, false).unwrap().changes.unwrap().ops;
    let done = |series_key: &str| mailcraft_model::remote::EventsUploaded {
        account,
        email: ME.into(),
        outcomes: vec![mailcraft_model::remote::EventOutcome {
            op: ops[0].clone(),
            result: mailcraft_model::remote::EventResult::Done,
            series_key: series_key.into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    apply_ews_directory(&mut s, &EwsDirectoryResult { account, email: ME.into(), uploaded: Some(done("sk-2")), ..Default::default() }).unwrap();
    let left = ews_directory_request(&s, account, Some(start - DAY), Some(start + 10 * DAY), Part::Whole, false).unwrap().changes.unwrap().ops;
    assert_eq!(left.iter().map(|op| op.change_key.as_str()).collect::<Vec<_>>(), ["sk-2"]);
}

/// Three days in one run, the third not done: it follows the last version this run left, through
/// the one between (#962 review).
#[test]
fn a_change_waiting_for_a_series_follows_every_change_this_run_made() {
    let (mut s, account, id, start) = a_series();
    for day in ["2026-10-13", "2026-10-14", "2026-10-15"] {
        s.run("calendar.delete", &json!({"id": id, "scope": "occurrence", "occurrence": day})).unwrap();
    }
    let ops = ews_directory_request(&s, account, Some(start - DAY), Some(start + 10 * DAY), Part::Whole, false).unwrap().changes.unwrap().ops;
    assert_eq!(ops.len(), 3);
    let outcome = |at: usize, result, series_key: &str| mailcraft_model::remote::EventOutcome {
        op: ops[at].clone(),
        result,
        series_key: series_key.into(),
        ..Default::default()
    };
    use mailcraft_model::remote::EventResult::{Done, Failed};
    let uploaded = mailcraft_model::remote::EventsUploaded {
        account,
        email: ME.into(),
        outcomes: vec![outcome(0, Done, "sk-2"), outcome(1, Done, "sk-3"), outcome(2, Failed, "")],
        ..Default::default()
    };
    apply_ews_directory(&mut s, &EwsDirectoryResult { account, email: ME.into(), uploaded: Some(uploaded), ..Default::default() }).unwrap();
    assert_eq!(s.mailbox.event_changes.iter().map(|change| change.change_key.as_str()).collect::<Vec<_>>(), ["sk-3"]);
}

/// An Exchange account with a daily series `series-1` at version `sk-1`: the session, the
/// account, the series' id here and its start.
fn a_series() -> (Session, Id, Id, i64) {
    let (mut s, account) = session();
    let calendars = CalendarsDownload {
        account,
        email: ME.into(),
        complete: true,
        calendars: vec![RemoteCalendar { id: "cal-main".into(), main: true, rights: Rights::Edit, ..Default::default() }],
        ..Default::default()
    };
    let start = 1_791_795_600;
    let series = RemoteEvent {
        id: "series-1".into(),
        change_key: "sk-1".into(),
        uid: "uid-1".into(),
        title: "Stand-up".into(),
        start,
        end: start + 900,
        kind: RemoteEventKind::SeriesMaster,
        recurrence: Some(mailcraft_model::Recurrence { freq: mailcraft_model::Freq::Daily, interval: 1, ..Default::default() }),
        ..Default::default()
    };
    let events = EventsDownload { account, email: ME.into(), from: start - DAY, to: start + 10 * DAY, events: vec![series], ..Default::default() };
    apply_ews_directory(
        &mut s,
        &EwsDirectoryResult { account, email: ME.into(), calendars: Some(calendars), events: vec![events], ..Default::default() },
    )
    .unwrap();
    let id = s.mailbox.events.values().find(|e| e.recurrence.is_some()).unwrap().id;
    (s, account, id, start)
}

/// A result that doesn't say which user it signed in as is not taken for one signed in as the
/// account's user name (#962 review): an empty one stands for the address.
#[test]
fn a_result_for_no_user_name_is_not_one_for_the_account_s() {
    let (mut s, account) = session();
    let mut result = a_result(account);
    if let Some(server) = s.mailbox.account_mut(account).unwrap().ews.as_mut() {
        server.username = "DOMAIN\\ada".into();
    }
    assert!(apply_ews_directory(&mut s, &result).is_err());
    result.username = " DOMAIN\\ada ".into();
    assert!(apply_ews_directory(&mut s, &result).is_ok());
}

/// The address books ride the same run: a Send/Receive reads them and takes what waits in the
/// queue of contact changes along; the days on screen read calendars alone.
#[test]
fn a_send_receive_carries_the_address_books_and_the_contact_changes() {
    let (mut s, account) = session();
    // The account's main contacts folder, as its server's list says it is.
    let seed = ContactsDownload { account, email: ME.into(), complete: true, ..Default::default() };
    apply_ews_directory(&mut s, &EwsDirectoryResult { account, email: ME.into(), url: URL.into(), contacts: vec![seed], ..Default::default() })
        .unwrap();
    let made = s.run("people.new", &json!({"displayName": "Grace", "email": "grace@example.org"})).unwrap();
    let id = made["id"].as_u64().unwrap();
    let request = ews_directory_request(&s, account, None, None, Part::Whole, false).unwrap();
    assert!(request.contacts, "a Send/Receive reads the address books too");
    let ops = &request.contact_changes.as_ref().expect("the new contact waits to go").ops;
    assert_eq!(ops.len(), 1);
    assert_eq!(ops[0].kind, ContactChangeKind::Create);
    assert_eq!(ops[0].contact, id);
    // The days on screen read calendars alone: nothing about the contacts rides with them.
    let calendar = ews_directory_request(&s, account, None, None, Part::Calendar, true).unwrap();
    assert!(!calendar.contacts && calendar.contact_changes.is_none());
    assert!(calendar.read_at > 0, "every list the run reads says when it was read");
    let v = s.run("sync.ewsDirectoryRequest", &json!({"account": account, "calendarOnly": true})).unwrap();
    // (A request that reads no address books says so by leaving `contacts` out.)
    assert!(v.get("contacts").is_none_or(|c| c == &json!(false)), "{v}");
    assert_eq!(v["contactChanges"], json!(null));
}

/// The by-id confirmation window slides with the book's own cursor: a read of a book steps
/// that book's cursor alone. Reads of the calendar days and of another account's books run
/// between two of its own must move nothing — a counter they all shared would let them pin the
/// window over a standing prefix of cached contacts, and the deletion behind it would wait
/// forever (#1270 review round 37).
#[test]
fn the_confirmation_cursor_walks_with_the_books_own_reads() {
    use mailcraft_model::contact_sync::{ContactFolder, FolderOwner};
    let (mut s, account) = session();
    let book_pick = |n: usize| mailcraft_model::PublicFolder {
        id: format!("pf-book-{n}"),
        name: format!("Book {n}"),
        kind: mailcraft_model::PublicFolderKind::Contacts,
    };
    s.mailbox.contact_folders.push(ContactFolder { id: 999, account, remote: "pf-book-0".into(), owner: FolderOwner::Public, ..Default::default() });
    s.mailbox.contact_folders.push(ContactFolder { id: 998, account, remote: "pf-book-1".into(), owner: FolderOwner::Public, ..Default::default() });
    s.mailbox.account_mut(account).unwrap().opened_public = vec![book_pick(0), book_pick(1)];
    let cursor_of = |s: &Session, remote: &str| -> u64 {
        s.mailbox.contact_folders.iter().find(|f| f.remote == remote).map(|f| f.confirm_cursor).unwrap_or(u64::MAX)
    };
    let cursor_in_request = |s: &Session, book: &str| -> u64 {
        let request = ews_directory_request(s, account, None, None, Part::Whole, false).unwrap();
        request
            .contact_held
            .expect("a contacts read carries the books' cursors")
            .iter()
            .find(|b| b.book == book)
            .map(|b| b.cursor)
            .unwrap_or(u64::MAX)
    };
    assert_eq!((cursor_in_request(&s, "pf-book-0"), cursor_in_request(&s, "pf-book-1")), (0, 0), "a book never read asks its first window");
    // (A read of the first book alone: its by-id confirmations put two lookups to the server,
    // and that is how far its window head moves — not a fixed step per read (#1270 review
    // round 38).)
    let one = RemoteContact { id: "c-p0".into(), display_name: "Grace H.".into(), ..Default::default() };
    let list = ContactsDownload {
        account,
        email: ME.into(),
        complete: true,
        contacts: vec![one],
        folder: Some(RemoteContactFolder { id: "pf-book-0".into(), name: "Book 0".into(), owner: FolderOwner::Public, ..Default::default() }),
        confirm_walked: 2,
        ..Default::default()
    };
    apply_ews_directory(&mut s, &EwsDirectoryResult { account, email: ME.into(), url: URL.into(), contacts: vec![list], ..Default::default() })
        .unwrap();
    assert_eq!(cursor_of(&s, "pf-book-0"), 2, "the read book's own cursor steps by what its read asked");
    assert_eq!(cursor_of(&s, "pf-book-1"), 0, "the book this read didn't bring waits with its own");
    assert_eq!((cursor_in_request(&s, "pf-book-0"), cursor_in_request(&s, "pf-book-1")), (2, 0), "the next request carries each book's own");
    // (A calendar-only read of the same account: days on screen move no book's window.)
    apply_ews_directory(&mut s, &EwsDirectoryResult { account, email: ME.into(), url: URL.into(), ..Default::default() }).unwrap();
    assert_eq!(cursor_of(&s, "pf-book-0"), 2, "a read without this book's contacts steps nothing");
    // (A read of the first book that asked nothing one at a time: the head stands where the
    // confirmations stopped working — a whole listing spends no lookup and moves nothing.)
    let again = RemoteContact { id: "c-p0".into(), display_name: "Grace H.".into(), ..Default::default() };
    let list = ContactsDownload {
        account,
        email: ME.into(),
        complete: true,
        contacts: vec![again],
        folder: Some(RemoteContactFolder { id: "pf-book-0".into(), name: "Book 0".into(), owner: FolderOwner::Public, ..Default::default() }),
        ..Default::default()
    };
    apply_ews_directory(&mut s, &EwsDirectoryResult { account, email: ME.into(), url: URL.into(), contacts: vec![list], ..Default::default() })
        .unwrap();
    assert_eq!(cursor_of(&s, "pf-book-0"), 2, "a read that put no lookup of its own moves the head not at all");
    // (The other book's read steps its own cursor, leaving the first where it stands.)
    let two = RemoteContact { id: "c-p1".into(), display_name: "Ada L.".into(), ..Default::default() };
    let list = ContactsDownload {
        account,
        email: ME.into(),
        complete: true,
        contacts: vec![two],
        folder: Some(RemoteContactFolder { id: "pf-book-1".into(), name: "Book 1".into(), owner: FolderOwner::Public, ..Default::default() }),
        confirm_walked: 1,
        ..Default::default()
    };
    apply_ews_directory(&mut s, &EwsDirectoryResult { account, email: ME.into(), url: URL.into(), contacts: vec![list], ..Default::default() })
        .unwrap();
    assert_eq!((cursor_of(&s, "pf-book-0"), cursor_of(&s, "pf-book-1")), (2, 1), "each book walks its own cursor, one place per lookup it made");
}

/// Contacts come down through the directory the way a Microsoft account's do; a list that isn't
/// whole removes nothing, and a whole one without a contact says the server hasn't it.
#[test]
fn contacts_come_down_and_a_whole_list_removes_what_the_server_dropped() {
    let (mut s, account) = session();
    let contact = RemoteContact {
        id: "c-1".into(),
        display_name: "Grace H.".into(),
        emails: vec![Labeled::new("Home", "grace@example.org")],
        ..Default::default()
    };
    let list = ContactsDownload { account, email: ME.into(), complete: true, contacts: vec![contact], ..Default::default() };
    let answer =
        apply_ews_directory(&mut s, &EwsDirectoryResult { account, email: ME.into(), url: URL.into(), contacts: vec![list], ..Default::default() })
            .unwrap();
    assert_eq!(answer["contacts"], json!(1));
    let here = s.mailbox.contacts.values().find(|c| c.origin.id == "c-1").expect("the contact is here");
    assert_eq!(here.emails.first().map(|e| e.value.as_str()), Some("grace@example.org"));
    assert!(s.mailbox.contact_folders.iter().any(|f| f.account == account && f.writable), "the main folder is kept as the server has it");
    // A list that isn't whole removes nothing.
    let partial = ContactsDownload { account, email: ME.into(), complete: false, contacts: Vec::new(), ..Default::default() };
    apply_ews_directory(&mut s, &EwsDirectoryResult { account, email: ME.into(), url: URL.into(), contacts: vec![partial], ..Default::default() })
        .unwrap();
    assert!(s.mailbox.contacts.values().any(|c| c.origin.id == "c-1"));
    // The whole list without it: the server doesn't have it.
    let empty = ContactsDownload { account, email: ME.into(), complete: true, contacts: Vec::new(), ..Default::default() };
    apply_ews_directory(&mut s, &EwsDirectoryResult { account, email: ME.into(), url: URL.into(), contacts: vec![empty], ..Default::default() })
        .unwrap();
    assert!(!s.mailbox.contacts.values().any(|c| c.origin.id == "c-1"));
}

/// A whole listing of the address books says which the server has: one it no longer lists goes
/// with its contacts, and a change that waited inside stays on this computer, told to the owner.
#[test]
fn a_book_the_server_dropped_goes_and_a_pending_change_stays() {
    let (mut s, account) = session();
    let book = RemoteContactFolder { id: "ab-2".into(), name: "Second".into(), writable: true, ..Default::default() };
    let one = RemoteContact { id: "r-1".into(), display_name: "Grace H.".into(), ..Default::default() };
    let two = RemoteContact { id: "r-2".into(), display_name: "Ada L.".into(), ..Default::default() };
    let list = ContactsDownload { account, email: ME.into(), complete: true, contacts: vec![one, two], folder: Some(book), ..Default::default() };
    apply_ews_directory(&mut s, &EwsDirectoryResult { account, email: ME.into(), url: URL.into(), contacts: vec![list], ..Default::default() })
        .unwrap();
    let folder = s.mailbox.contact_folders.iter().find(|f| f.remote == "ab-2").expect("the second book is here").id;
    let pending = s.mailbox.contacts.values().find(|c| c.origin.id == "r-1").unwrap().id;
    s.mailbox.contact_changes.push(ContactChange { account, kind: ContactChangeKind::Change, contact: pending, folder, ..Default::default() });
    // The next whole listing has the main book and no second one.
    let place = mailcraft_model::sync::JmapContactPlace {
        owner: mailcraft_model::contact_sync::FolderOwner::Own,
        state: String::new(),
        books: vec![String::new()],
    };
    let answer = apply_ews_directory(
        &mut s,
        &EwsDirectoryResult { account, email: ME.into(), url: URL.into(), contact_listed: vec![place], ..Default::default() },
    )
    .unwrap();
    assert!(!s.mailbox.contact_folders.iter().any(|f| f.remote == "ab-2"), "the book the server dropped is gone");
    assert!(!s.mailbox.contacts.values().any(|c| c.origin.id == "r-2"), "its untouched contact went with it");
    let kept = s.mailbox.contact(pending).expect("the changed one is kept on this computer");
    assert_eq!(kept.folder, 0, "unfiled until the owner puts it somewhere");
    assert!(s.mailbox.contact_changes.is_empty(), "the change itself is worked off with the book");
    assert!(answer["errors"].as_array().is_some_and(|e| !e.is_empty()), "the owner is told of the kept one");
}

/// A contact on its way into a book the server dropped goes back where it came from, and the
/// original's deletion, which waited for it, is not sent.
#[test]
fn a_move_into_a_book_the_server_dropped_goes_back() {
    let (mut s, account) = session();
    let one = RemoteContact { id: "r-1".into(), display_name: "Grace H.".into(), ..Default::default() };
    let main = ContactsDownload { account, email: ME.into(), complete: true, contacts: vec![one], ..Default::default() };
    let book = RemoteContactFolder { id: "ab-2".into(), name: "Second".into(), writable: true, ..Default::default() };
    let second = ContactsDownload { account, email: ME.into(), complete: true, folder: Some(book), ..Default::default() };
    apply_ews_directory(
        &mut s,
        &EwsDirectoryResult { account, email: ME.into(), url: URL.into(), contacts: vec![main, second], ..Default::default() },
    )
    .unwrap();
    let to = s.mailbox.contact_folders.iter().find(|f| f.remote == "ab-2").expect("the second book is here").id;
    let original = s.mailbox.contacts.values().find(|c| c.origin.id == "r-1").unwrap().id;
    let home = s.mailbox.contact(original).unwrap().folder;
    s.run("people.moveToFolder", &json!({"ids": [original], "folder": to})).unwrap();
    assert!(s.mailbox.contact_changes.iter().any(|c| c.kind == ContactChangeKind::Delete), "the original waits to go");
    let place = mailcraft_model::sync::JmapContactPlace {
        owner: mailcraft_model::contact_sync::FolderOwner::Own,
        state: String::new(),
        books: vec![String::new()],
    };
    let answer = apply_ews_directory(
        &mut s,
        &EwsDirectoryResult { account, email: ME.into(), url: URL.into(), contact_listed: vec![place], ..Default::default() },
    )
    .unwrap();
    let back = s.mailbox.contacts.values().find(|c| c.origin.id == "r-1").expect("the server's copy is kept");
    assert_eq!(back.folder, home);
    assert_eq!(back.moved_from, 0);
    assert!(
        !s.mailbox.contact_changes.iter().any(|c| matches!(c.kind, ContactChangeKind::Delete | ContactChangeKind::Create)),
        "neither the original's deletion nor the create waits any longer"
    );
    assert!(answer["errors"].as_array().is_some_and(|e| !e.is_empty()), "the owner is told");
}

/// What the server said of the contact changes comes back through the directory: a new one gets
/// the server's name, and one whose answer said nothing of a name waits for a whole list rather
/// than going up twice.
#[test]
fn contact_answers_come_back_through_the_directory() {
    let (mut s, account) = session();
    let seed = ContactsDownload { account, email: ME.into(), complete: true, ..Default::default() };
    apply_ews_directory(&mut s, &EwsDirectoryResult { account, email: ME.into(), url: URL.into(), contacts: vec![seed], ..Default::default() })
        .unwrap();
    let made = s.run("people.new", &json!({"displayName": "Grace", "email": "grace@example.org"})).unwrap();
    let id = made["id"].as_u64().unwrap();
    let op = ews_directory_request(&s, account, None, None, Part::Whole, false).unwrap().contact_changes.unwrap().ops.swap_remove(0);
    let outcome = ContactOutcome { op, result: ContactResult::Done, remote: "r-9".into(), change_key: "k-1".into(), ..Default::default() };
    let uploaded = ContactsUploaded { account, email: ME.into(), outcomes: vec![outcome], ..Default::default() };
    apply_ews_directory(
        &mut s,
        &EwsDirectoryResult { account, email: ME.into(), url: URL.into(), contacts_uploaded: Some(uploaded), ..Default::default() },
    )
    .unwrap();
    assert_eq!(s.mailbox.contact(id).unwrap().origin.id, "r-9");
    assert!(s.mailbox.contact_changes.is_empty(), "the note is worked off");
    // A second new contact: the server said it made it without saying what it calls it.
    let made = s.run("people.new", &json!({"displayName": "Ada"})).unwrap();
    let id = made["id"].as_u64().unwrap();
    let op = ews_directory_request(&s, account, None, None, Part::Whole, false).unwrap().contact_changes.unwrap().ops.swap_remove(0);
    let outcome = ContactOutcome { op, result: ContactResult::Done, ..Default::default() };
    let uploaded = ContactsUploaded { account, email: ME.into(), outcomes: vec![outcome], ..Default::default() };
    apply_ews_directory(
        &mut s,
        &EwsDirectoryResult { account, email: ME.into(), url: URL.into(), contacts_uploaded: Some(uploaded), ..Default::default() },
    )
    .unwrap();
    assert!(s.mailbox.contact(id).unwrap().origin.id.is_empty());
    let request = ews_directory_request(&s, account, None, None, Part::Whole, false).unwrap();
    assert!(request.contact_changes.is_none(), "the unconfirmed create waits for a whole list: {request:?}");
    // A whole list read after the answer that doesn't show it: it goes up again.
    let list = ContactsDownload { account, email: ME.into(), complete: true, read_at: s.now() + 60, ..Default::default() };
    apply_ews_directory(&mut s, &EwsDirectoryResult { account, email: ME.into(), url: URL.into(), contacts: vec![list], ..Default::default() })
        .unwrap();
    let request = ews_directory_request(&s, account, None, None, Part::Whole, false).unwrap();
    assert!(request.contact_changes.is_some(), "the create goes up again once a whole read rules it out");
}

/// A new contact whose answer was lost goes up again after a day without a whole read of its
/// book, as a JMAP account's does: a book whose listing leaves out more held contacts than one
/// refresh confirms never reads whole, and the create would else wait for good. Within the day,
/// on a run that read no contacts, and on one that stopped before the server answered about any
/// contact (its book's entry empty and not whole), it keeps waiting (CodeRabbit on #3093).
#[test]
fn an_unconfirmed_create_goes_up_again_after_a_day_without_a_whole_read() {
    let (mut s, account) = session();
    s.clock.now = Some(NOW);
    let seed = ContactsDownload { account, email: ME.into(), complete: true, ..Default::default() };
    apply_ews_directory(&mut s, &EwsDirectoryResult { account, email: ME.into(), url: URL.into(), contacts: vec![seed], ..Default::default() })
        .unwrap();
    s.run("people.new", &json!({"displayName": "Ada"})).unwrap();
    let op = ews_directory_request(&s, account, None, None, Part::Whole, false).unwrap().contact_changes.unwrap().ops.swap_remove(0);
    // (The server said it made it without saying what it calls it.)
    let outcome = ContactOutcome { op, result: ContactResult::Done, ..Default::default() };
    let uploaded = ContactsUploaded { account, email: ME.into(), outcomes: vec![outcome], ..Default::default() };
    apply_ews_directory(
        &mut s,
        &EwsDirectoryResult { account, email: ME.into(), url: URL.into(), contacts_uploaded: Some(uploaded), ..Default::default() },
    )
    .unwrap();
    // (A read the server answered, though not whole: one contact row came back.)
    let row = RemoteContact { id: "c-row".into(), display_name: "Grace H.".into(), ..Default::default() };
    let not_whole = |s: &Session| EwsDirectoryResult {
        account,
        email: ME.into(),
        url: URL.into(),
        contacts: vec![ContactsDownload {
            account,
            email: ME.into(),
            complete: false,
            contacts: vec![row.clone()],
            read_at: s.now(),
            through: true,
            ..Default::default()
        }],
        ..Default::default()
    };
    let waits = |s: &Session| ews_directory_request(s, account, None, None, Part::Whole, false).unwrap().contact_changes.is_none();
    s.clock.now = Some(NOW + DAY - 1);
    let read = not_whole(&s);
    apply_ews_directory(&mut s, &read).unwrap();
    assert!(waits(&s), "within the day the create waits for a whole read");
    s.clock.now = Some(NOW + DAY + 1);
    apply_ews_directory(&mut s, &EwsDirectoryResult { account, email: ME.into(), url: URL.into(), ..Default::default() }).unwrap();
    assert!(waits(&s), "a run that read no contacts says nothing of it");
    let stopped = EwsDirectoryResult {
        account,
        email: ME.into(),
        url: URL.into(),
        contacts: vec![ContactsDownload { account, email: ME.into(), complete: false, read_at: s.now(), ..Default::default() }],
        ..Default::default()
    };
    apply_ews_directory(&mut s, &stopped).unwrap();
    assert!(waits(&s), "nor does one that stopped before the server answered about any contact");
    let book = mailcraft_model::contact_sync::RemoteContactFolder {
        id: "pf-book".into(),
        name: "Phones".into(),
        owner: mailcraft_model::contact_sync::FolderOwner::Public,
        ..Default::default()
    };
    s.mailbox.account_mut(account).unwrap().opened_public =
        vec![mailcraft_model::PublicFolder { id: "pf-book".into(), name: "Phones".into(), kind: mailcraft_model::PublicFolderKind::Contacts }];
    let mut public = not_whole(&s);
    public.contacts[0].folder = Some(book);
    apply_ews_directory(&mut s, &public).unwrap();
    assert!(waits(&s), "nor one that read nothing but a public folder's address book");
    let read = not_whole(&s);
    apply_ews_directory(&mut s, &read).unwrap();
    assert!(!waits(&s), "after a day of reads that never stood whole, it goes up again");
}

/// Only its own book's read lets a new contact whose answer was lost go up again after a day: not
/// one that was stopped after some of its contacts, and not another book's, read through or whole.
/// Else it would be made a second time, unseen in the book it is in already (benandez on #3093).
#[test]
fn an_unconfirmed_create_waits_until_its_own_book_was_read_through() {
    for into_main in [true, false] {
        let (mut s, account) = session();
        s.clock.now = Some(NOW);
        let second = || RemoteContactFolder { id: "ab-2".into(), name: "Second".into(), writable: true, ..Default::default() };
        // (Named as a run names it: the main book by no id.)
        let main = || RemoteContactFolder { name: "Contacts".into(), writable: true, ..Default::default() };
        let list = |folder: Option<RemoteContactFolder>, contacts: &[&str], read_at: i64| ContactsDownload {
            account,
            email: ME.into(),
            contacts: contacts.iter().map(|id| RemoteContact { id: (*id).into(), display_name: (*id).into(), ..Default::default() }).collect(),
            folder,
            read_at,
            ..Default::default()
        };
        let take = |s: &mut Session, contacts: Vec<ContactsDownload>| {
            apply_ews_directory(s, &EwsDirectoryResult { account, email: ME.into(), url: URL.into(), contacts, ..Default::default() }).unwrap();
        };
        let whole = |folder, at| ContactsDownload { complete: true, through: true, ..list(folder, &[], at) };
        take(&mut s, vec![whole(Some(main()), 0), whole(Some(second()), 0)]);
        let remote = if into_main { "" } else { "ab-2" };
        let to = s.mailbox.contact_folders.iter().find(|f| f.account == account && f.remote == remote).unwrap().id;
        s.run("people.new", &json!({"displayName": "Ada", "folder": to})).unwrap();
        let op = ews_directory_request(&s, account, None, None, Part::Whole, false).unwrap().contact_changes.unwrap().ops.swap_remove(0);
        assert_eq!(op.folder.is_empty(), into_main, "it goes into the book asked for");
        let outcome = ContactOutcome { op, result: ContactResult::Done, ..Default::default() };
        let uploaded = ContactsUploaded { account, email: ME.into(), outcomes: vec![outcome], ..Default::default() };
        let sent = EwsDirectoryResult { account, email: ME.into(), url: URL.into(), contacts_uploaded: Some(uploaded), ..Default::default() };
        apply_ews_directory(&mut s, &sent).unwrap();
        let waits = |s: &Session| ews_directory_request(s, account, None, None, Part::Whole, false).unwrap().contact_changes.is_none();
        let now = NOW + DAY + 1;
        s.clock.now = Some(now);
        let (own, other) = if into_main { (Some(main()), Some(second())) } else { (Some(second()), Some(main())) };
        take(&mut s, vec![list(own.clone(), &["c-1"], now)]);
        assert!(waits(&s), "its book's read was stopped after the first of its contacts");
        take(&mut s, vec![ContactsDownload { through: true, ..list(other.clone(), &["c-2"], now) }]);
        assert!(waits(&s), "only the other book answered");
        take(&mut s, vec![whole(other, now), list(own.clone(), &[], now)]);
        assert!(waits(&s), "the other book is whole, and its own was left out");
        take(&mut s, vec![ContactsDownload { through: true, ..list(own.clone(), &["c-1"], NOW) }]);
        assert!(waits(&s), "its own book was read through, but not after the contact was sent");
        take(&mut s, vec![ContactsDownload { through: true, ..list(own, &["c-1"], now) }]);
        assert!(!waits(&s), "its own book was read through, without it");
    }
}

/// A contacts list for another account is refused whole.
#[test]
fn a_contacts_list_for_another_account_is_refused() {
    let (mut s, account) = session();
    let list = ContactsDownload {
        account: 999,
        email: ME.into(),
        complete: true,
        contacts: vec![RemoteContact { id: "c-1".into(), display_name: "Nobody".into(), ..Default::default() }],
        ..Default::default()
    };
    let result = EwsDirectoryResult { account, email: ME.into(), url: URL.into(), contacts: vec![list], ..Default::default() };
    assert!(apply_ews_directory(&mut s, &result).is_err());
    assert!(s.mailbox.contacts.is_empty());
}

/// An address book the merge refuses is no calendar refused: the calendars are still taken in
/// whole, and their days aren't read again for it (#2416).
#[test]
fn an_address_book_refused_is_no_calendar_refused() {
    let (mut s, account) = session();
    let mut result = a_result(account);
    let folder =
        RemoteContactFolder { id: "book-1".into(), owner: mailcraft_model::contact_sync::FolderOwner::Person(String::new()), ..Default::default() };
    result.contacts.push(ContactsDownload { account, email: ME.into(), folder: Some(folder), complete: true, ..Default::default() });
    let said = apply_ews_directory(&mut s, &result).unwrap();
    assert_eq!((said["refused"].as_u64(), said["calendarsRefused"].as_u64()), (Some(1), Some(0)));
    // And a calendar refused is.
    let mut result = a_result(account);
    result.events.push(EventsDownload { account, email: ME.into(), calendar: "no such id".into(), from: 0, to: 10, ..Default::default() });
    assert_eq!(apply_ews_directory(&mut s, &result).unwrap()["calendarsRefused"], 1);
}

/// The calendars count as taken in only when their list was taken in and no calendar was refused:
/// a list that names no main calendar takes nothing in, nor does a run with no list (#2416 review).
#[test]
fn calendars_are_taken_only_when_their_list_was() {
    let (mut s, account) = session();
    assert_eq!(apply_ews_directory(&mut s, &a_result(account)).unwrap()["calendarsTaken"], true);
    let mut result = a_result(account);
    if let Some(list) = result.calendars.as_mut() {
        list.calendars.iter_mut().for_each(|calendar| calendar.main = false);
    }
    assert_eq!(apply_ews_directory(&mut s, &result).unwrap()["calendarsTaken"], false, "no main calendar: nothing taken");
    let result = EwsDirectoryResult { calendars: None, ..a_result(account) };
    assert_eq!(apply_ews_directory(&mut s, &result).unwrap()["calendarsTaken"], false, "no list read");
    let mut result = a_result(account);
    result.events.push(EventsDownload { account, email: ME.into(), calendar: "no such id".into(), from: 0, to: 10, ..Default::default() });
    assert_eq!(apply_ews_directory(&mut s, &result).unwrap()["calendarsTaken"], false, "a calendar refused");
}

/// A stretch of events read only in part — a row the reader couldn't pair leaves a hole and no
/// error — keeps the calendars from counting as taken, so Send/Receive doesn't mark those days
/// read and the days on screen read them again (CodeRabbit on #3093).
#[test]
fn a_stretch_of_events_read_in_part_leaves_the_calendars_untaken() {
    let (mut s, account) = session();
    let stretch = |complete: bool| EventsDownload { account, email: ME.into(), from: 0, to: 10, complete, ..Default::default() };
    let mut result = a_result(account);
    result.events.push(stretch(true));
    let said = apply_ews_directory(&mut s, &result).unwrap();
    assert_eq!((said["calendarsTaken"].as_bool(), said["calendarsRefused"].as_u64()), (Some(true), Some(0)), "a whole stretch: taken");
    let mut result = a_result(account);
    result.events.push(stretch(false));
    let said = apply_ews_directory(&mut s, &result).unwrap();
    assert_eq!(said["calendarsRefused"], 0, "nothing was refused");
    assert_eq!(said["calendarsTaken"], false, "but a stretch read in part leaves the calendars untaken");
}

/// A calendar the list names but the mailbox has no room for is not taken in: the calendars
/// don't count as taken, so their days are read again (#2416 review).
#[test]
fn a_calendar_left_out_at_the_cap_is_not_taken() {
    let (mut s, account) = session();
    // The account's main calendar is here already; the mailbox then holds as many as it may (200).
    assert_eq!(apply_ews_directory(&mut s, &a_result(account)).unwrap()["calendarsTaken"], true);
    while s.mailbox.calendars.len() < 200 {
        let id = s.mailbox.alloc_id();
        s.mailbox.calendars.push(mailcraft_model::Calendar { id, ..Default::default() });
    }
    let mut result = a_result(account);
    if let Some(list) = result.calendars.as_mut() {
        list.calendars.push(RemoteCalendar { id: "cal-new".into(), rights: Rights::Edit, ..Default::default() });
    }
    assert_eq!(apply_ews_directory(&mut s, &result).unwrap()["calendarsTaken"], false);
    // The same list with nothing to add is taken whole.
    assert_eq!(apply_ews_directory(&mut s, &a_result(account)).unwrap()["calendarsTaken"], true);
}

/// A host result that names a late public descriptor and, beside it, an ordinary download for
/// the same server id: the descriptor holds the list back, but the ordinary download is taken in
/// for the ordinary row that is stored — only public downloads wait for a closed folder
/// (#1270 review).
#[test]
fn an_ordinary_download_survives_a_closed_public_descriptor_of_its_id() {
    let (mut s, account) = session();
    let main = || RemoteCalendar { id: "cal-main".into(), name: String::new(), main: true, rights: Rights::Edit, ..Default::default() };
    let team = RemoteCalendar { id: "pf-team".into(), name: "Team".into(), group: "Work".into(), rights: Rights::Edit, ..Default::default() };
    let first = CalendarsDownload { account, email: ME.into(), complete: true, calendars: vec![main(), team], ..Default::default() };
    apply_ews_directory(&mut s, &EwsDirectoryResult { account, email: ME.into(), calendars: Some(first), ..Default::default() }).unwrap();
    let start = 1_791_795_600;
    let late = RemoteCalendar { id: "pf-team".into(), name: "Team".into(), group: mailcraft_model::PUBLIC_GROUP.into(), ..Default::default() };
    let second = CalendarsDownload { account, email: ME.into(), complete: true, calendars: vec![main(), late], ..Default::default() };
    let events = EventsDownload {
        account,
        email: ME.into(),
        calendar: "pf-team".into(),
        from: start - DAY,
        to: start + DAY,
        complete: false,
        events: vec![RemoteEvent {
            id: "ev-t".into(),
            change_key: "k1".into(),
            title: "Planning".into(),
            start,
            end: start + 3_600,
            ..Default::default()
        }],
        ..Default::default()
    };
    apply_ews_directory(
        &mut s,
        &EwsDirectoryResult { account, email: ME.into(), calendars: Some(second), events: vec![events], ..Default::default() },
    )
    .unwrap();
    let team = s.mailbox.calendars.iter().find(|c| c.origin.id == "pf-team").expect("the ordinary calendar stands").id;
    assert!(
        s.mailbox.events.values().any(|e| e.calendar == team && e.title == "Planning"),
        "its ordinary download was taken in: the closed folder's id isn't its word"
    );
    assert!(s.mailbox.calendars.iter().all(|c| c.origin.id != "pf-team" || c.group != mailcraft_model::PUBLIC_GROUP), "and no public row was made");
}

/// An ordinary calendar that shares the picked folder's server id is read for the days asked for:
/// its series are asked about against that stretch, not the folder's wider one — a far-off
/// one-occurrence series would drop out of the ask otherwise (#1270 review).
#[test]
fn an_ordinary_calendar_sharing_a_pick_s_id_asks_for_its_own_stretch() {
    let (mut s, account) = session();
    let start = 1_791_795_600;
    s.clock.now = Some(start);
    let series = RemoteEvent {
        id: "series-far".into(),
        change_key: "sk".into(),
        uid: "uid-far".into(),
        title: "Far".into(),
        // (A daily series that begins twenty months out: the days asked for reach it, and the
        // public stretch — a year ahead of today — doesn't.)
        start: start + 600 * DAY,
        end: start + 600 * DAY + 900,
        kind: RemoteEventKind::SeriesMaster,
        recurrence: Some(mailcraft_model::Recurrence { freq: mailcraft_model::Freq::Daily, interval: 1, ..Default::default() }),
        ..Default::default()
    };
    let list = CalendarsDownload {
        account,
        email: ME.into(),
        complete: true,
        calendars: vec![RemoteCalendar { id: "cal-x".into(), rights: Rights::Edit, ..Default::default() }],
        ..Default::default()
    };
    let download = EventsDownload {
        account,
        email: ME.into(),
        calendar: "cal-x".into(),
        from: start - DAY,
        to: start + 700 * DAY,
        complete: true,
        events: vec![series],
        ..Default::default()
    };
    apply_ews_directory(
        &mut s,
        &EwsDirectoryResult { account, email: ME.into(), calendars: Some(list), events: vec![download], ..Default::default() },
    )
    .unwrap();
    // (A pick of the same id as the ordinary calendar's server id — the ordinary row must not take the public stretch.)
    s.mailbox.account_mut(account).unwrap().opened_public =
        vec![mailcraft_model::PublicFolder { id: "cal-x".into(), name: "Same id".into(), kind: mailcraft_model::PublicFolderKind::Calendar }];
    let request = ews_directory_request(&s, account, Some(start - DAY), Some(start + 700 * DAY), Part::Whole, true).unwrap();
    assert!(
        request.series.iter().any(|ask| ask.calendar == "cal-x" && ask.series.contains(&"series-far".to_owned())),
        "the ordinary calendar's series is asked about against the days asked for: {:?}",
        request.series
    );
}

/// An ordinary calendar and a public mirror that answer to one server id ask about their series
/// apart: each ask holds its own row's series and says its own group, so the read of one never
/// asks the other's ids — a far series of the ordinary cache must not ride the public read,
/// which would then request it outside the public window (#1270 review).
#[test]
fn one_server_id_asks_its_ordinary_and_its_public_series_apart() {
    let (mut s, account) = session();
    s.clock.now = Some(NOW);
    // (The ordinary row, made the way a read makes it.)
    let list = CalendarsDownload {
        account,
        email: ME.into(),
        complete: true,
        calendars: vec![RemoteCalendar { id: "cal-x".into(), rights: Rights::Edit, ..Default::default() }],
        ..Default::default()
    };
    let download = EventsDownload {
        account,
        email: ME.into(),
        calendar: "cal-x".into(),
        from: NOW - DAY,
        to: NOW + DAY,
        complete: true,
        events: vec![RemoteEvent {
            id: "series-own".into(),
            change_key: "sk-own".into(),
            uid: "uid-own".into(),
            title: "Own".into(),
            start: NOW,
            end: NOW + 900,
            kind: RemoteEventKind::SeriesMaster,
            recurrence: Some(mailcraft_model::Recurrence { freq: mailcraft_model::Freq::Daily, interval: 1, ..Default::default() }),
            ..Default::default()
        }],
        ..Default::default()
    };
    apply_ews_directory(
        &mut s,
        &EwsDirectoryResult { account, email: ME.into(), calendars: Some(list), events: vec![download], ..Default::default() },
    )
    .unwrap();
    // (The mirror of the picked folder under the same server id, its own cached series beside
    // it — the state a repair can leave, with both rows standing.)
    s.mailbox.account_mut(account).unwrap().opened_public =
        vec![mailcraft_model::PublicFolder { id: "cal-x".into(), name: "Same id".into(), kind: mailcraft_model::PublicFolderKind::Calendar }];
    let mirror_id = s.mailbox.alloc_id();
    s.mailbox.calendars.push(mailcraft_model::Calendar {
        id: mirror_id,
        name: "Same id".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: mailcraft_model::Origin { account, id: "cal-x".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.events.insert(
        901,
        std::sync::Arc::new(mailcraft_model::Event {
            id: 901,
            calendar: mirror_id,
            start: mailcraft_time::DateTime::from_timestamp(NOW, 0),
            end: mailcraft_time::DateTime::from_timestamp(NOW + 900, 0),
            origin: mailcraft_model::Origin { account, id: "series-mirror".into(), ..Default::default() },
            recurrence: Some(mailcraft_model::Recurrence { freq: mailcraft_model::Freq::Daily, interval: 1, ..Default::default() }),
            ..Default::default()
        }),
    );
    let request = ews_directory_request(&s, account, Some(NOW - DAY), Some(NOW + 700 * DAY), Part::Whole, true).unwrap();
    let asks: Vec<&_> = request.series.iter().filter(|ask| ask.calendar == "cal-x").collect();
    assert_eq!(asks.len(), 2, "one ask for the ordinary row and one for the mirror: {:?}", request.series);
    let ordinary = asks.iter().find(|ask| ask.group != mailcraft_model::PUBLIC_GROUP).expect("the ordinary row's ask says its group");
    let mirror = asks.iter().find(|ask| ask.group == mailcraft_model::PUBLIC_GROUP).expect("the mirror's ask says the public group");
    assert!(ordinary.series.contains(&"series-own".to_owned()), "the ordinary ask holds its own series: {:?}", ordinary.series);
    assert!(!ordinary.series.contains(&"series-mirror".to_owned()), "and none of the mirror's: {:?}", ordinary.series);
    assert!(mirror.series.contains(&"series-mirror".to_owned()), "the mirror's ask holds its own series: {:?}", mirror.series);
    assert!(!mirror.series.contains(&"series-own".to_owned()), "and none of the ordinary calendar's: {:?}", mirror.series);
}

/// An ordinary calendar row answering to a picked folder's server id must not claim the room
/// of the mirror ask beside it: the run asks for the mirror first, so its series can't be cut
/// out of the request by the rows that only share the id (#1270 review).
#[test]
fn the_mirror_ask_leaves_before_the_ordinary_row_under_its_picked_id() {
    let (mut s, account) = session();
    s.clock.now = Some(NOW);
    s.mailbox.account_mut(account).unwrap().opened_public =
        vec![mailcraft_model::PublicFolder { id: "cal-x".into(), name: "Same id".into(), kind: mailcraft_model::PublicFolderKind::Calendar }];
    let row = |s: &mut crate::Session, id: mailcraft_model::Id, group: &str, series: &str| {
        s.mailbox.calendars.push(mailcraft_model::Calendar {
            id,
            name: "Same id".into(),
            group: group.into(),
            rights: Rights::Edit,
            origin: mailcraft_model::Origin { account, id: "cal-x".into(), ..Default::default() },
            ..Default::default()
        });
        s.mailbox.events.insert(
            id,
            std::sync::Arc::new(mailcraft_model::Event {
                id,
                calendar: id,
                start: mailcraft_time::DateTime::from_timestamp(NOW, 0),
                end: mailcraft_time::DateTime::from_timestamp(NOW + 900, 0),
                origin: mailcraft_model::Origin { account, id: series.into(), ..Default::default() },
                recurrence: Some(mailcraft_model::Recurrence { freq: mailcraft_model::Freq::Daily, interval: 1, ..Default::default() }),
                ..Default::default()
            }),
        );
    };
    // (The ordinary row first, the mirror behind it: the order the rows stand in the mailbox.)
    row(&mut s, 900, "", "series-own");
    row(&mut s, 901, mailcraft_model::PUBLIC_GROUP, "series-mirror");
    let request = ews_directory_request(&s, account, Some(NOW - DAY), Some(NOW + DAY), Part::Whole, true).unwrap();
    let asks: Vec<&_> = request.series.iter().filter(|ask| ask.calendar == "cal-x").collect();
    assert_eq!(asks.len(), 2, "one ask per row: {:?}", request.series);
    assert_eq!(asks[0].group, mailcraft_model::PUBLIC_GROUP, "the mirror claims its room before the ordinary row under its picked id");
}

/// A late public descriptor for a folder nobody has shown must not suppress an explicitly
/// ordinary download for the same server id: the download says what it is, and `calendar_for`
/// makes the ordinary row beside it just as it would have without the descriptor (#1270 review).
#[test]
fn an_explicitly_ordinary_download_stands_beside_a_late_public_descriptor() {
    let (mut s, account) = session();
    let main = RemoteCalendar { id: "cal-main".into(), name: String::new(), main: true, rights: Rights::Edit, ..Default::default() };
    let late = RemoteCalendar { id: "pf-x".into(), name: "Late".into(), group: mailcraft_model::PUBLIC_GROUP.into(), ..Default::default() };
    let list = CalendarsDownload { account, email: ME.into(), complete: true, calendars: vec![main, late], ..Default::default() };
    let events = EventsDownload {
        account,
        email: ME.into(),
        calendar: "pf-x".into(),
        group: "Work".into(),
        from: NOW - DAY,
        to: NOW + DAY,
        complete: true,
        events: vec![RemoteEvent {
            id: "ev-x".into(),
            change_key: "k-x".into(),
            title: "Real".into(),
            start: NOW,
            end: NOW + 3_600,
            ..Default::default()
        }],
        ..Default::default()
    };
    apply_ews_directory(&mut s, &EwsDirectoryResult { account, email: ME.into(), calendars: Some(list), events: vec![events], ..Default::default() })
        .unwrap();
    let work = s.mailbox.calendars.iter().find(|c| c.origin.id == "pf-x" && c.group != mailcraft_model::PUBLIC_GROUP);
    let work = work.expect("the ordinary download's own word makes its row, late descriptor or not");
    assert!(
        s.mailbox.events.values().any(|e| e.calendar == work.id && e.title == "Real"),
        "and its appointment comes with it: {:?}",
        s.mailbox.events.keys().collect::<Vec<_>>()
    );
    assert!(s.mailbox.calendars.iter().all(|c| c.group != mailcraft_model::PUBLIC_GROUP), "no public row was made for the closed folder");
}

/// The same download with a Calendar-kind pick standing under the id — but no cached row yet:
/// the prerequisite that waits for the descriptor's read-only row guards public and ambiguous
/// downloads only. A download that names the server's ordinary group is no public folder's
/// events; `calendar_for` gives it an ordinary row with ordinary rights, pick or no pick
/// (#1270 review, round 19).
#[test]
fn an_ordinary_download_is_applied_though_a_calendar_kind_pick_stands_under_its_id() {
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public =
        vec![mailcraft_model::PublicFolder { id: "pf-x".into(), name: "Team".into(), kind: mailcraft_model::PublicFolderKind::Calendar }];
    let events = EventsDownload {
        account,
        email: ME.into(),
        calendar: "pf-x".into(),
        group: "Work".into(),
        from: NOW - DAY,
        to: NOW + DAY,
        complete: true,
        events: vec![RemoteEvent {
            id: "ev-x".into(),
            change_key: "k-x".into(),
            title: "Real".into(),
            start: NOW,
            end: NOW + 3_600,
            ..Default::default()
        }],
        ..Default::default()
    };
    apply_ews_directory(&mut s, &EwsDirectoryResult { account, email: ME.into(), events: vec![events], ..Default::default() }).unwrap();
    let work = s.mailbox.calendars.iter().find(|c| c.origin.id == "pf-x" && c.group != mailcraft_model::PUBLIC_GROUP);
    let work = work.expect("the ordinary download reaches calendar_for though the pick stands");
    assert_ne!(work.rights, Rights::Read, "an ordinary row carries ordinary rights, not the mirror's");
    assert!(s.mailbox.events.values().any(|e| e.calendar == work.id && e.title == "Real"), "and its appointment comes with it");
}

/// The picked public calendars ask about their series first: the cache can hold more calendars
/// than one run asks about — own calendars a read left out of its list keep their place there —
/// and such an own calendar must not use up the room a picked one asks with (#1270 review).
#[test]
fn a_picked_public_calendar_keeps_its_place_in_the_series_ask() {
    let (mut s, account) = session();
    let start = 1_791_795_600; // Daily from Monday 2026-10-12 09:00 UTC.
    // (The public stretch is worked out from the clock: pinned, the request below doesn't depend
    // on the day the test runs (#1270 review).)
    s.clock.now = Some(start);
    let series = |n: usize| RemoteEvent {
        id: format!("series-{n}"),
        change_key: format!("sk-{n}"),
        uid: format!("uid-{n}"),
        title: format!("Stand-up {n}"),
        start,
        end: start + 900,
        kind: RemoteEventKind::SeriesMaster,
        recurrence: Some(mailcraft_model::Recurrence { freq: mailcraft_model::Freq::Daily, interval: 1, ..Default::default() }),
        ..Default::default()
    };
    // (No main calendar in the lists: the engine takes no own calendar list from one of those,
    // and the events below name their calendar by id, which is what makes it.)
    let own_calendar = |n: usize| RemoteCalendar { id: format!("cal-{n}"), rights: Rights::Edit, ..Default::default() };
    let own_download = |n: usize| EventsDownload {
        account,
        email: ME.into(),
        calendar: format!("cal-{n}"),
        from: start - DAY,
        to: start + 10 * DAY,
        complete: true,
        events: vec![series(n)],
        ..Default::default()
    };
    // One read of an account with as many calendars as one run lists: all of them whole.
    let first = EwsDirectoryResult {
        account,
        email: ME.into(),
        url: URL.into(),
        calendars: Some(CalendarsDownload {
            account,
            email: ME.into(),
            complete: true,
            calendars: (0..mailcraft_model::remote::MAX_REMOTE_CALENDARS).map(own_calendar).collect(),
            ..Default::default()
        }),
        events: (0..mailcraft_model::remote::MAX_REMOTE_CALENDARS).map(own_download).collect(),
        ..Default::default()
    };
    apply_ews_directory(&mut s, &first).unwrap();
    // The owner picks a public calendar, which stands beside them in the next read's list: the
    // cache now holds one calendar more than one run asks about of the account's own.
    s.mailbox.account_mut(account).unwrap().opened_public = vec![mailcraft_model::PublicFolder {
        id: "pf-holidays".into(),
        name: "Team / Holidays".into(),
        kind: mailcraft_model::PublicFolderKind::Calendar,
    }];
    let second = EwsDirectoryResult {
        account,
        email: ME.into(),
        url: URL.into(),
        calendars: Some(CalendarsDownload {
            account,
            email: ME.into(),
            complete: true,
            calendars: (0..mailcraft_model::remote::MAX_REMOTE_CALENDARS)
                .map(own_calendar)
                .chain(std::iter::once(RemoteCalendar {
                    id: "pf-holidays".into(),
                    name: "Team / Holidays".into(),
                    group: mailcraft_model::PUBLIC_GROUP.into(),
                    rights: Rights::Read,
                    ..Default::default()
                }))
                .collect(),
            ..Default::default()
        }),
        events: vec![EventsDownload {
            account,
            email: ME.into(),
            group: mailcraft_model::PUBLIC_GROUP.into(),
            calendar: "pf-holidays".into(),
            from: start - DAY,
            to: start + 10 * DAY,
            complete: true,
            events: vec![series(1_000)],
            ..Default::default()
        }],
        ..Default::default()
    };
    apply_ews_directory(&mut s, &second).unwrap();
    assert_eq!(s.mailbox.calendars.iter().filter(|c| c.origin.account == account).count(), mailcraft_model::remote::MAX_REMOTE_CALENDARS + 1);
    let request = ews_directory_request(&s, account, Some(start - DAY), Some(start + 10 * DAY), Part::Whole, true).unwrap();
    assert_eq!(
        request.series.len(),
        mailcraft_model::remote::MAX_REMOTE_CALENDARS + 1,
        "as many asks as one run makes for its own, and the picked calendar beside them instead of one of them"
    );
    assert!(
        request.series.iter().any(|ask| ask.calendar == "pf-holidays" && ask.series.contains(&"series-1000".to_owned())),
        "the picked calendar keeps its place among the many own ones"
    );
    // A calendar-only read — the one that reads the picked calendar's series alone — keeps
    // that place too (#1365 review).
    let only = ews_directory_request(&s, account, Some(start - DAY), Some(start + 10 * DAY), Part::Calendar, true).unwrap();
    assert_eq!(only.series.len(), mailcraft_model::remote::MAX_REMOTE_CALENDARS + 1, "as many asks as one run makes, calendar-only too");
    assert!(
        only.series.iter().any(|ask| ask.calendar == "pf-holidays" && ask.series.contains(&"series-1000".to_owned())),
        "the picked calendar keeps its place in a calendar-only read as well"
    );
}

/// Twenty picked public calendars with series of their own used to fill the bound the asks
/// shared: an own calendar the server stopped listing lost its named lookup even though the run
/// read far fewer calendars than the bound, and a series deleted there stayed cached. The picks
/// ask within a bound of their own now; the ordinary calendars keep the asks of a run without
/// picks (#1270 review round 20).
#[test]
fn picked_calendars_do_not_take_ordinary_series_lookups_out_of_the_run() {
    let (mut s, account) = session();
    let start = 1_791_795_600; // Daily from Monday 2026-10-12 09:00 UTC.
    s.clock.now = Some(start);
    let series = |n: usize| RemoteEvent {
        id: format!("series-{n}"),
        change_key: format!("sk-{n}"),
        uid: format!("uid-{n}"),
        title: format!("Stand-up {n}"),
        start,
        end: start + 900,
        kind: RemoteEventKind::SeriesMaster,
        recurrence: Some(mailcraft_model::Recurrence { freq: mailcraft_model::Freq::Daily, interval: 1, ..Default::default() }),
        ..Default::default()
    };
    let own_calendar = |n: usize| RemoteCalendar { id: format!("cal-{n}"), rights: Rights::Edit, ..Default::default() };
    let own_download = |n: usize| EventsDownload {
        account,
        email: ME.into(),
        calendar: format!("cal-{n}"),
        from: start - DAY,
        to: start + 10 * DAY,
        complete: true,
        events: vec![series(n)],
        ..Default::default()
    };
    // One whole read of an account with as many calendars as one run lists.
    let first = EwsDirectoryResult {
        account,
        email: ME.into(),
        url: URL.into(),
        calendars: Some(CalendarsDownload {
            account,
            email: ME.into(),
            complete: true,
            calendars: (0..mailcraft_model::remote::MAX_REMOTE_CALENDARS).map(own_calendar).collect(),
            ..Default::default()
        }),
        events: (0..mailcraft_model::remote::MAX_REMOTE_CALENDARS).map(own_download).collect(),
        ..Default::default()
    };
    apply_ews_directory(&mut s, &first).unwrap();
    // The owner picks every public calendar a run may hold, and each gets a mirror with a
    // series of its own.
    s.mailbox.account_mut(account).unwrap().opened_public = (0..mailcraft_model::MAX_PUBLIC_FOLDERS)
        .map(|n| mailcraft_model::PublicFolder {
            id: format!("pf-{n}"),
            name: format!("Team / Holiday {n}"),
            kind: mailcraft_model::PublicFolderKind::Calendar,
        })
        .collect();
    let picked_calendar = |n: usize| RemoteCalendar {
        id: format!("pf-{n}"),
        name: format!("Team / Holiday {n}"),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        rights: Rights::Read,
        ..Default::default()
    };
    let picked_download = |n: usize| EventsDownload {
        account,
        email: ME.into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        calendar: format!("pf-{n}"),
        from: start - DAY,
        to: start + 10 * DAY,
        complete: true,
        events: vec![series(1_000 + n)],
        ..Default::default()
    };
    let second = EwsDirectoryResult {
        account,
        email: ME.into(),
        url: URL.into(),
        calendars: Some(CalendarsDownload {
            account,
            email: ME.into(),
            complete: false,
            calendars: (0..mailcraft_model::remote::MAX_REMOTE_CALENDARS - mailcraft_model::MAX_PUBLIC_FOLDERS)
                .map(own_calendar)
                .chain((0..mailcraft_model::MAX_PUBLIC_FOLDERS).map(picked_calendar))
                .collect(),
            ..Default::default()
        }),
        events: (0..mailcraft_model::MAX_PUBLIC_FOLDERS).map(picked_download).collect(),
        ..Default::default()
    };
    apply_ews_directory(&mut s, &second).unwrap();
    let request = ews_directory_request(&s, account, Some(start - DAY), Some(start + 10 * DAY), Part::Whole, true).unwrap();
    let ordinary = request.series.iter().filter(|ask| ask.group != mailcraft_model::PUBLIC_GROUP).count();
    assert_eq!(ordinary, mailcraft_model::remote::MAX_REMOTE_CALENDARS, "every own calendar keeps its lookup beside twenty picks");
    assert!(
        request.series.iter().any(|ask| ask.calendar == "cal-99" && ask.series.contains(&"series-99".to_owned())),
        "the own calendar a shared bound would have dropped keeps its named lookup"
    );
    let public = request.series.iter().filter(|ask| ask.group == mailcraft_model::PUBLIC_GROUP).count();
    assert_eq!(public, mailcraft_model::MAX_PUBLIC_FOLDERS, "every picked calendar asks within its own bound too");
}

/// A picked public folder's mirror stands read-only beside the account's own calendars. A late
/// events-only download that names the folder's id with the server's ordinary group answers for
/// an ordinary calendar, not the mirror — but the resolution matched by id alone, merged the
/// appointment into the read-only row and let the download's sweep answer for days the mirror
/// never read. The mirror keeps its own appointment; the ordinary one stands on a row of its
/// download's kind, with ordinary rights (#1270 review round 20).
#[test]
fn an_ordinary_download_for_a_picked_folder_id_does_not_move_into_the_mirror() {
    let (mut s, account) = session();
    let start = 1_791_795_600; // Monday 2026-10-12 09:00 UTC.
    s.clock.now = Some(start);
    let holiday = RemoteEvent {
        id: "ev-holiday".into(),
        change_key: "sk-h".into(),
        uid: "uid-h".into(),
        title: "Public holiday".into(),
        start,
        end: start + 3600,
        kind: RemoteEventKind::Single,
        ..Default::default()
    };
    s.mailbox.account_mut(account).unwrap().opened_public =
        vec![mailcraft_model::PublicFolder { id: "pf-room".into(), name: "Team / Room".into(), kind: mailcraft_model::PublicFolderKind::Calendar }];
    let mirrored = EwsDirectoryResult {
        account,
        email: ME.into(),
        url: URL.into(),
        calendars: Some(CalendarsDownload {
            account,
            email: ME.into(),
            complete: false,
            calendars: vec![RemoteCalendar {
                id: "pf-room".into(),
                name: "Team / Room".into(),
                group: mailcraft_model::PUBLIC_GROUP.into(),
                rights: Rights::Read,
                ..Default::default()
            }],
            ..Default::default()
        }),
        events: vec![EventsDownload {
            account,
            email: ME.into(),
            group: mailcraft_model::PUBLIC_GROUP.into(),
            calendar: "pf-room".into(),
            from: start - DAY,
            to: start + DAY,
            complete: true,
            events: vec![holiday],
            ..Default::default()
        }],
        ..Default::default()
    };
    apply_ews_directory(&mut s, &mirrored).unwrap();
    let mirror = s.mailbox.calendars.iter().find(|c| c.origin.account == account && c.origin.id == "pf-room").unwrap().id;

    // A late events-only download naming the same folder id with the server's ordinary group.
    let work = RemoteEvent {
        id: "ev-work".into(),
        change_key: "sk-w".into(),
        uid: "uid-w".into(),
        title: "Sprint review".into(),
        start,
        end: start + 900,
        kind: RemoteEventKind::Single,
        ..Default::default()
    };
    let late = EwsDirectoryResult {
        account,
        email: ME.into(),
        url: URL.into(),
        events: vec![EventsDownload {
            account,
            email: ME.into(),
            group: "Work".into(),
            calendar: "pf-room".into(),
            from: start - DAY,
            to: start + DAY,
            complete: true,
            events: vec![work],
            ..Default::default()
        }],
        ..Default::default()
    };
    apply_ews_directory(&mut s, &late).unwrap();
    let holiday = s
        .mailbox
        .events
        .values()
        .find(|e| e.title == "Public holiday")
        .expect("the mirror keeps its appointment through a complete ordinary download");
    let review = s.mailbox.events.values().find(|e| e.title == "Sprint review").expect("the ordinary appointment is taken in");
    assert_eq!(holiday.calendar, mirror, "the folder's appointment stays on the mirror");
    assert_ne!(review.calendar, mirror, "the ordinary appointment does not move into the read-only mirror");
    let ordinary = s.mailbox.calendars.iter().find(|c| c.id == review.calendar).unwrap();
    assert_eq!(ordinary.group, "Work", "the appointment stands on a row of its download's kind");
    assert_eq!(ordinary.rights, Rights::Edit, "and that row is nobody's read-only mirror");
    assert_eq!(
        s.mailbox.calendars.iter().find(|c| c.id == mirror).unwrap().group,
        mailcraft_model::PUBLIC_GROUP,
        "the mirror stands for the folder alone"
    );
}

/// A repaired file can leave a picked folder's mirror and an ordinary calendar of the account
/// under one server id, each on a number of its own. A group-less download resolves to the row
/// the resolution settles on — the ordinary row — and that row's kind alone classifies the
/// merge: a mirror standing beside it is no word that the ordinary events wait in a read-only
/// folder whose queue never empties. A category the server never heard of stays here and waits
/// to go up (#1270 review round 20; while the two rows shared one number the read was refused
/// before it could classify — `a_gone_answer_asked_under_a_shared_number_removes_nothing`).
#[test]
fn a_mirror_beside_an_ordinary_row_does_not_classify_its_download_read_only() {
    let (mut s, account) = session();
    let start = 1_791_795_600; // Monday 2026-10-12 09:00 UTC.
    s.clock.now = Some(start);
    let event = RemoteEvent {
        id: "ev-1".into(),
        change_key: "sk-1".into(),
        uid: "uid-1".into(),
        title: "Stand-up".into(),
        start,
        end: start + 900,
        kind: RemoteEventKind::Single,
        ..Default::default()
    };
    let first = EwsDirectoryResult {
        account,
        email: ME.into(),
        url: URL.into(),
        calendars: Some(CalendarsDownload {
            account,
            email: ME.into(),
            complete: false,
            calendars: vec![RemoteCalendar { id: "cal-1".into(), rights: Rights::Edit, ..Default::default() }],
            ..Default::default()
        }),
        events: vec![EventsDownload {
            account,
            email: ME.into(),
            calendar: "cal-1".into(),
            from: start - DAY,
            to: start + DAY,
            complete: true,
            events: vec![event],
            ..Default::default()
        }],
        ..Default::default()
    };
    apply_ews_directory(&mut s, &first).unwrap();
    // The mailbox as repair can leave it: the owner picks a folder the ordinary calendar already
    // answers to, and the mirror row answers to the same server id beside it.
    s.mailbox.account_mut(account).unwrap().opened_public =
        vec![mailcraft_model::PublicFolder { id: "cal-1".into(), name: "Team / Room".into(), kind: mailcraft_model::PublicFolderKind::Calendar }];
    let ordinary = s.mailbox.calendars.iter().find(|c| c.origin.account == account && c.origin.id == "cal-1").unwrap().id;
    s.mailbox.calendars.push(mailcraft_model::Calendar {
        id: ordinary + 100,
        name: "Team / Room".into(),
        visible: true,
        group: mailcraft_model::PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: mailcraft_model::Origin { account, id: "cal-1".into(), ..Default::default() },
        ..Default::default()
    });
    // A category given here the server never heard of, on the very version it last sent.
    let here = s.mailbox.events.values().find(|e| e.title == "Stand-up").unwrap().id;
    if let Ok(ev) = s.mailbox.event_mut(here) {
        ev.categories = vec!["Urgent".into()];
    }
    let again = RemoteEvent {
        id: "ev-1".into(),
        change_key: "sk-1".into(),
        uid: "uid-1".into(),
        title: "Stand-up".into(),
        start,
        end: start + 900,
        kind: RemoteEventKind::Single,
        ..Default::default()
    };
    crate::cmd::remote::take_in_events(
        &mut s,
        &EventsDownload {
            account,
            email: ME.into(),
            calendar: "cal-1".into(),
            from: start - DAY,
            to: start + DAY,
            complete: true,
            has_categories: true,
            events: vec![again],
            ..Default::default()
        },
    )
    .unwrap();
    assert!(
        s.mailbox
            .event_changes
            .iter()
            .any(|ch| ch.account == account && ch.kind == mailcraft_model::remote::EventChangeKind::Update && ch.remote == "ev-1"),
        "the category waits to go up: the ordinary row answered for this download, not the mirror beside it"
    );
    assert_eq!(s.mailbox.event(here).map(|e| e.categories.clone()).unwrap_or_default(), vec!["Urgent".to_owned()], "and it stays here meanwhile");
}

/// The directory wrapper drops a public descriptor for a folder nobody has open. The list it
/// leaves behind no longer claims to be whole: with the hole torn out, its sweep would read an
/// ordinary calendar of the same server id as deleted, though the dropped descriptor was the
/// only word about that id (#1270 review).
#[test]
fn a_dropped_public_descriptor_does_not_condemn_an_ordinary_calendar() {
    let (mut s, account) = session();
    let main = || RemoteCalendar { id: "cal-main".into(), name: String::new(), main: true, rights: Rights::Edit, ..Default::default() };
    let team = RemoteCalendar { id: "pf-team".into(), name: "Team".into(), group: "Work".into(), rights: Rights::Edit, ..Default::default() };
    let first = CalendarsDownload { account, email: ME.into(), complete: true, calendars: vec![main(), team], ..Default::default() };
    apply_ews_directory(&mut s, &EwsDirectoryResult { account, email: ME.into(), calendars: Some(first), ..Default::default() }).unwrap();
    assert!(s.mailbox.calendars.iter().any(|c| c.origin.id == "pf-team"), "the ordinary calendar came in");
    // (A late result still carries pf-team, as a public folder this owner never opened.)
    let late = RemoteCalendar { id: "pf-team".into(), name: "Team".into(), group: mailcraft_model::PUBLIC_GROUP.into(), ..Default::default() };
    let second = CalendarsDownload { account, email: ME.into(), complete: true, calendars: vec![main(), late], ..Default::default() };
    let applied =
        apply_ews_directory(&mut s, &EwsDirectoryResult { account, email: ME.into(), calendars: Some(second), ..Default::default() }).unwrap();
    assert_eq!(applied["calendarsTaken"], json!(false), "the list with a hole in it takes nothing in: {applied:?}");
    assert!(
        s.mailbox.calendars.iter().any(|c| c.origin.id == "pf-team"),
        "the ordinary calendar stands: the dropped descriptor said nothing about it"
    );
}

/// A picked folder's mirror and an ordinary calendar can share one local number after a repair.
/// The ask of the one number takes in the other's series, and the server's NotFound answer comes
/// back as an explicit gone for the mirror's own name: under a shared number the answer says
/// nothing about which row it answers for, and nothing is removed — the whole read is refused
/// until closing and reopening the folder gives the rows numbers of their own (#1270 review
/// round 20, ordinary side widened in round 32). With the mirror row out of the way the ordinary
/// calendar stands alone on the number, and its gone answer removes its series again.
#[test]
fn a_gone_answer_asked_under_a_shared_number_removes_nothing() {
    let (mut s, account) = session();
    s.clock.now = Some(NOW);
    let number: mailcraft_model::Id = 46;
    s.mailbox.calendars.push(mailcraft_model::Calendar {
        id: number,
        name: "Work".into(),
        rights: Rights::Edit,
        origin: mailcraft_model::Origin { account, id: "cal-work".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.calendars.push(mailcraft_model::Calendar {
        id: number,
        name: "Team / Room".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: mailcraft_model::Origin { account, id: "pf-room".into(), ..Default::default() },
        ..Default::default()
    });
    let series = |id: mailcraft_model::Id, remote: &str| {
        std::sync::Arc::new(mailcraft_model::Event {
            id,
            calendar: number,
            start: mailcraft_time::DateTime::from_timestamp(NOW, 0),
            end: mailcraft_time::DateTime::from_timestamp(NOW + 900, 0),
            origin: mailcraft_model::Origin { account, id: remote.into(), ..Default::default() },
            recurrence: Some(mailcraft_model::Recurrence { freq: mailcraft_model::Freq::Daily, interval: 1, ..Default::default() }),
            ..Default::default()
        })
    };
    s.mailbox.events.insert(900, series(900, "s-work"));
    s.mailbox.events.insert(901, series(901, "s-mirror"));
    let gone = |names: Vec<String>| EventsDownload {
        account,
        email: ME.into(),
        calendar: "cal-work".into(),
        from: NOW - DAY,
        to: NOW + DAY,
        complete: false,
        gone: names,
        ..Default::default()
    };
    let refused = crate::cmd::remote::take_in_events(&mut s, &gone(vec!["s-mirror".into()]));
    assert!(refused.is_err(), "a gone under the shared number is refused: the answer can't say which row it answers for");
    assert!(s.mailbox.events.values().any(|e| e.origin.id == "s-mirror"), "the refusal removes nothing: the mirror's series stands: {:?}", refused);
    assert!(s.mailbox.events.values().any(|e| e.origin.id == "s-work"), "and the ordinary series was not named either");
    // (The mirror row out of the way, the number answers to the ordinary calendar alone.)
    s.mailbox.calendars.retain(|c| c.origin.id != "pf-room");
    crate::cmd::remote::take_in_events(&mut s, &gone(vec!["s-work".into()])).unwrap();
    assert!(!s.mailbox.events.values().any(|e| e.origin.id == "s-work"), "an exclusive number is answered for as before");
}

/// A picked mirror's gone answer speaks for the mirror's own row: an ordinary event of the same
/// account that the server happens to call by the same name stands on its own calendar and is
/// not the mirror's to remove — the exclusive number only says no other row shares the mirror's
/// local number, nothing about events on the account's other calendars (#1270 review round 23).
#[test]
fn a_public_gone_sweep_leaves_an_ordinary_event_under_the_same_server_name() {
    let (mut s, account) = session();
    s.clock.now = Some(NOW);
    s.mailbox.account_mut(account).unwrap().opened_public =
        vec![mailcraft_model::PublicFolder { id: "pf-x".into(), name: "Team".into(), kind: mailcraft_model::PublicFolderKind::Calendar }];
    s.mailbox.calendars.push(mailcraft_model::Calendar {
        id: 60,
        name: "Work".into(),
        rights: Rights::Edit,
        origin: mailcraft_model::Origin { account, id: "cal-own".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.calendars.push(mailcraft_model::Calendar {
        id: 61,
        name: "Team".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: mailcraft_model::Origin { account, id: "pf-x".into(), ..Default::default() },
        ..Default::default()
    });
    let series = |id: mailcraft_model::Id, calendar: mailcraft_model::Id| {
        std::sync::Arc::new(mailcraft_model::Event {
            id,
            calendar,
            start: mailcraft_time::DateTime::from_timestamp(NOW, 0),
            end: mailcraft_time::DateTime::from_timestamp(NOW + 900, 0),
            origin: mailcraft_model::Origin { account, id: "s-x".into(), ..Default::default() },
            recurrence: Some(mailcraft_model::Recurrence { freq: mailcraft_model::Freq::Daily, interval: 1, ..Default::default() }),
            ..Default::default()
        })
    };
    s.mailbox.events.insert(900, series(900, 60));
    s.mailbox.events.insert(901, series(901, 61));
    let download = EventsDownload {
        account,
        email: ME.into(),
        calendar: "pf-x".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        from: NOW - DAY,
        to: NOW + DAY,
        complete: false,
        gone: vec!["s-x".into()],
        ..Default::default()
    };
    crate::cmd::remote::take_in_events(&mut s, &download).unwrap();
    assert!(!s.mailbox.events.values().any(|e| e.calendar == 61), "the mirror's own series under the gone name goes");
    assert!(s.mailbox.events.values().any(|e| e.calendar == 60), "the ordinary calendar's same-named series is the mirror's answer's reach");
}

/// A mirror's download meets the mirror's own events: the server's name space crosses its
/// folders, and an ordinary appointment of the same account that it happens to call by the same
/// name is not the mirror's to reuse or replace. The download adds its copy to the mirror and
/// leaves the ordinary appointment as it is (#1270 review round 25).
#[test]
fn a_public_download_leaves_an_ordinary_appointment_under_the_same_server_name() {
    let (mut s, account) = session();
    s.clock.now = Some(NOW);
    s.mailbox.account_mut(account).unwrap().opened_public =
        vec![mailcraft_model::PublicFolder { id: "pf-x".into(), name: "Team".into(), kind: mailcraft_model::PublicFolderKind::Calendar }];
    s.mailbox.calendars.push(mailcraft_model::Calendar {
        id: 60,
        name: "Work".into(),
        rights: Rights::Edit,
        origin: mailcraft_model::Origin { account, id: "cal-own".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.calendars.push(mailcraft_model::Calendar {
        id: 61,
        name: "Team".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: mailcraft_model::Origin { account, id: "pf-x".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.events.insert(
        900,
        std::sync::Arc::new(mailcraft_model::Event {
            id: 900,
            calendar: 60,
            title: "Doctor visit".into(),
            start: mailcraft_time::DateTime::from_timestamp(NOW, 0),
            end: mailcraft_time::DateTime::from_timestamp(NOW + 900, 0),
            origin: mailcraft_model::Origin { account, id: "s-x".into(), ..Default::default() },
            ..Default::default()
        }),
    );
    let download = EventsDownload {
        account,
        email: ME.into(),
        calendar: "pf-x".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        from: NOW - DAY,
        to: NOW + DAY,
        complete: false,
        events: vec![RemoteEvent {
            id: "s-x".into(),
            title: "Team stand-up".into(),
            start: NOW,
            end: NOW + 900,
            kind: RemoteEventKind::Single,
            ..Default::default()
        }],
        ..Default::default()
    };
    crate::cmd::remote::take_in_events(&mut s, &download).unwrap();
    let own = s.mailbox.events.values().find(|e| e.calendar == 60).expect("the ordinary appointment stands on its own calendar");
    assert_eq!(own.title, "Doctor visit", "and keeps what it is here");
    assert_eq!(own.origin.id, "s-x");
    let mirror = s.mailbox.events.values().find(|e| e.calendar == 61).expect("the mirror gets its own copy of the download");
    assert_eq!(mirror.title, "Team stand-up");
    assert_eq!(mirror.origin.id, "s-x");
}

/// The server padded the id it reports for a folder: `" pf-x "` is the picked folder `"pf-x"`.
/// A descriptor and a download under the padded id belong to that pick's mirror, and their days
/// are taken in; comparing the raw text would pass them by and leave the mirror's days stale
/// (#1270 review round 21).
#[test]
fn a_padded_server_id_meets_the_pick_it_belongs_to() {
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public =
        vec![mailcraft_model::PublicFolder { id: "pf-x".into(), name: "Team".into(), kind: mailcraft_model::PublicFolderKind::Calendar }];
    let start = 1_791_795_600;
    let list = CalendarsDownload {
        account,
        email: ME.into(),
        complete: true,
        calendars: vec![
            RemoteCalendar { id: "cal-main".into(), name: String::new(), main: true, rights: Rights::Edit, ..Default::default() },
            RemoteCalendar {
                id: " pf-x ".into(),
                name: "Team".into(),
                group: mailcraft_model::PUBLIC_GROUP.into(),
                rights: Rights::Read,
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    apply_ews_directory(&mut s, &EwsDirectoryResult { account, email: ME.into(), calendars: Some(list), ..Default::default() }).unwrap();
    let events = EventsDownload {
        account,
        email: ME.into(),
        calendar: " pf-x ".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        from: start - DAY,
        to: start + DAY,
        complete: true,
        events: vec![RemoteEvent {
            id: "ev-p".into(),
            change_key: "k1".into(),
            title: "Padded day".into(),
            start,
            end: start + 3_600,
            ..Default::default()
        }],
        ..Default::default()
    };
    let said = apply_ews_directory(&mut s, &EwsDirectoryResult { account, email: ME.into(), events: vec![events], ..Default::default() }).unwrap();
    assert_eq!(said["calendarsRefused"].as_u64(), Some(0), "the padded id is the pick's folder: {said}");
    let mirror = s
        .mailbox
        .calendars
        .iter()
        .find(|c| c.origin.account == account && c.origin.id.trim() == "pf-x" && c.group == mailcraft_model::PUBLIC_GROUP)
        .expect("the mirror stands");
    assert!(s.mailbox.events.values().any(|e| e.calendar == mirror.id && e.title == "Padded day"), "the padded download came into the mirror");
}

/// The server padded the id it reports for a picked address book too: `" pf-phones "` is the
/// picked book `"pf-phones"`. The directory apply compares the ids trimmed, like the contacts
/// merge and the calendar guard beside it do — on the raw text the padded download was passed
/// over quietly, and the book's contacts never arrived (#1270 review round 32).
#[test]
fn a_padded_book_id_meets_the_contacts_pick_it_belongs_to() {
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public =
        vec![mailcraft_model::PublicFolder { id: "pf-phones".into(), name: "Phones".into(), kind: mailcraft_model::PublicFolderKind::Contacts }];
    let contact = RemoteContact { id: "c-9".into(), display_name: "Grace H.".into(), ..Default::default() };
    let book = RemoteContactFolder {
        id: " pf-phones ".into(),
        name: "Phones".into(),
        owner: mailcraft_model::contact_sync::FolderOwner::Public,
        writable: false,
        ..Default::default()
    };
    let list = ContactsDownload { account, email: ME.into(), complete: true, contacts: vec![contact], folder: Some(book), ..Default::default() };
    let said =
        apply_ews_directory(&mut s, &EwsDirectoryResult { account, email: ME.into(), url: URL.into(), contacts: vec![list], ..Default::default() })
            .unwrap();
    assert_eq!(said["contacts"], json!(1), "the padded id is the pick's book: {said}");
    assert!(s.mailbox.contacts.values().any(|c| c.origin.id == "c-9"), "the padded download came into the picked book");
}

/// A download that names no group is an ordinary calendar's read. Where the mailbox keeps only
/// the read-only mirror of that server id — the owner's pick, whose descriptor came — the read is
/// none of the mirror's business: taken in, its appointments would join a mirror whose sweep
/// answers for days it never read. It waits, refused, for an ordinary row of its own
/// (#1270 review round 21).
#[test]
fn a_groupless_download_is_refused_where_only_a_mirror_of_the_pick_stands() {
    let (mut s, account) = session();
    s.mailbox.account_mut(account).unwrap().opened_public =
        vec![mailcraft_model::PublicFolder { id: "pf-x".into(), name: "Team / Holidays".into(), kind: mailcraft_model::PublicFolderKind::Calendar }];
    let start = 1_791_795_600;
    let list = CalendarsDownload {
        account,
        email: ME.into(),
        complete: true,
        calendars: vec![
            RemoteCalendar { id: "cal-main".into(), name: String::new(), main: true, rights: Rights::Edit, ..Default::default() },
            RemoteCalendar {
                id: "pf-x".into(),
                name: "Team / Holidays".into(),
                group: mailcraft_model::PUBLIC_GROUP.into(),
                rights: Rights::Read,
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    apply_ews_directory(&mut s, &EwsDirectoryResult { account, email: ME.into(), calendars: Some(list), ..Default::default() }).unwrap();
    let events = EventsDownload {
        account,
        email: ME.into(),
        calendar: "pf-x".into(),
        from: start - DAY,
        to: start + DAY,
        complete: true,
        events: vec![RemoteEvent {
            id: "ev-o".into(),
            change_key: "k1".into(),
            title: "Ordinary day".into(),
            start,
            end: start + 3_600,
            ..Default::default()
        }],
        ..Default::default()
    };
    let said = apply_ews_directory(&mut s, &EwsDirectoryResult { account, email: ME.into(), events: vec![events], ..Default::default() }).unwrap();
    assert_eq!(said["calendarsRefused"].as_u64(), Some(1), "the groupless read waits while only the mirror stands: {said}");
    assert!(!s.mailbox.events.values().any(|e| e.title == "Ordinary day"), "no appointment joins the mirror");
    let mirror = s
        .mailbox
        .calendars
        .iter()
        .find(|c| c.origin.account == account && c.origin.id == "pf-x" && c.group == mailcraft_model::PUBLIC_GROUP)
        .expect("the mirror stands");
    assert!(!s.mailbox.events.values().any(|e| e.calendar == mirror.id), "the mirror holds nothing of this read");
}

/// The wrapper admits a group-less download when an ordinary row of the server id stands — and
/// the merge must land on that same row. A mirror stored ahead of it answers to the server id
/// too, and the first row was the mirror's: ordinary appointments on it would join a read-only
/// mirror whose sweep answers for days it never read. Rows are taken by kind, not by storage
/// order (#1270 review round 22).
#[test]
fn a_groupless_download_takes_the_ordinary_row_behind_a_mirror_ahead_of_it() {
    let (mut s, account) = session();
    s.clock.now = Some(NOW);
    s.mailbox.account_mut(account).unwrap().opened_public =
        vec![mailcraft_model::PublicFolder { id: "pf-x".into(), name: "Team / Holidays".into(), kind: mailcraft_model::PublicFolderKind::Calendar }];
    // (The mailbox as a damaged file leaves it: the picked mirror saved first, the ordinary
    // calendar of the same server id second, each under a number of its own.)
    s.mailbox.calendars.push(mailcraft_model::Calendar {
        id: 46,
        name: "Team / Holidays".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: mailcraft_model::Origin { account, id: "pf-x".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.calendars.push(mailcraft_model::Calendar {
        id: 47,
        name: "Holidays".into(),
        group: "My Calendars".into(),
        rights: Rights::Edit,
        origin: mailcraft_model::Origin { account, id: "pf-x".into(), ..Default::default() },
        ..Default::default()
    });
    let start = 1_791_795_600;
    let events = EventsDownload {
        account,
        email: ME.into(),
        calendar: "pf-x".into(),
        from: start - DAY,
        to: start + DAY,
        complete: true,
        events: vec![RemoteEvent {
            id: "ev-o".into(),
            change_key: "k1".into(),
            title: "Ordinary day".into(),
            start,
            end: start + 3_600,
            ..Default::default()
        }],
        ..Default::default()
    };
    let said = apply_ews_directory(&mut s, &EwsDirectoryResult { account, email: ME.into(), events: vec![events], ..Default::default() }).unwrap();
    assert_eq!(said["calendarsRefused"].as_u64(), Some(0), "the ordinary row admits the group-less read: {said}");
    let held = s.mailbox.events.values().find(|e| e.title == "Ordinary day").expect("the appointment is held");
    assert_eq!(held.calendar, 47, "the group-less download lands on the ordinary row, not the mirror stored ahead of it");
}

/// The guard before the merge judged the shared number by the first row of the server id: with
/// the mirror — sharing its number with a file calendar — standing ahead of the ordinary row of
/// the same id, an ordinary download was refused for a number it never joins. The guard resolves
/// the row the download merges into, and the ordinary row with a number of its own answers
/// (#1270 review round 21).
#[test]
fn an_ordinary_download_beside_a_shared_number_mirror_merges_into_its_own_row() {
    let (mut s, account) = session();
    s.clock.now = Some(NOW);
    s.mailbox.account_mut(account).unwrap().opened_public =
        vec![mailcraft_model::PublicFolder { id: "pf-room".into(), name: "Room".into(), kind: mailcraft_model::PublicFolderKind::Calendar }];
    let shared: mailcraft_model::Id = 46;
    let own: mailcraft_model::Id = 47;
    // (The mirror shares its number with a calendar of the file; the ordinary row of the same
    // server id stands beside it with a number of its own, behind the mirror in the list.)
    s.mailbox.calendars.push(mailcraft_model::Calendar {
        id: shared,
        name: "Team / Room".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: mailcraft_model::Origin { account, id: "pf-room".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.calendars.push(mailcraft_model::Calendar {
        id: shared,
        name: "Work".into(),
        rights: Rights::Edit,
        origin: mailcraft_model::Origin { account, id: "cal-work".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.calendars.push(mailcraft_model::Calendar {
        id: own,
        name: "Room".into(),
        rights: Rights::Edit,
        origin: mailcraft_model::Origin { account, id: "pf-room".into(), ..Default::default() },
        ..Default::default()
    });
    let download = EventsDownload {
        account,
        email: ME.into(),
        calendar: "pf-room".into(),
        group: "My Calendars".into(),
        from: NOW - DAY,
        to: NOW + DAY,
        complete: true,
        events: vec![RemoteEvent {
            id: "ev-o".into(),
            change_key: "k1".into(),
            title: "Room day".into(),
            start: NOW,
            end: NOW + 3_600,
            ..Default::default()
        }],
        ..Default::default()
    };
    crate::cmd::remote::take_in_events(&mut s, &download).unwrap();
    assert!(
        s.mailbox.events.values().any(|e| e.title == "Room day" && e.calendar == own),
        "the ordinary row with its own number answers for the ordinary download: {:?}",
        s.mailbox.events.values().map(|e| (e.title.as_str(), e.calendar)).collect::<Vec<_>>()
    );
}

/// The calendar `cal-x` of `account` with the appointment `ev-own` in it: their numbers.
fn own_calendar_with_an_appointment(s: &mut Session, account: Id) -> (Id, Id) {
    let list = CalendarsDownload {
        account,
        email: ME.into(),
        complete: true,
        calendars: vec![
            RemoteCalendar { id: "cal-main".into(), main: true, rights: Rights::Edit, ..Default::default() },
            RemoteCalendar { id: "cal-x".into(), name: "Team plan".into(), rights: Rights::Edit, ..Default::default() },
        ],
        ..Default::default()
    };
    let download = EventsDownload {
        account,
        email: ME.into(),
        calendar: "cal-x".into(),
        from: NOW - DAY,
        to: NOW + DAY,
        complete: true,
        events: vec![RemoteEvent {
            id: "ev-own".into(),
            change_key: "ck".into(),
            title: "Planning".into(),
            start: NOW,
            end: NOW + 900,
            ..Default::default()
        }],
        ..Default::default()
    };
    apply_ews_directory(s, &EwsDirectoryResult { account, email: ME.into(), calendars: Some(list), events: vec![download], ..Default::default() })
        .unwrap();
    let event = s.mailbox.events.values().find(|e| e.origin.id == "ev-own").unwrap();
    (event.calendar, event.id)
}

/// A read-only public mirror of `account`: its row at `at` in the list, under the number `id`.
fn mirror_row(s: &mut Session, at: usize, id: Id, account: Id, remote: &str) {
    s.mailbox.account_mut(account).unwrap().opened_public.push(mailcraft_model::PublicFolder {
        id: remote.into(),
        name: "Holidays".into(),
        kind: mailcraft_model::PublicFolderKind::Calendar,
    });
    let row = mailcraft_model::Calendar {
        id,
        name: "Holidays".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: mailcraft_model::Origin { account, id: remote.into(), ..Default::default() },
        ..Default::default()
    };
    s.mailbox.calendars.insert(at, row);
}

/// Another account's read-only mirror saved first under the number of an own calendar: a change
/// made to the own appointment goes up, to the calendar it is in, and nothing is said to be held
/// back for want of rights (#3184 review).
#[test]
fn a_change_goes_up_though_another_accounts_mirror_is_first_under_its_number() {
    let mut s = Session::at(mailcraft_model::Mailbox::default(), NOW, 0);
    let mut add =
        |email: &str| s.run("account.add", &json!({"email": email, "kind": "exchange", "ews": {"url": URL}})).unwrap()["id"].as_u64().unwrap();
    let (account, other) = (add(ME), add("ben@example.org"));
    let (calendar, event) = own_calendar_with_an_appointment(&mut s, account);
    mirror_row(&mut s, 0, calendar, other, "pf-h");
    s.run("calendar.edit", &json!({"id": event, "title": "Planning, moved"})).unwrap();
    let ops = crate::cmd::remote::event_upload(&s, account).unwrap().ops;
    assert_eq!(ops.len(), 1, "the change goes up");
    assert_eq!((ops[0].remote.as_str(), ops[0].calendar.as_str()), ("ev-own", "cal-x"));
    assert!(crate::cmd::remote::held_for_rights(&s.mailbox, account).is_empty());
    assert_eq!(s.mailbox.event_account(s.mailbox.event(event).unwrap()), account, "and its categories are its own account's");
}

/// The agent's category check uses the row that matches the event's own account, not the first
/// row under a damaged shared calendar number.
#[test]
fn categories_given_uses_the_events_own_calendar_row() {
    let mut s = Session::empty();
    let other =
        s.run("account.add", &json!({"email": "other@example.org", "kind": "exchange", "ews": {"url": URL}})).unwrap()["id"].as_u64().unwrap();
    let number = 50_000;
    s.mailbox.calendars.push(mailcraft_model::Calendar {
        id: number,
        name: "Other".into(),
        origin: mailcraft_model::Origin { account: other, id: "other-cal".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.calendars.push(mailcraft_model::Calendar { id: number, name: "Local".into(), ..Default::default() });

    let new = crate::cmd::calendar::categories_given(&s, "calendar.new", &json!({"calendar": number, "categories": ["Blue"]})).unwrap();
    assert_eq!(new.0, 0, "a new local event uses the local row, not the first row's account");
    let event = s.mailbox.add_event(mailcraft_model::Event { calendar: number, title: "Local".into(), ..Default::default() }).unwrap();
    let edit = crate::cmd::calendar::categories_given(&s, "calendar.edit", &json!({"id": event, "categories": ["Blue"]})).unwrap();
    assert_eq!(edit.0, 0, "an edit uses the event's own row, not the first row's account");
}

/// An own appointment and, first in the mailbox, a public mirror's copy that carries the same
/// server name: the copy's number and the appointment's.
fn a_mirrors_copy_and_the_appointment(s: &mut Session, account: Id) -> (Id, Id) {
    let (calendar, event) = own_calendar_with_an_appointment(s, account);
    let at = s.mailbox.calendars.len();
    mirror_row(s, at, 9_001, account, "pf-h");
    let own = s.mailbox.event(event).unwrap().clone();
    s.mailbox.remove_event(event).unwrap();
    let copy = s.mailbox.add_event(mailcraft_model::Event { id: 0, calendar: 9_001, title: "Copy".into(), ..own.clone() }).unwrap();
    let event = s.mailbox.add_event(mailcraft_model::Event { id: 0, calendar, ..own }).unwrap();
    assert!(copy < event);
    (copy, event)
}

/// A public mirror's copy can carry the server's name of an own appointment: a change the server
/// refuses is put back on the appointment it was made to, never on the copy (#3184 review).
#[test]
fn a_refused_change_is_put_back_on_its_own_appointment_not_on_a_mirrors_copy() {
    let (mut s, account) = session();
    s.clock.now = Some(NOW);
    let (copy, event) = a_mirrors_copy_and_the_appointment(&mut s, account);
    s.run("calendar.edit", &json!({"id": event, "title": "Changed"})).unwrap();
    let op = crate::cmd::remote::event_upload(&s, account).unwrap().ops.remove(0);
    let outcomes = vec![mailcraft_model::remote::EventOutcome { op, result: mailcraft_model::remote::EventResult::Refused, ..Default::default() }];
    let uploaded = mailcraft_model::remote::EventsUploaded { account, email: ME.into(), outcomes, ..Default::default() };
    crate::cmd::remote::apply_event_outcomes(&mut s, &uploaded).unwrap();
    assert_eq!(s.mailbox.event(event).unwrap().title, "Planning", "put back as it was");
    assert_eq!(s.mailbox.event(copy).unwrap().title, "Copy", "the mirror's copy is left alone");
}

/// A deletion undone while it was on its way, which the server carried out: the appointment is
/// made anew there, and a mirror's copy of the same server name is left alone (#3184 review).
#[test]
fn a_deletion_undone_on_its_way_makes_the_appointment_anew_not_a_mirrors_copy() {
    let (mut s, account) = session();
    s.clock.now = Some(NOW);
    let (copy, event) = a_mirrors_copy_and_the_appointment(&mut s, account);
    s.run("calendar.delete", &json!({"id": event})).unwrap();
    let op = crate::cmd::remote::event_upload(&s, account).unwrap().ops.remove(0);
    assert_eq!((op.kind, op.event), (mailcraft_model::remote::EventChangeKind::Delete, event));
    s.run("edit.undo", &json!({})).unwrap();
    let outcomes = vec![mailcraft_model::remote::EventOutcome { op, result: mailcraft_model::remote::EventResult::Done, ..Default::default() }];
    let uploaded = mailcraft_model::remote::EventsUploaded { account, email: ME.into(), outcomes, ..Default::default() };
    crate::cmd::remote::apply_event_outcomes(&mut s, &uploaded).unwrap();
    assert_eq!(s.mailbox.event(copy).unwrap().origin.id, "ev-own", "the copy is left as it is");
    assert_eq!(s.mailbox.event(event).unwrap().origin.id, "", "the appointment is made anew");
    let waiting: Vec<_> = s.mailbox.event_changes.iter().map(|c| (c.kind, c.event)).collect();
    assert_eq!(waiting, [(mailcraft_model::remote::EventChangeKind::Create, event)]);
}

/// A change's answer that finds its appointment deleted meanwhile lands on nothing: not on a
/// mirror's copy of the same server name, which the owner never changed (#3184 review).
#[test]
fn an_answer_whose_appointment_is_gone_leaves_a_mirrors_copy_alone() {
    let (mut s, account) = session();
    s.clock.now = Some(NOW);
    let (copy, event) = a_mirrors_copy_and_the_appointment(&mut s, account);
    s.run("calendar.edit", &json!({"id": event, "title": "Changed"})).unwrap();
    let op = crate::cmd::remote::event_upload(&s, account).unwrap().ops.remove(0);
    s.run("calendar.delete", &json!({"id": event})).unwrap();
    let was = s.mailbox.event(copy).unwrap().clone();
    let outcomes = vec![mailcraft_model::remote::EventOutcome {
        op,
        result: mailcraft_model::remote::EventResult::Done,
        change_key: "ck-new".into(),
        ..Default::default()
    }];
    let uploaded = mailcraft_model::remote::EventsUploaded { account, email: ME.into(), outcomes, ..Default::default() };
    crate::cmd::remote::apply_event_outcomes(&mut s, &uploaded).unwrap();
    assert_eq!(s.mailbox.event(copy).unwrap(), &was, "the copy is left as it is");
    assert!(s.mailbox.event_checks.iter().all(|check| check.event != copy), "and nothing is looked up about it");
    assert!(s.mailbox.event_changes.iter().any(|c| c.kind == mailcraft_model::remote::EventChangeKind::Delete), "the deletion still goes");
}

/// A damaged file can leave a mirror and two calendars of the account's own under one number: an
/// appointment there can't be told from the mirror's, and the server's answer still finds it
/// when only its name is known (#3184 review).
#[test]
fn an_answer_finds_an_appointment_that_can_not_be_told_from_a_mirrors() {
    let (mut s, account) = session();
    s.clock.now = Some(NOW);
    let (calendar, event) = own_calendar_with_an_appointment(&mut s, account);
    s.run("calendar.edit", &json!({"id": event, "title": "Changed"})).unwrap();
    let mut op = crate::cmd::remote::event_upload(&s, account).unwrap().ops.remove(0);
    let mut twin = s.mailbox.calendars.iter().find(|c| c.id == calendar).unwrap().clone();
    twin.origin.id = "cal-twin".into();
    s.mailbox.calendars.push(twin);
    let at = s.mailbox.calendars.len();
    mirror_row(&mut s, at, calendar, account, "pf-h");
    assert!(crate::cmd::public_folders::holds_on_mirror(&s.mailbox, s.mailbox.event(event).unwrap()), "it can't be told");
    // (The number the change was made under names nothing any more.)
    op.event = 0;
    for change in &mut s.mailbox.event_changes {
        change.event = 0;
    }
    let outcomes = vec![mailcraft_model::remote::EventOutcome {
        op,
        result: mailcraft_model::remote::EventResult::Done,
        change_key: "ck-new".into(),
        ..Default::default()
    }];
    let uploaded = mailcraft_model::remote::EventsUploaded { account, email: ME.into(), outcomes, ..Default::default() };
    crate::cmd::remote::apply_event_outcomes(&mut s, &uploaded).unwrap();
    assert_eq!(s.mailbox.event(event).unwrap().origin.change_key, "ck-new");
}

/// The contacts the mailbox holds travel with the request, by the book they stand in: a
/// continuation of several pages asks about a held contact its listings step over before it lets
/// the merge remove the copy (#1270 review).
#[test]
fn a_request_says_what_the_mailbox_holds_in_each_own_book() {
    let (mut s, account) = session();
    let main_contact = RemoteContact { id: "c-1".into(), display_name: "Grace H.".into(), ..Default::default() };
    let second_contact = RemoteContact { id: "c-2".into(), display_name: "Ada L.".into(), ..Default::default() };
    let book = RemoteContactFolder { id: "ab-2".into(), name: "Second".into(), writable: true, ..Default::default() };
    let main = ContactsDownload { account, email: ME.into(), complete: true, contacts: vec![main_contact], ..Default::default() };
    let second =
        ContactsDownload { account, email: ME.into(), complete: true, contacts: vec![second_contact], folder: Some(book), ..Default::default() };
    apply_ews_directory(
        &mut s,
        &EwsDirectoryResult { account, email: ME.into(), url: URL.into(), contacts: vec![main, second], ..Default::default() },
    )
    .unwrap();
    // (A contact made here, not told to the server yet: the mailbox has it, but no server id
    // names it — it goes in no book's list.)
    s.run("people.new", &json!({"displayName": "Local", "email": "local@example.org"})).unwrap();
    let request = ews_directory_request(&s, account, None, None, Part::Whole, false).unwrap();
    let held = request.contact_held.expect("a contacts read says what the mailbox holds");
    let ids_of = |book: &str| held.iter().find(|b| b.book == book).map(|b| b.ids.clone()).unwrap_or_default();
    assert_eq!(ids_of(""), vec!["c-1".to_owned()], "the main book carries its contacts under the empty name the run reads it by");
    assert_eq!(ids_of("ab-2"), vec!["c-2".to_owned()], "the second book by its server id");
    // (A read of the calendar alone reads no books and sends no list of them either.)
    let calendar = ews_directory_request(&s, account, None, None, Part::Calendar, true).unwrap();
    assert!(calendar.contact_held.is_none(), "no books read, nothing held sent");
}

/// Another owner's main contacts folder is named by the empty id too: it is no book of the
/// account's own, and its contacts must not stand among the own main book's held ids, where the
/// run reads the book by that name (#3093 review).
#[test]
fn a_shared_folder_s_contacts_are_not_held_in_the_own_main_book() {
    use mailcraft_model::contact_sync::{ContactFolder, FolderOwner};
    let (mut s, account) = session();
    let main_contact = RemoteContact { id: "c-1".into(), display_name: "Grace H.".into(), ..Default::default() };
    let main = ContactsDownload { account, email: ME.into(), complete: true, contacts: vec![main_contact], ..Default::default() };
    apply_ews_directory(&mut s, &EwsDirectoryResult { account, email: ME.into(), url: URL.into(), contacts: vec![main], ..Default::default() })
        .unwrap();
    let own_main = s.mailbox.contact_folders.iter().find(|f| f.account == account && f.owner.is_own()).map(|f| f.id).expect("the own main book");
    // (A person's shared main folder: the same empty server name, listed first, holding a contact.)
    let shared =
        ContactFolder { id: 996, account, remote: String::new(), owner: FolderOwner::Person("friend@example.org".into()), ..Default::default() };
    s.mailbox.contact_folders.insert(0, shared);
    let mut theirs = (**s.mailbox.contacts.values().next().expect("a contact")).clone();
    theirs.id = 99_001;
    theirs.folder = 996;
    theirs.origin.id = "c-theirs".into();
    s.mailbox.contacts.insert(theirs.id, std::sync::Arc::new(theirs));
    assert!(own_main != 996);
    let request = ews_directory_request(&s, account, None, None, Part::Whole, false).unwrap();
    let held = request.contact_held.expect("a contacts read says what the mailbox holds");
    assert_eq!(held.iter().filter(|b| b.book.is_empty()).count(), 1, "one main book is held, the account's own: {held:?}");
    let ids = held.iter().find(|b| b.book.is_empty()).map(|b| b.ids.clone()).unwrap_or_default();
    assert_eq!(ids, vec!["c-1".to_owned()], "the shared folder's contact is not among the own main book's: {ids:?}");
}

/// A contact deleted here stays held in its own book until the server says it is gone: the
/// mailbox no longer holds it, but the queue of changes does, and a continuation that steps
/// over the id could call the book complete around it — the merge would then drop the Delete
/// the server was never told about, and the contact would come back (#1270 review round 36).
#[test]
fn a_pending_delete_stays_held_until_the_server_answers() {
    let (mut s, account) = session();
    let main_contact = RemoteContact { id: "c-1".into(), display_name: "Grace H.".into(), ..Default::default() };
    let main = ContactsDownload { account, email: ME.into(), complete: true, contacts: vec![main_contact], ..Default::default() };
    apply_ews_directory(&mut s, &EwsDirectoryResult { account, email: ME.into(), url: URL.into(), contacts: vec![main], ..Default::default() })
        .unwrap();
    let local = s.mailbox.contacts.values().find(|c| c.origin.id == "c-1").map(|c| c.id).expect("the server contact stands in the mailbox");
    s.run("people.delete", &json!({"id": local})).unwrap();
    assert!(s.mailbox.contacts.values().all(|c| c.origin.id != "c-1"), "the copy is gone from the mailbox");
    let request = ews_directory_request(&s, account, None, None, Part::Whole, false).unwrap();
    let held = request.contact_held.expect("a contacts read says what the mailbox holds");
    let ids_of = |book: &str| held.iter().find(|b| b.book == book).map(|b| b.ids.clone()).unwrap_or_default();
    assert!(ids_of("").contains(&"c-1".to_owned()), "the Delete the queue still holds stays held: {held:?}");
}

/// The account's own books carry their confirmation cursor the same way the picked public
/// books do: their by-id windows rotate over the same cached contacts on every refresh, and a
/// denied prefix would else spend every refresh while a deletion waiting behind it stays
/// unseen (#1270 review round 40).
#[test]
fn the_own_books_confirmation_cursor_walks_with_its_own_reads() {
    use mailcraft_model::contact_sync::{ContactFolder, FolderOwner};
    let (mut s, account) = session();
    s.mailbox.contact_folders.push(ContactFolder { id: 997, account, remote: String::new(), owner: FolderOwner::Own, ..Default::default() });
    let own = RemoteContact { id: "c-w-1".into(), display_name: "Grace H.".into(), ..Default::default() };
    let list = ContactsDownload {
        account,
        email: ME.into(),
        complete: true,
        contacts: vec![own],
        folder: Some(RemoteContactFolder { id: String::new(), name: "Contacts".into(), owner: FolderOwner::Own, ..Default::default() }),
        confirm_walked: 4,
        ..Default::default()
    };
    apply_ews_directory(&mut s, &EwsDirectoryResult { account, email: ME.into(), url: URL.into(), contacts: vec![list], ..Default::default() })
        .unwrap();
    let cursor_of = |s: &Session| -> u64 {
        s.mailbox.contact_folders.iter().find(|f| f.remote.is_empty() && f.owner == FolderOwner::Own).map(|f| f.confirm_cursor).unwrap_or(u64::MAX)
    };
    assert_eq!(cursor_of(&s), 4, "the own book's head stands where its confirmations stopped working");
    let request = ews_directory_request(&s, account, None, None, Part::Whole, false).unwrap();
    let cursor = request.contact_held.as_ref().and_then(|held| held.iter().find(|b| b.book.is_empty())).map(|b| b.cursor);
    assert_eq!(cursor, Some(4), "and the next request carries it");
}

/// A book's confirmation cursor steps from where the read began, once: the same result taken in
/// a second time — a host that retries an apply already taken — steps it no further, nor does a
/// read that began before another read of the book moved the head on. A step taken twice would
/// start the next window past ids nobody asked about (CodeRabbit on #3093).
#[test]
fn the_confirmation_cursor_steps_once_from_where_the_read_began() {
    use mailcraft_model::contact_sync::{ContactFolder, FolderOwner};
    let (mut s, account) = session();
    s.mailbox.contact_folders.push(ContactFolder { id: 997, account, remote: String::new(), owner: FolderOwner::Own, ..Default::default() });
    let read = |from: u64, walked: u32| EwsDirectoryResult {
        account,
        email: ME.into(),
        url: URL.into(),
        contacts: vec![ContactsDownload {
            account,
            email: ME.into(),
            complete: false,
            folder: Some(RemoteContactFolder { id: String::new(), name: "Contacts".into(), owner: FolderOwner::Own, ..Default::default() }),
            confirm_walked: walked,
            confirm_from: from,
            ..Default::default()
        }],
        ..Default::default()
    };
    let cursor_of = |s: &Session| -> u64 {
        s.mailbox.contact_folders.iter().find(|f| f.remote.is_empty() && f.owner == FolderOwner::Own).map(|f| f.confirm_cursor).unwrap_or(u64::MAX)
    };
    let first = read(0, 4);
    apply_ews_directory(&mut s, &first).unwrap();
    assert_eq!(cursor_of(&s), 4, "the read steps the head by what it walked");
    apply_ews_directory(&mut s, &first).unwrap();
    assert_eq!(cursor_of(&s), 4, "the same result again steps it no further");
    apply_ews_directory(&mut s, &read(0, 3)).unwrap();
    assert_eq!(cursor_of(&s), 4, "a read that began before the head moved on leaves it where it is");
    apply_ews_directory(&mut s, &read(4, 3)).unwrap();
    assert_eq!(cursor_of(&s), 7, "a read that began where the head stands steps it on");
}

/// A cut into another account's calendar is judged by that calendar, not by a read-only mirror of
/// the account the appointment comes from that has the same number (CodeRabbit on #3243).
#[test]
fn a_cut_is_judged_by_the_calendar_it_goes_to() {
    let (mut s, account) = session();
    s.clock.now = Some(NOW);
    let (_, event) = own_calendar_with_an_appointment(&mut s, account);
    let ben = s
        .run(
            "account.add",
            &json!({"email": "ben@example.org", "kind": "exchange", "ews": {"url": "https://exchange.example.org/EWS/Exchange.asmx"}}),
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let target = 9_000;
    s.mailbox.calendars.push(mailcraft_model::Calendar {
        id: target,
        name: "Bens".into(),
        rights: Rights::Edit,
        origin: mailcraft_model::Origin { account: ben, id: "bens-work".into(), ..Default::default() },
        ..Default::default()
    });
    let at = s.mailbox.calendars.len();
    mirror_row(&mut s, at, target, account, "pf-h");
    let start = s.mailbox.event(event).unwrap().start.iso();
    s.run("calendar.paste", &json!({"items": [{"id": event}], "start": start, "calendar": target, "cut": true})).unwrap();
    let moved = s.mailbox.event(event).unwrap();
    assert_eq!((moved.calendar, moved.origin.account), (target, ben));
}

/// An Exchange server account with a new contact, whose create goes up (at [`NOW`]) and is
/// answered with `remote`: the contact, and what was sent.
fn made_there(params: Value, remote: &str) -> (Session, Id, Id, RemoteContact) {
    let mut s = Session::at(mailcraft_model::Mailbox::default(), NOW, 0);
    let added = s.run("account.add", &json!({"email": ME, "kind": "exchange", "ews": {"url": URL}})).unwrap();
    let account = added["id"].as_u64().unwrap();
    listed(&mut s, account, NOW, Vec::new());
    let id = s.run("people.new", &params).unwrap()["id"].as_u64().unwrap();
    let sent = answered(&mut s, account, remote);
    (s, account, id, sent)
}

/// What waits to go up is answered as made, under the id `remote`: what was sent.
fn answered(s: &mut Session, account: Id, remote: &str) -> RemoteContact {
    let op = ews_directory_request(s, account, None, None, Part::Whole, false).unwrap().contact_changes.expect("it waits to go").ops.remove(0);
    let sent = op.values.clone();
    let outcome = ContactOutcome { op, result: ContactResult::Done, remote: remote.into(), change_key: "k-1".into(), ..Default::default() };
    let uploaded = ContactsUploaded { account, email: ME.into(), outcomes: vec![outcome], ..Default::default() };
    apply_ews_directory(
        s,
        &EwsDirectoryResult { account, email: ME.into(), url: URL.into(), contacts_uploaded: Some(uploaded), ..Default::default() },
    )
    .unwrap();
    sent
}

/// The whole list of the account's main contacts folder, read at `read_at`, is taken in: what is said.
fn listed(s: &mut Session, account: Id, read_at: i64, contacts: Vec<RemoteContact>) -> Vec<Value> {
    let list = ContactsDownload { account, email: ME.into(), complete: true, contacts, read_at, delta: "at-1".into(), ..Default::default() };
    let said = apply_ews_directory(s, &EwsDirectoryResult { account, email: ME.into(), url: URL.into(), contacts: vec![list], ..Default::default() });
    said.unwrap()["errors"].as_array().unwrap().clone()
}

/// The server says it made a new contact, and no list of the folder ever has it (#2747): it was
/// taken for one deleted there, and went from here with nothing said. It is kept on this
/// computer, and the owner told. A list read before the answer says nothing about it, and has the
/// folder read again.
#[test]
fn a_contact_the_server_said_it_made_and_never_lists_is_kept_here_and_said() {
    let (mut s, account, id, _) = made_there(json!({"first": "Grace", "last": "Hopper"}), "c-1");
    assert_eq!(listed(&mut s, account, NOW, Vec::new()), Vec::<Value>::new());
    assert_eq!(s.mailbox.contact(id).map(|c| c.origin.id.as_str()), Some("c-1"), "that list was read before the answer");
    s.clock.now = Some(NOW + 60);
    let next = ews_directory_request(&s, account, None, None, Part::Whole, false).unwrap();
    assert!(next.contact_states.is_empty(), "the folder is read again, though nothing in it changed: {:?}", next.contact_states);

    let said = listed(&mut s, account, NOW + 60, Vec::new());
    let kept = s.mailbox.contact(id).expect("the contact is not lost");
    assert_eq!((kept.folder, kept.origin.id.as_str(), kept.name()), (0, "", "Grace Hopper".to_string()));
    assert!(said.len() == 1 && said[0].as_str().unwrap().contains("Grace Hopper"), "the owner is told: {said:?}");
    // And that is that: neither said nor sent again.
    assert_eq!(listed(&mut s, account, NOW + 120, Vec::new()), Vec::<Value>::new());
    assert!(ews_directory_request(&s, account, None, None, Part::Whole, false).unwrap().contact_changes.is_none());
}

/// Once a list had it, a list without it says it was deleted there: it goes from here too.
#[test]
fn a_contact_the_server_listed_once_goes_when_it_is_deleted_there() {
    let (mut s, account, id, sent) = made_there(json!({"first": "Grace", "last": "Hopper"}), "c-1");
    let theirs = RemoteContact { id: "c-1".into(), change_key: "k-1".into(), ..sent };
    listed(&mut s, account, NOW + 60, vec![theirs]);
    assert_eq!(s.mailbox.contacts.len(), 1, "it is not there twice");
    assert_eq!(listed(&mut s, account, NOW + 120, Vec::new()), Vec::<Value>::new());
    assert!(s.mailbox.contact(id).is_none());
}

/// Undoing a step from before a list had the contact doesn't make it one no list has had: deleted
/// on the server after that, it goes from here.
#[test]
fn an_undo_leaves_a_contact_the_server_has_listed_since_listed() {
    let (mut s, account, id, sent) = made_there(json!({"first": "Grace", "last": "Hopper"}), "c-1");
    s.run("people.favorite", &json!({"id": id})).unwrap();
    let theirs = RemoteContact { id: "c-1".into(), change_key: "k-1".into(), ..sent };
    listed(&mut s, account, NOW + 60, vec![theirs]);
    s.run("edit.undo", &json!({})).unwrap();
    assert_eq!(s.mailbox.contact(id).map(|c| (c.favorite, c.unlisted)), Some((false, 0)));
    assert_eq!(listed(&mut s, account, NOW + 120, Vec::new()), Vec::<Value>::new());
    assert!(s.mailbox.contact(id).is_none());
}

/// A contact moved on before a list had it is another folder's to list.
#[test]
fn a_contact_moved_before_it_was_listed_is_not_waited_for_where_it_went() {
    let (mut s, _, id, _) = made_there(json!({"first": "Grace", "last": "Hopper"}), "c-1");
    assert_ne!(s.mailbox.contact(id).unwrap().unlisted, 0);
    s.run("people.moveToFolder", &json!({"ids": [id], "folder": 0})).unwrap();
    assert!(s.mailbox.contacts.values().all(|c| c.unlisted == 0) && s.mailbox.contacts.len() == 1);
}

/// The server's folder with a contact it only just said it made is gone: the contact stays.
#[test]
fn a_contact_made_in_a_folder_that_goes_before_it_was_listed_is_kept_here() {
    let (mut s, account) = session();
    let book = RemoteContactFolder { id: "ab-2".into(), name: "Suppliers".into(), writable: true, ..Default::default() };
    let list = ContactsDownload { account, email: ME.into(), complete: true, folder: Some(book), ..Default::default() };
    apply_ews_directory(&mut s, &EwsDirectoryResult { account, email: ME.into(), url: URL.into(), contacts: vec![list], ..Default::default() })
        .unwrap();
    let folder = s.mailbox.contact_folders.iter().find(|f| f.remote == "ab-2").unwrap().id;
    let id = s.run("people.new", &json!({"displayName": "Grace", "folder": folder})).unwrap()["id"].as_u64().unwrap();
    answered(&mut s, account, "c-1");
    let place = mailcraft_model::sync::JmapContactPlace {
        owner: mailcraft_model::contact_sync::FolderOwner::Own,
        state: String::new(),
        books: vec![String::new()],
    };
    let gone = EwsDirectoryResult { account, email: ME.into(), url: URL.into(), contact_listed: vec![place], ..Default::default() };
    let said = apply_ews_directory(&mut s, &gone).unwrap();
    assert_eq!(s.mailbox.contact(id).map(|c| c.folder), Some(0));
    assert_eq!(said["errors"].as_array().unwrap().len(), 1, "{said}");
}

/// The answer to a create names somebody else's contact: linked to that, the new one went from
/// here, as there twice. It waits to be found in a list instead.
#[test]
fn an_answer_that_names_another_contact_loses_neither() {
    let (mut s, account, ada, sent) = made_there(json!({"displayName": "Ada"}), "c-1");
    let ada_there = RemoteContact { id: "c-1".into(), change_key: "k-1".into(), ..sent };
    listed(&mut s, account, NOW + 60, vec![ada_there.clone()]);
    let grace = s.run("people.new", &json!({"displayName": "Grace"})).unwrap()["id"].as_u64().unwrap();
    let sent = answered(&mut s, account, "c-1");
    assert_eq!(s.run("people.get", &json!({"id": grace})).unwrap()["notSent"], true);
    let grace_there = RemoteContact { id: "c-2".into(), change_key: "k-2".into(), ..sent };
    listed(&mut s, account, NOW + 120, vec![ada_there, grace_there]);
    let ids = |id: Id| s.mailbox.contact(id).map(|c| c.origin.id.clone());
    assert_eq!((ids(ada), ids(grace), s.mailbox.contacts.len()), (Some("c-1".into()), Some("c-2".into()), 2));
}

/// A new contact's name parts make its full name on the server (#2747), and that comes back as a
/// name of its own: it isn't taken for one the owner gave it, or a corrected last name would
/// change nothing that is shown.
#[test]
fn the_full_name_made_of_the_parts_is_not_taken_for_a_name_the_owner_gave() {
    let (mut s, account, id, sent) = made_there(json!({"first": "Grace", "last": "Hoper"}), "c-1");
    let theirs = RemoteContact { id: "c-1".into(), change_key: "k-1".into(), display_name: "Grace Hoper".into(), ..sent };
    listed(&mut s, account, NOW + 60, vec![theirs.clone()]);
    assert_eq!(s.mailbox.contact(id).unwrap().display_name, "");
    s.run("people.edit", &json!({"id": id, "last": "Hopper"})).unwrap();
    assert_eq!(s.mailbox.contact(id).unwrap().name(), "Grace Hopper");
    // One the owner gave there is taken.
    let named = RemoteContact { display_name: "Amazing Grace".into(), ..theirs };
    listed(&mut s, account, NOW + 120, vec![named]);
    assert_eq!(s.mailbox.contact(id).unwrap().display_name, "Amazing Grace");
}
