// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What a calendar file holds (`calendar.readFile`), and where `file.import` puts it.

use mailcraft_model::remote::{CalendarsDownload, EventChangeKind, RemoteCalendar};
use mailcraft_model::{Event, Id, Rights};
use serde_json::{Value, json};

use crate::Session;
use crate::cmd::dav_sync_tests::{apply, listing};
use crate::cmd::{base64_encode, remote};

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;

/// A mailbox with nothing on its calendar.
fn session() -> Session {
    Session::at(mailcraft_model::Mailbox::with_local_account("", ""), NOW, 0)
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.run(id, &params).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn file(items: &[&str]) -> String {
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{}END:VCALENDAR\r\n", items.concat())
}

fn event(uid: &str, title: &str, lines: &str) -> String {
    format!("BEGIN:VEVENT\r\nUID:{uid}\r\nSUMMARY:{title}\r\n{lines}\r\nEND:VEVENT\r\n")
}

const EVENING: &str = "DTSTART:20261015T183000Z\r\nDTEND:20261015T203000Z";

fn read(s: &mut Session, text: &str) -> Value {
    run(s, "calendar.readFile", json!({"name": "a.ics", "data": base64_encode(text.as_bytes())}))
}

fn import(s: &mut Session, text: &str, calendar: Option<Id>) -> Result<Value, String> {
    let mut params = json!({"name": "a.ics", "data": base64_encode(text.as_bytes()), "skipKnown": true});
    if let Some(calendar) = calendar {
        params["calendar"] = json!(calendar);
    }
    s.run("file.import", &params).map_err(|e| e.to_string())
}

fn titled(s: &Session, title: &str) -> Vec<Event> {
    s.mailbox.events.values().filter(|e| e.title == title).map(|e| (**e).clone()).collect()
}

fn local_calendar(s: &mut Session, name: &str) -> Id {
    run(s, "calendar.addCalendar", json!({"name": name}))["id"].as_u64().unwrap()
}

/// With a Microsoft account whose calendars are `calendars` (name, may be changed).
fn with_server(calendars: &[(&str, bool)]) -> (Session, Id) {
    let mut s = session();
    let account = json!({"email": "ada@example.org", "kind": "microsoft", "provider": "microsoft", "tenant": "organizations"});
    let account = run(&mut s, "account.add", account)["id"].as_u64().unwrap();
    let calendars = calendars.iter().enumerate().map(|(n, (name, edit))| RemoteCalendar {
        id: format!("c-{n}"),
        name: (*name).into(),
        main: n == 0,
        rights: if *edit { Rights::Edit } else { Rights::Read },
        ..Default::default()
    });
    let download =
        CalendarsDownload { account, email: "ada@example.org".into(), complete: true, calendars: calendars.collect(), refused: Vec::new() };
    remote::apply_calendars(&mut s, &download).unwrap();
    (s, account)
}

fn named(s: &Session, name: &str) -> Id {
    s.mailbox.calendars.iter().find(|c| c.name == name).unwrap().id
}

fn offered(said: &Value) -> Vec<Id> {
    said["calendars"].as_array().unwrap().iter().filter_map(|c| c["id"].as_u64()).collect()
}

#[test]
fn one_appointment_is_told_whole_with_its_day_and_what_is_on_then() {
    let mut s = session();
    run(&mut s, "calendar.new", json!({"title": "Choir", "start": "2026-10-15T18:00", "end": "2026-10-15T19:00"}));
    run(&mut s, "calendar.new", json!({"title": "Lunch", "start": "2026-10-15T12:00", "end": "2026-10-15T13:00"}));
    let before = s.mailbox.events.len();
    let text = file(&[&event(
        "t-1",
        "Dinner at The Copper Kettle",
        &format!("{EVENING}\r\nLOCATION:1 High Street\\, Exampleton\r\nDESCRIPTION:Table for two\r\nURL:https://kettle.example/b/1"),
    )]);
    let said = read(&mut s, &text);
    assert_eq!(s.mailbox.events.len(), before, "reading adds nothing");
    assert_eq!((said["events"].as_u64(), said["tasks"].as_u64(), said["new"].as_u64()), (Some(1), Some(0), Some(1)), "{said}");
    let item = &said["items"][0];
    assert_eq!((item["start"].as_str(), item["end"].as_str()), (Some("2026-10-15T18:30:00"), Some("2026-10-15T20:30:00")));
    assert_eq!((item["location"].as_str(), item["notes"].as_str()), (Some("1 High Street, Exampleton"), Some("Table for two")));
    assert_eq!((item["link"].as_str(), item["state"].as_str()), (Some("https://kettle.example/b/1"), Some("new")));
    let titles = |key: &str| said[key].as_array().unwrap().iter().map(|o| o["title"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(titles("conflicts"), ["Choir"]);
    assert_eq!(titles("day").len(), 2);
    // The calendar a new appointment goes to is the one chosen.
    assert_eq!(said["calendar"].as_u64(), Some(super::current_calendar(&s)), "{said}");
}

#[test]
fn whole_days_series_and_other_time_zones_are_told_in_the_calendars_own_time() {
    let mut s = session();
    let said = read(&mut s, &file(&[&event("d", "Fair", "DTSTART;VALUE=DATE:20261020\r\nDTEND;VALUE=DATE:20261023")]));
    let item = &said["items"][0];
    assert_eq!((item["start"].as_str(), item["end"].as_str(), item["allDay"].as_bool()), (Some("2026-10-20"), Some("2026-10-22"), Some(true)));
    assert_eq!((said["from"].as_str(), said["to"].as_str()), (Some("2026-10-20"), Some("2026-10-22")));

    let said = read(&mut s, &file(&[&event("r", "Club", &format!("{EVENING}\r\nRRULE:FREQ=WEEKLY;UNTIL=20261231T183000Z"))]));
    assert!(said["items"][0]["repeats"].as_str().is_some_and(|r| !r.is_empty()), "{said}");
    assert_eq!(said["to"].as_str(), Some("2026-12-31"), "{said}");

    let said =
        read(&mut s, &file(&[&event("z", "Call", "DTSTART;TZID=America/New_York:20261015T090000\r\nDTEND;TZID=America/New_York:20261015T100000")]));
    let item = &said["items"][0];
    assert_eq!(item["start"].as_str(), Some("2026-10-15T13:00:00"), "{said}");
    assert!(item["ownTime"].is_string(), "{said}");
}

#[test]
fn several_are_listed_by_day_and_only_what_is_new_is_added() {
    let mut s = session();
    let first = file(&[&event("a", "Assembly", EVENING)]);
    import(&mut s, &first, None).unwrap();
    // The same title at the same time, made by hand: here already too.
    run(&mut s, "calendar.new", json!({"title": "Quiz", "start": "2026-10-16T19:00", "end": "2026-10-16T21:00"}));
    let quiz = event("q", "Quiz", "DTSTART:20261016T190000Z\r\nDTEND:20261016T210000Z");
    let late = event("b", "Fair", "DTSTART:20270121T100000Z\r\nDTEND:20270121T110000Z");
    let todo = "BEGIN:VTODO\r\nUID:t\r\nSUMMARY:Pay the fee\r\nDUE;VALUE=DATE:20261101\r\nEND:VTODO\r\n";
    let text = file(&[&late, &quiz, &event("a", "Assembly", EVENING), todo]);
    let said = read(&mut s, &text);
    assert_eq!((said["events"].as_u64(), said["tasks"].as_u64()), (Some(3), Some(1)));
    assert_eq!((said["new"].as_u64(), said["changed"].as_u64(), said["already"].as_u64()), (Some(2), Some(0), Some(2)), "{said}");
    assert_eq!((said["from"].as_str(), said["to"].as_str()), (Some("2026-10-15"), Some("2027-01-21")));
    let items: Vec<(&str, &str)> =
        said["items"].as_array().unwrap().iter().map(|i| (i["title"].as_str().unwrap(), i["state"].as_str().unwrap())).collect();
    assert_eq!(items, [("Assembly", "already"), ("Quiz", "already"), ("Fair", "new"), ("Pay the fee", "new")]);

    let events = s.mailbox.events.len();
    let done = import(&mut s, &text, None).unwrap();
    assert_eq!((done["events"].as_u64(), done["tasks"].as_u64(), done["known"].as_u64()), (Some(1), Some(1), Some(2)), "{done}");
    assert_eq!(s.mailbox.events.len(), events + 1);
    // And all of it is here now.
    let said = read(&mut s, &text);
    assert_eq!((said["new"].as_u64(), said["already"].as_u64()), (Some(0), Some(4)), "{said}");
    assert!(offered(&said).is_empty() && said["calendar"].is_null(), "{said}");
}

#[test]
fn one_that_is_here_with_other_details_is_replaced_and_says_where_it_is() {
    let mut s = session();
    import(&mut s, &file(&[&event("m", "Haircut", EVENING)]), None).unwrap();
    let moved = file(&[&event("m", "Haircut", "DTSTART:20261016T090000Z\r\nDTEND:20261016T093000Z")]);
    let said = read(&mut s, &moved);
    assert_eq!((said["new"].as_u64(), said["changed"].as_u64()), (Some(0), Some(1)), "{said}");
    assert_eq!(said["items"][0]["there"]["start"].as_str(), Some("2026-10-15T18:30:00"), "{said}");
    // Its own old copy is not something else on at the same time.
    let nearly = file(&[&event("m", "Haircut", "DTSTART:20261015T190000Z\r\nDTEND:20261015T193000Z")]);
    assert_eq!(read(&mut s, &nearly)["conflicts"], json!([]));
    import(&mut s, &moved, None).unwrap();
    let cuts = titled(&s, "Haircut");
    assert!(matches!(cuts.as_slice(), [one] if one.start.iso() == "2026-10-16T09:00:00"), "{cuts:?}");
}

#[test]
fn a_chosen_calendar_on_this_computer_takes_what_is_new() {
    let mut s = session();
    let club = local_calendar(&mut s, "Club");
    let text = file(&[&event("a", "Assembly", EVENING)]);
    assert!(offered(&read(&mut s, &text)).contains(&club));
    import(&mut s, &text, Some(club)).unwrap();
    assert_eq!(titled(&s, "Assembly").first().map(|e| e.calendar), Some(club));
    assert!(s.mailbox.event_changes.is_empty());
    assert!(import(&mut s, &text, Some(999_999)).is_err(), "no such calendar");
}

/// Into a server's calendar as a new appointment made there goes, and nobody is written to,
/// whoever the file names.
#[test]
fn a_chosen_calendar_a_server_keeps_is_told_and_nobody_is_invited() {
    let (mut s, account) = with_server(&[("Calendar", true), ("Holidays", false)]);
    let (main, holidays) = (named(&s, "Calendar"), named(&s, "Holidays"));
    let people = format!(
        "{EVENING}\r\nORGANIZER;CN=Bo Marsh:mailto:bo@example.org\r\nATTENDEE;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:cy@example.org\r\n\
         ATTENDEE:mailto:ada@example.org\r\nCATEGORIES:Invented"
    );
    let text = file(&[&event("a", "Assembly", &people)]);
    let said = read(&mut s, &text);
    assert!(offered(&said).contains(&main) && !offered(&said).contains(&holidays), "{said}");
    import(&mut s, &text, Some(main)).unwrap();
    let made = titled(&s, "Assembly");
    let [made] = made.as_slice() else { panic!("{made:?}") };
    assert_eq!((made.calendar, made.origin.account), (main, account));
    assert!(made.attendees.is_empty() && made.organizer.is_none() && made.online.is_none() && made.categories.is_empty(), "{made:?}");
    let [change] = s.mailbox.event_changes.as_slice() else { panic!("{:?}", s.mailbox.event_changes) };
    assert_eq!((change.account, change.kind, change.event), (account, EventChangeKind::Create, made.id));
    assert!(s.mailbox.messages.values().all(|m| m.subject != "Assembly"), "nothing is written to anyone");
    // Once more: it is there, though the server's copy has no organizer.
    assert_eq!(read(&mut s, &text)["already"].as_u64(), Some(1));

    // One the account may only read takes nothing, and nothing is left half done.
    let (events, changes) = (s.mailbox.events.len(), s.mailbox.event_changes.len());
    let other = file(&[&event("b", "Fair", EVENING), &event("c", "Quiz", EVENING)]);
    assert!(import(&mut s, &other, Some(holidays)).is_err());
    assert_eq!((s.mailbox.events.len(), s.mailbox.event_changes.len()), (events, changes));
}

/// Without a calendar named, a file goes on this computer, as before.
#[test]
fn without_a_calendar_named_nothing_goes_to_a_server() {
    let (mut s, _) = with_server(&[("Calendar", true)]);
    let text = file(&[&event("a", "Assembly", EVENING)]);
    import(&mut s, &text, None).unwrap();
    let made = titled(&s, "Assembly");
    assert!(matches!(made.as_slice(), [one] if one.origin.is_local() && s.mailbox.calendar(one.calendar).is_some_and(|c| c.origin.is_local())));
    assert!(s.mailbox.event_changes.is_empty());
}

#[test]
fn a_link_to_join_by_is_kept_in_the_notes_and_what_was_called_off_goes_to_no_server() {
    let (mut s, _) = with_server(&[("Calendar", true)]);
    let main = named(&s, "Calendar");
    let join = "https://teams.microsoft.com/l/meetup-join/example";
    let text = file(&[&event("a", "Assembly", &format!("{EVENING}\r\nX-MICROSOFT-SKYPETEAMSMEETINGURL:{join}"))]);
    import(&mut s, &text, Some(main)).unwrap();
    let made = titled(&s, "Assembly").remove(0);
    assert!(made.online.is_none(), "{made:?}");
    let off = file(&[&event("b", "Fair", &format!("{EVENING}\r\nSTATUS:CANCELLED"))]);
    assert!(!offered(&read(&mut s, &off)).contains(&main));
    assert!(import(&mut s, &off, Some(main)).is_err());
}

/// A calendar server's calendar takes single appointments, once the owner sends changes there.
#[test]
fn a_calendar_servers_calendar_is_offered_by_the_rules_of_a_new_appointment() {
    let mut s = session();
    s.switch_dav(None);
    let incoming = json!({"host": "imap.example.org"});
    let account = run(&mut s, "account.add", json!({"email": "ada@example.org", "name": "Ada", "incoming": incoming}))["id"].as_u64().unwrap();
    run(&mut s, "account.davSet", json!({"id": account, "calendarHomes": ["https://dav.example.org/cal/ada/"]}));
    apply(&mut s, account, Some(listing()), vec![]);
    let work = named(&s, "Work");
    let single = file(&[&event("a", "Assembly", EVENING)]);
    let series = file(&[&event("r", "Club", &format!("{EVENING}\r\nRRULE:FREQ=WEEKLY;COUNT=4"))]);
    let takes = |s: &mut Session, text: &str| offered(&read(s, text)).contains(&work);
    crate::cmd::dav_account::answer_sending(&mut s, account, Some(false), None).unwrap();
    assert!(!takes(&mut s, &single));
    assert!(import(&mut s, &single, Some(work)).is_err());
    crate::cmd::dav_account::answer_sending(&mut s, account, Some(true), None).unwrap();
    assert!(takes(&mut s, &single) && !takes(&mut s, &series));
    assert!(import(&mut s, &series, Some(work)).is_err());
    import(&mut s, &single, Some(work)).unwrap();
    assert_eq!(s.mailbox.event_changes.iter().filter(|c| c.kind == EventChangeKind::Create && c.account == account).count(), 1);
}

#[test]
fn a_hostile_file_is_cut_to_size() {
    let mut s = session();
    let long = "x".repeat(300_000);
    let said =
        read(&mut s, &file(&[&event("a", &long, &format!("{EVENING}\r\nDESCRIPTION:{long}\r\nLOCATION:{long}\r\nURL:https://a.example/{long}"))]));
    let item = &said["items"][0];
    let chars = |key: &str| item[key].as_str().unwrap().chars().count();
    assert!(chars("title") <= 501 && chars("location") <= 501 && chars("notes") <= 4_001, "{} {}", chars("title"), chars("notes"));
    assert!(item["link"].is_null());

    let many: String = (0..3_000).map(|n| event(&format!("u{n}"), &format!("E{n}"), EVENING)).collect();
    let said = read(&mut s, &file(&[&many]));
    assert_eq!((said["events"].as_u64(), said["items"].as_array().unwrap().len()), (Some(3_000), 2_000));

    let backwards = file(&[&event("b", "", "DTSTART:99991231T235959Z\r\nDTEND:00010101T000000Z")]);
    for text in ["", "BEGIN:VCALENDAR", "\u{0}\u{1}\u{ffff}", "BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n", &backwards] {
        let _ = s.run("calendar.readFile", &json!({"name": "a.ics", "data": base64_encode(text.as_bytes())}));
    }
    let nothing = s.run("calendar.readFile", &json!({"name": "a.ics", "data": ""})).unwrap_err().to_string();
    assert_eq!(nothing, "a.ics has no events or tasks");
    let large = base64_encode(&vec![b' '; super::MAX_CALENDAR_FILE + 1]);
    assert!(s.run("calendar.readFile", &json!({"name": "a.ics", "data": large})).is_err());
    assert!(s.run("calendar.readFile", &json!({"path": "/nowhere/a.ics"})).is_err(), "it reads no file by its path");
}
