// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What a calendar file holds (`calendar.readFile`), and where `file.import` puts it.

use mailcraft_model::remote::{CalendarsDownload, EventChangeKind, RemoteCalendar};
use mailcraft_model::{Event, Id, Rights};
use mailcraft_time::Date;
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
    with_account(json!({"email": "ada@example.org", "kind": "microsoft", "provider": "microsoft", "tenant": "organizations"}), calendars)
}

/// The same with an Exchange server's account.
fn with_exchange(calendars: &[(&str, bool)]) -> (Session, Id) {
    with_account(json!({"email": "ada@example.org", "kind": "exchange", "ews": {"url": "https://mail.example.org/EWS/Exchange.asmx"}}), calendars)
}

fn with_account(account: Value, calendars: &[(&str, bool)]) -> (Session, Id) {
    let mut s = session();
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
/// What goes into a calendar a server keeps goes to that server: the owner says so, told which
/// appointments and which calendar. On this computer it is the agent's to do, as before.
#[test]
fn an_agent_asks_before_a_file_goes_into_a_servers_calendar() {
    use crate::agent::{Access, Class, Verdict, check, classify, describe};
    let (mut s, _) = with_server(&[("Team", true)]);
    let (team, here) = (named(&s, "Team"), local_calendar(&mut s, "Here"));
    let text = file(&[&event("d1", "Dinner", EVENING), &event("d2", "Breakfast", EVENING)]);
    let params = |calendar: Id| json!({"name": "a.ics", "data": base64_encode(text.as_bytes()), "calendar": calendar});
    assert_eq!(classify(&s, "file.import", &params(team)), Access::Owner(Class::Send));
    let said = describe(&s, "file.import", &params(team));
    assert!(["Dinner", "Breakfast", "Team", "ada@example.org"].iter().all(|word| said.contains(word)), "{said}");
    for calendar in [here, 0] {
        assert_eq!(classify(&s, "file.import", &params(calendar)), Access::Safe);
    }
    assert!(!matches!(check(&s, "file.import", &params(team), &[]), Verdict::Run));
    assert_eq!(check(&s, "file.import", &params(here), &[]), Verdict::Run);
}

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

/// With an account whose calendar server has the calendar "Work".
fn with_dav() -> (Session, Id) {
    let mut s = session();
    s.switch_dav(None);
    let incoming = json!({"host": "imap.example.org"});
    let account = run(&mut s, "account.add", json!({"email": "ada@example.org", "name": "Ada", "incoming": incoming}))["id"].as_u64().unwrap();
    run(&mut s, "account.davSet", json!({"id": account, "calendarHomes": ["https://dav.example.org/cal/ada/"]}));
    apply(&mut s, account, Some(listing()), vec![]);
    (s, account)
}

/// A calendar server's calendar takes single appointments, once the owner sends changes there.
#[test]
fn a_calendar_servers_calendar_is_offered_by_the_rules_of_a_new_appointment() {
    let (mut s, account) = with_dav();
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

/// How many of a file are new, here with other details, and here already.
fn counts(said: &Value) -> [Option<u64>; 3] {
    ["new", "changed", "already"].map(|key| said[key].as_u64())
}

/// One of the same title at the same time is the same series only when it is on the same days.
#[test]
fn a_series_by_another_rule_is_not_the_one_that_is_here() {
    let mut s = session();
    let club = |uid: &str, rule: &str| file(&[&event(uid, "Club", &format!("{EVENING}\r\nRRULE:{rule}"))]);
    import(&mut s, &club("a", "FREQ=WEEKLY"), None).unwrap();
    for other in ["FREQ=MONTHLY", "FREQ=WEEKLY;INTERVAL=2", "FREQ=WEEKLY;COUNT=5", "FREQ=WEEKLY;BYDAY=TH,FR"] {
        assert_eq!(counts(&read(&mut s, &club("b", other))), [Some(1), Some(0), Some(0)], "{other}");
    }
    // The same days, said in another way.
    for same in ["FREQ=WEEKLY", "FREQ=WEEKLY;BYDAY=TH", "FREQ=WEEKLY;INTERVAL=1;WKST=SU"] {
        assert_eq!(counts(&read(&mut s, &club("b", same))), [Some(0), Some(0), Some(1)], "{same}");
    }
    import(&mut s, &club("b", "FREQ=MONTHLY"), None).unwrap();
    assert_eq!(titled(&s, "Club").len(), 2);
}

/// A series goes by the clock of its zone: at the same time in winter, another one in summer. One
/// that names no zone goes by the calendar's own.
#[test]
fn a_series_in_another_zone_has_other_details() {
    let mut s = session();
    let utc = "DTSTART:20261105T183000Z\r\nDTEND:20261105T203000Z\r\nRRULE:FREQ=WEEKLY";
    let london = "DTSTART;TZID=Europe/London:20261105T183000\r\nDTEND;TZID=Europe/London:20261105T203000\r\nRRULE:FREQ=WEEKLY";
    import(&mut s, &file(&[&event("a", "Club", utc)]), None).unwrap();
    let id = titled(&s, "Club")[0].id;
    for zone in ["UTC", ""] {
        s.mailbox.event_mut(id).unwrap().start_zone = zone.into();
        assert_eq!(counts(&read(&mut s, &file(&[&event("a", "Club", utc)]))), [Some(0), Some(0), Some(1)], "{zone:?}");
        assert_eq!(counts(&read(&mut s, &file(&[&event("a", "Club", london)]))), [Some(0), Some(1), Some(0)], "{zone:?}");
        assert_eq!(counts(&read(&mut s, &file(&[&event("b", "Club", london)]))), [Some(1), Some(0), Some(0)], "{zone:?}");
    }
    // One time is one time, whichever clock it was written by.
    let once = |text: &str| file(&[&event("c", "Quiz", text.trim_end_matches("\r\nRRULE:FREQ=WEEKLY"))]);
    import(&mut s, &once(utc), None).unwrap();
    assert_eq!(counts(&read(&mut s, &once(london))), [Some(0), Some(0), Some(1)]);
}

#[test]
fn a_series_that_ends_after_a_number_of_times_spans_the_days_to_its_last() {
    let mut s = session();
    let mut to = |lines: &str| read(&mut s, &file(&[&event("a", "Club", lines)]))["to"].as_str().map(str::to_string);
    assert_eq!(to(&format!("{EVENING}\r\nRRULE:FREQ=WEEKLY;COUNT=4")).as_deref(), Some("2026-11-05"));
    // The last one is skipped, and one ends the day after it starts.
    assert_eq!(to(&format!("{EVENING}\r\nRRULE:FREQ=WEEKLY;COUNT=4\r\nEXDATE:20261105T183000Z")).as_deref(), Some("2026-10-29"));
    assert_eq!(to("DTSTART:20261015T230000Z\r\nDTEND:20261016T010000Z\r\nRRULE:FREQ=DAILY;COUNT=3").as_deref(), Some("2026-10-18"));
    assert_eq!(to("DTSTART;VALUE=DATE:20261015\r\nDTEND;VALUE=DATE:20261017\r\nRRULE:FREQ=MONTHLY;COUNT=3").as_deref(), Some("2026-12-16"));
    // In a zone where it is the day before.
    let evening = "DTSTART;TZID=America/New_York:20261015T220000\r\nDTEND;TZID=America/New_York:20261015T223000";
    assert_eq!(to(&format!("{evening}\r\nRRULE:FREQ=WEEKLY;BYDAY=TH;COUNT=2")).as_deref(), Some("2026-10-23"));
    // Of sixty the last fifty-one are skipped, and the last fifty-one of the days that a month can lack.
    let skipped = |from: &str, on: fn(&Date) -> bool| {
        let from = Date::parse_iso(from).unwrap();
        let days = (0..5_000).map(|n| from.add_days(n)).filter(on).take(51);
        days.map(|day| format!("\r\nEXDATE:{}T100000Z", day.iso().replace('-', ""))).collect::<String>()
    };
    let daily = format!("DTSTART:20260101T100000Z\r\nRRULE:FREQ=DAILY;COUNT=60{}", skipped("2026-01-10", |_| true));
    assert_eq!(to(&daily).as_deref(), Some("2026-01-09"));
    let short = format!("DTSTART:20260131T100000Z\r\nRRULE:FREQ=MONTHLY;COUNT=60{}", skipped("2027-04-01", |day| day.day == 31));
    assert_eq!(to(&short).as_deref(), Some("2027-03-31"));
    // Many that never end in earnest: no day is named that isn't known to be the last.
    let endless: String =
        (0..500).map(|n| event(&format!("e{n}"), "Club", "DTSTART:20261030T100000Z\r\nRRULE:FREQ=MONTHLY;BYDAY=5FR;COUNT=4000000000")).collect();
    let said = read(&mut s, &file(&[&endless]));
    assert_eq!((said["from"].as_str(), said["to"].is_null()), (Some("2026-10-30"), true));
    // And very many that are reckoned.
    let many: String = (0..5_000).map(|n| event(&format!("m{n}"), "Club", &format!("{EVENING}\r\nRRULE:FREQ=WEEKLY;COUNT=4000"))).collect();
    assert_eq!(read(&mut s, &file(&[&many]))["to"].as_str(), Some("2103-06-07"));
}

/// What is here is decided before anything of the file is brought in.
#[test]
fn what_the_file_changes_does_not_change_what_was_here() {
    let mut s = session();
    import(&mut s, &file(&[&event("a", "Assembly", EVENING)]), None).unwrap();
    let text = file(&[&event("a", "Assembly", &format!("{EVENING}\r\nRRULE:FREQ=WEEKLY")), &event("b", "Assembly", EVENING)]);
    let said = read(&mut s, &text);
    assert_eq!(counts(&said), [Some(0), Some(1), Some(1)], "{said}");
    let done = import(&mut s, &text, None).unwrap();
    assert_eq!((done["known"].as_u64(), done["updated"].as_u64()), (Some(1), Some(1)), "{done}");
    assert_eq!(titled(&s, "Assembly").len(), 1);
}

/// Of two versions of one appointment the later one counts, in what is shown and in what is added,
/// wherever it goes.
#[test]
fn what_is_shown_of_two_versions_is_what_is_added() {
    let version = |title: &str| event("a", title, &format!("{EVENING}\r\nURL:https://a.example/{title}"));
    for (first, last, shown) in [("Changed", "Original", [Some(1), Some(0), Some(1)]), ("Original", "Changed", [Some(1), Some(1), Some(0)])] {
        for server in [false, true] {
            let (mut s, _) = with_server(&[("Calendar", true)]);
            import(&mut s, &file(&[&version("Original")]), None).unwrap();
            let into = if server { named(&s, "Calendar") } else { local_calendar(&mut s, "Plans") };
            let text = file(&[&version(first), &version(last), &event("b", "Quiz", EVENING)]);
            let said = read(&mut s, &text);
            assert_eq!((counts(&said), said["events"].as_u64(), said["items"].as_array().unwrap().len()), (shown, Some(2), 2), "{said}");
            let item = said["items"].as_array().unwrap().iter().find(|item| item["title"] == last).unwrap();
            assert_eq!(item["link"].as_str(), Some(format!("https://a.example/{last}").as_str()));
            let done = import(&mut s, &text, Some(into)).unwrap();
            assert_eq!([&done["updated"], &done["known"]].map(Value::as_u64), [shown[1], shown[2]], "{done}");
            assert_eq!(s.mailbox.events.len(), 2, "{first}, {last}, on a server: {server}");
            assert_eq!((titled(&s, last).len(), titled(&s, "Quiz")[0].calendar), (1, into));
        }
    }
    // The two versions alone are one appointment, shown whole.
    let said = read(&mut session(), &file(&[&version("Original"), &event("a", "Changed", &format!("{EVENING}\r\nDESCRIPTION:Notes"))]));
    assert_eq!((said["events"].as_u64(), said["items"][0]["notes"].as_str()), (Some(1), Some("Notes")), "{said}");
}

/// Reduced to the later version beforehand, a file leaves in a calendar on this computer what it
/// leaves when each version replaces the one before it.
#[test]
fn two_versions_come_to_the_same_on_this_computer() {
    let by = |who: &str, title: &str| event("a", title, &format!("{EVENING}{who}"));
    let bo = "\r\nORGANIZER:mailto:bo@example.org";
    let day = |id: &str, title: &str| event("s", title, &format!("RECURRENCE-ID{id}\r\n{EVENING}"));
    let (berlin, floating) = (day(";TZID=Europe/Berlin:20261022T183000", "Early"), day(":20261022T183000", "Late"));
    for items in [
        vec![by("", "One"), event("b", "Quiz", EVENING), by("", "Two"), by("", "Three")],
        vec![by(bo, "One"), by("", "Other"), by(bo, "Two"), by("", "Another")],
        vec![by("", "Here"), by("", "Moved")],
        vec![berlin.clone(), floating.clone()],
        vec![floating, berlin],
    ] {
        let text = file(&items.iter().map(String::as_str).collect::<Vec<_>>());
        let [plain, reduced] = [json!({}), json!({"skipKnown": true})].map(|mut params| {
            let mut s = session();
            import(&mut s, &file(&[&by("", "Here")]), None).unwrap();
            (params["name"], params["data"]) = (json!("a.ics"), json!(base64_encode(text.as_bytes())));
            run(&mut s, "file.import", params);
            s.mailbox.events
        });
        assert_eq!(plain, reduced, "{text}");
    }
}

/// Two versions of one appointment in a file, into a server's calendar: the later one goes there,
/// once, with or without somebody who organizes it.
#[test]
fn two_versions_in_a_file_are_one_appointment_on_a_server() {
    for organizer in ["", "\r\nORGANIZER:mailto:bo@example.org"] {
        let version = |title: &str| event("a", title, &format!("{EVENING}{organizer}"));
        let text = file(&[&version("Assembly"), &version("Assembly, moved"), &event("b", "Quiz", EVENING)]);
        let (mut s, account) = with_server(&[("Calendar", true)]);
        let main = named(&s, "Calendar");
        import(&mut s, &text, Some(main)).unwrap();
        let mut all: Vec<(String, Id, Id)> = s.mailbox.events.values().map(|e| (e.title.clone(), e.calendar, e.origin.account)).collect();
        all.sort();
        assert_eq!(all, [("Assembly, moved".to_string(), main, account), ("Quiz".to_string(), main, account)], "{organizer:?}");
        let changes = &s.mailbox.event_changes;
        assert!(changes.len() == 2 && changes.iter().all(|c| c.kind == EventChangeKind::Create && s.mailbox.event(c.event).is_some()), "{changes:?}");

        // And on this computer.
        let mut s = session();
        let done = import(&mut s, &text, None).unwrap();
        assert_eq!((done["events"].as_u64(), done["updated"].as_u64()), (Some(2), Some(0)), "{done}");
        assert_eq!((s.mailbox.events.len(), titled(&s, "Assembly, moved").len()), (2, 1));
    }
}

/// A changed day of a series has the series' UID, and is an appointment of its own.
#[test]
fn a_changed_day_goes_to_a_server_beside_its_series() {
    let series = |title: &str| event("a", title, &format!("{EVENING}\r\nORGANIZER:mailto:bo@example.org\r\nRRULE:FREQ=WEEKLY;COUNT=4"));
    let day = event("a", "Club, late", "RECURRENCE-ID:20261022T183000Z\r\nDTSTART:20261022T200000Z\r\nDTEND:20261022T210000Z");
    for text in [file(&[&series("Club"), &day]), file(&[&series("Old club"), &series("Club"), &day])] {
        for server in [true, false] {
            let (mut s, _) = with_server(&[("Calendar", true)]);
            let into = if server { named(&s, "Calendar") } else { local_calendar(&mut s, "Plans") };
            import(&mut s, &text, Some(into)).unwrap();
            assert!(s.mailbox.events.values().all(|e| e.calendar == into));
            assert_eq!((s.mailbox.events.len(), s.mailbox.event_changes.len()), (2, if server { 2 } else { 0 }), "{:?}", s.mailbox.events);
            assert_eq!(titled(&s, "Club, late").len(), 1);
            // The series doesn't have that day as well.
            let club = titled(&s, "Club");
            assert_eq!(club[0].exceptions, [mailcraft_time::Date::parse_iso("2026-10-22").unwrap()], "on a server: {server}");
        }
    }
}

/// A series that is skipped on its last days ends on the last that happens, and on the last day of that.
#[test]
fn a_series_that_ends_by_a_day_spans_the_days_to_its_last() {
    let mut s = session();
    let mut to = |lines: &str| read(&mut s, &file(&[&event("a", "Club", lines)]))["to"].as_str().map(str::to_string);
    let two_days = "DTSTART;VALUE=DATE:20261015\r\nDTEND;VALUE=DATE:20261017\r\nRRULE:FREQ=WEEKLY;UNTIL=20261105";
    assert_eq!(to(two_days).as_deref(), Some("2026-11-06"));
    assert_eq!(to(&format!("{EVENING}\r\nRRULE:FREQ=WEEKLY;UNTIL=20261110")).as_deref(), Some("2026-11-05"));
    assert_eq!(to(&format!("{EVENING}\r\nRRULE:FREQ=WEEKLY;UNTIL=20261110\r\nEXDATE:20261105T183000Z")).as_deref(), Some("2026-10-29"));
    assert_eq!(to("DTSTART:20261015T230000Z\r\nDTEND:20261016T010000Z\r\nRRULE:FREQ=DAILY;UNTIL=20261020").as_deref(), Some("2026-10-21"));
    // Months without the 31st, and a last day by the clock of another zone.
    assert_eq!(to("DTSTART:20260131T100000Z\r\nRRULE:FREQ=MONTHLY;UNTIL=20260730T000000Z").as_deref(), Some("2026-05-31"));
    let evening = "DTSTART;TZID=America/New_York:20261015T220000\r\nDTEND;TZID=America/New_York:20261015T223000";
    assert_eq!(to(&format!("{evening}\r\nRRULE:FREQ=WEEKLY;BYDAY=TH;UNTIL=20261028T000000Z")).as_deref(), Some("2026-10-23"));
}

/// No last day is told that wasn't reached.
#[test]
fn an_end_too_far_to_look_for_is_not_told() {
    let mut s = session();
    let said = read(&mut s, &file(&[&event("a", "Club", "DTSTART:20260131T100000Z\r\nRRULE:FREQ=MONTHLY;COUNT=30000")]));
    assert!(said["to"].is_null() && said["from"].as_str() == Some("2026-01-31"), "{said}");
}

/// A series without an end has no last day, whatever else the file holds.
#[test]
fn a_series_without_an_end_spans_no_days_to_a_last() {
    let mut s = session();
    let club = event("a", "Club", &format!("{EVENING}\r\nRRULE:FREQ=WEEKLY"));
    for items in [vec![club.as_str()], vec![club.as_str(), &event("b", "Fair", EVENING)]] {
        let said = read(&mut s, &file(&items));
        assert!(said["to"].is_null() && said["from"].as_str() == Some("2026-10-15"), "{said}");
    }
}

/// An appointment the owner made private here is the one of a file that doesn't say whether it is.
#[test]
fn what_the_owner_made_private_is_no_other_appointment() {
    let mut s = session();
    let text = |lines: &str| file(&[&event("a", "Fair", &format!("{EVENING}{lines}"))]);
    import(&mut s, &text(""), None).unwrap();
    let id = titled(&s, "Fair")[0].id;
    let state = |s: &mut Session, lines: &str| read(s, &text(lines))["items"][0]["state"].as_str().unwrap().to_string();
    assert_eq!(state(&mut s, "\r\nCLASS:PRIVATE"), "changed");
    s.mailbox.event_mut(id).unwrap().private = true;
    assert_eq!(state(&mut s, ""), "already");
    assert_eq!(state(&mut s, "\r\nCLASS:PRIVATE"), "already");
}

/// A series whose first day is taken out is told by the first day that it has, and by what is on then.
#[test]
fn a_series_is_told_by_the_first_day_it_happens_on() {
    let mut s = session();
    run(&mut s, "calendar.new", json!({"title": "Choir", "start": "2026-10-15T18:00", "end": "2026-10-15T19:00"}));
    run(&mut s, "calendar.new", json!({"title": "Supper", "start": "2026-10-22T18:00", "end": "2026-10-22T19:00"}));
    let club = event("a", "Club", &format!("{EVENING}\r\nRRULE:FREQ=WEEKLY;COUNT=4\r\nEXDATE:20261015T183000Z"));
    let said = read(&mut s, &file(&[&club]));
    assert_eq!((said["from"].as_str(), said["items"][0]["start"].as_str()), (Some("2026-10-22"), Some("2026-10-22T18:30:00")), "{said}");
    assert_eq!(said["conflicts"].as_array().unwrap().iter().map(|o| o["title"].as_str().unwrap()).collect::<Vec<_>>(), ["Supper"]);
    // And among others it has the place of that day.
    let said = read(&mut s, &file(&[&club, &event("b", "Fair", "DTSTART:20261018T100000Z\r\nDTEND:20261018T110000Z")]));
    let titles: Vec<&str> = said["items"].as_array().unwrap().iter().map(|item| item["title"].as_str().unwrap()).collect();
    assert_eq!((said["from"].as_str(), titles), (Some("2026-10-18"), vec!["Fair", "Club"]));
}

/// What a server would refuse once it is sent is refused before, and its calendar isn't offered.
#[test]
fn a_series_that_a_server_has_no_way_of_keeping_does_not_go_there() {
    let skipping = |days: i64| {
        let from = Date::parse_iso("2026-10-16").unwrap();
        let skipped: String = (0..days).map(|n| format!("\r\nEXDATE:{}T183000Z", from.add_days(n).iso().replace('-', ""))).collect();
        format!("{EVENING}\r\nRRULE:FREQ=DAILY{skipped}")
    };
    let weekly = format!("{EVENING}\r\nRRULE:FREQ=WEEKLY");
    let cases = [
        (weekly.clone(), true, true),
        // The 31st, passed over in the months that lack it; the fifth Thursday; and too far apart.
        ("DTSTART:20260131T100000Z\r\nRRULE:FREQ=MONTHLY".into(), false, false),
        ("DTSTART:20261029T100000Z\r\nRRULE:FREQ=MONTHLY;BYDAY=5TH".into(), false, false),
        (format!("{EVENING}\r\nRRULE:FREQ=DAILY;INTERVAL=1000"), false, false),
        // Each server has a most of its own, and says the years its own way.
        (format!("{EVENING}\r\nRRULE:FREQ=DAILY;COUNT=2000"), true, false),
        (format!("{EVENING}\r\nRRULE:FREQ=DAILY;COUNT=20000"), false, false),
        (format!("{EVENING}\r\nRRULE:FREQ=YEARLY;INTERVAL=2"), true, false),
        // By the clock of a zone that neither has a name for.
        ("DTSTART;TZID=\"UTC+05:30\":20261015T183000\r\nDTEND;TZID=\"UTC+05:30\":20261015T203000\r\nRRULE:FREQ=WEEKLY".into(), false, false),
        // As many days skipped as a server is told of, and one more.
        (skipping(200), true, true),
        (skipping(201), false, false),
    ];
    let main = &[("Calendar", true)][..];
    for (lines, microsoft, exchange) in cases {
        for ((mut s, _), kept) in [(with_server(main), microsoft), (with_exchange(main), exchange)] {
            let calendar = named(&s, "Calendar");
            // (It isn't the first of the series in the file.)
            let text = file(&[&event("a", "Quiz", &weekly), &event("b", "Club", &lines)]);
            let said = read(&mut s, &text);
            assert_eq!(offered(&said).contains(&calendar), kept, "{lines}: {said}");
            let done = import(&mut s, &text, Some(calendar));
            assert_eq!(done.is_ok(), kept, "{lines}: {done:?}");
            if let Err(why) = done {
                assert!(why.contains("it repeats in a way the server has no way of keeping"), "{why}");
                assert!(s.mailbox.events.is_empty() && s.mailbox.event_changes.is_empty(), "{lines}");
            }
        }
    }
}

/// An appointment that happens once is an instant: one in a zone that an Exchange server has no name
/// for goes there without the zone, which would have it refused.
#[test]
fn an_appointment_in_a_nameless_zone_goes_to_an_exchange_server_without_it() {
    let lines = "DTSTART;TZID=\"UTC+05:30\":20261015T183000\r\nDTEND;TZID=\"UTC+05:30\":20261015T203000";
    let paris = "DTSTART;TZID=Europe/Paris:20261015T183000\r\nDTEND;TZID=Europe/Paris:20261015T203000";
    let (mut s, _) = with_exchange(&[("Calendar", true)]);
    let calendar = named(&s, "Calendar");
    import(&mut s, &file(&[&event("a", "Call", lines), &event("b", "Lunch", paris)]), Some(calendar)).unwrap();
    let (call, lunch) = (titled(&s, "Call").remove(0), titled(&s, "Lunch").remove(0));
    assert_eq!((call.start_zone.as_str(), call.start.iso().as_str()), ("", "2026-10-15T13:00:00"));
    assert_eq!(lunch.start_zone, "Europe/Paris");
}

/// The days a series skips are told to its server one by one, and each needs its room.
#[test]
fn there_is_room_for_the_days_that_are_skipped_or_nothing_goes() {
    let from = Date::parse_iso("2026-10-16").unwrap();
    let skipped: String = (0..190).map(|n| format!("\r\nEXDATE:{}T183000Z", from.add_days(n).iso().replace('-', ""))).collect();
    let series = |many: usize| {
        file(&[&(0..many)
            .map(|n| event(&format!("c{n}"), &format!("Club {n}"), &format!("{EVENING}\r\nRRULE:FREQ=DAILY{skipped}")))
            .collect::<String>()])
    };
    for (many, fits) in [(20, true), (30, false)] {
        let (mut s, _) = with_server(&[("Calendar", true)]);
        let calendar = named(&s, "Calendar");
        let text = series(many);
        assert_eq!(offered(&read(&mut s, &text)).contains(&calendar), fits, "{many}");
        assert_eq!(import(&mut s, &text, Some(calendar)).is_ok(), fits, "{many}");
        assert_eq!(s.mailbox.events.len(), if fits { many } else { 0 });
    }
}

/// A series whose rule can't be read is here on its first day alone: no server gets that as an
/// appointment that happens once, wherever in the file it is.
#[test]
fn a_series_that_is_cut_to_its_first_day_goes_to_no_server() {
    let (mut dav, account) = with_dav();
    crate::cmd::dav_account::answer_sending(&mut dav, account, Some(true), None).unwrap();
    let main = &[("Calendar", true)][..];
    for (mut s, name) in [(with_server(main).0, "Calendar"), (with_exchange(main).0, "Calendar"), (dav, "Work")] {
        let calendar = named(&s, name);
        let once = event("a", "Quiz", EVENING);
        assert!(offered(&read(&mut s, &file(&[&once]))).contains(&calendar));
        let text = file(&[&once, &event("b", "Pills", &format!("{EVENING}\r\nRRULE:FREQ=DAILY;BYHOUR=9,15"))]);
        let said = read(&mut s, &text);
        assert!(!offered(&said).contains(&calendar), "{said}");
        let why = import(&mut s, &text, Some(calendar)).unwrap_err();
        assert!(why.contains("it repeats in a way the server has no way of keeping"), "{why}");
        assert!(s.mailbox.events.is_empty() && s.mailbox.event_changes.is_empty());
    }
}

/// What is shown as free takes no place among what is on at the same time.
#[test]
fn free_time_does_not_hide_what_is_on() {
    let mut s = session();
    for n in 0..20 {
        let free = json!({"title": format!("Free {n}"), "start": "2026-10-15T08:00", "end": "2026-10-15T20:00", "showAs": "free"});
        run(&mut s, "calendar.new", free);
    }
    run(&mut s, "calendar.new", json!({"title": "Choir", "start": "2026-10-15T18:00", "end": "2026-10-15T19:00"}));
    let said = read(&mut s, &file(&[&event("a", "Dinner", EVENING)]));
    assert_eq!(said["conflicts"].as_array().unwrap().iter().map(|o| o["title"].as_str().unwrap()).collect::<Vec<_>>(), ["Choir"]);
    assert_eq!(said["day"].as_array().unwrap().len(), 21);
}

/// Another availability or privacy is another detail, and once it is brought in it is the same. The
/// owner's own reminder and answer aren't the file's.
#[test]
fn availability_and_privacy_are_details() {
    let mut s = session();
    let state = |s: &mut Session, lines: &str| read(s, &file(&[&event("a", "Fair", lines)]))["items"][0]["state"].as_str().unwrap().to_string();
    let plain = format!("{EVENING}\r\nTRANSP:TRANSPARENT");
    import(&mut s, &file(&[&event("a", "Fair", &plain)]), None).unwrap();
    assert_eq!(state(&mut s, &plain), "already");
    let id = titled(&s, "Fair")[0].id;
    run(&mut s, "calendar.edit", json!({"id": id, "reminder": 45}));
    assert_eq!(state(&mut s, &plain), "already");
    for other in [format!("{EVENING}\r\nTRANSP:OPAQUE"), format!("{EVENING}\r\nTRANSP:OPAQUE\r\nCLASS:PRIVATE")] {
        assert_eq!(state(&mut s, &other), "changed", "{other}");
        import(&mut s, &file(&[&event("a", "Fair", &other)]), None).unwrap();
        assert_eq!(state(&mut s, &other), "already", "{other}");
    }

    // A meeting he answered here: it shows as his answer has it.
    run(&mut s, "account.add", json!({"email": "ada@example.org", "kind": "local"}));
    let people = "\r\nORGANIZER:mailto:bo@example.org\r\nATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:ada@example.org";
    let meeting = file(&[&event("m", "Review", &format!("{EVENING}{people}"))]);
    import(&mut s, &meeting, None).unwrap();
    let id = titled(&s, "Review")[0].id;
    let made = s.mailbox.event_mut(id).unwrap();
    made.show_as = mailcraft_model::ShowAs::Tentative;
    made.attendees[0].response = mailcraft_model::Response::Tentative;
    assert_eq!(read(&mut s, &meeting)["items"][0]["state"].as_str(), Some("already"));
}

/// A reminder, a category, its importance, somebody asked to it, a link to join by: what a newer file
/// says of them comes in. What it leaves out is the owner's own.
#[test]
fn what_else_a_newer_file_says_comes_in_too() {
    let mut s = session();
    let text = |lines: &str| file(&[&event("a", "Fair", &format!("{EVENING}{lines}"))]);
    let state = |s: &mut Session, text: &str| read(s, text)["items"][0]["state"].as_str().unwrap().to_string();
    import(&mut s, &text(""), None).unwrap();
    let asked = "\r\nATTENDEE:mailto:cy@example.org";
    let alarm = |minutes: u32| format!("\r\nBEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:x\r\nTRIGGER:-PT{minutes}M\r\nEND:VALARM");
    let more = [
        asked.to_string(),
        format!("{asked}\r\nATTENDEE;ROLE=OPT-PARTICIPANT:mailto:di@example.org"),
        format!("{asked}\r\nCATEGORIES:Club"),
        format!("{asked}\r\nPRIORITY:1"),
        format!("{asked}{}", alarm(20)),
        format!("{asked}{}", alarm(50)),
    ];
    for lines in &more {
        let newer = text(lines);
        assert_eq!(state(&mut s, &newer), "changed", "{lines}");
        let said = run(&mut s, "file.import", json!({"name": "f.ics", "data": crate::cmd::base64_encode(newer.as_bytes()), "skipKnown": true}));
        assert_eq!((said["updated"].as_u64(), titled(&s, "Fair").len()), (Some(1), 1), "{lines}");
        assert_eq!(state(&mut s, &newer), "already", "{lines}");
    }
    assert_eq!(titled(&s, "Fair")[0].reminder_minutes, Some(50));
    // What the owner made of it stays out of it, and so do the answers that came.
    let id = titled(&s, "Fair")[0].id;
    let here = s.mailbox.event_mut(id).unwrap();
    (here.importance, here.categories) = (mailcraft_model::Importance::High, vec!["Mine".into()]);
    here.attendees[0].response = mailcraft_model::Response::Accepted;
    assert_eq!(state(&mut s, &text(&more[5])), "already");
    assert_eq!(state(&mut s, &text("")), "changed", "nobody is asked any more");
}

/// What replaces an appointment on this computer tells no server, and takes no room there.
#[test]
fn what_is_replaced_here_needs_no_room_at_the_server() {
    let (mut s, _) = with_server(&[("Calendar", true)]);
    let calendar = named(&s, "Calendar");
    let skipped: String =
        (0..190).map(|n| format!("\r\nEXDATE:{}T183000Z", Date::parse_iso("2026-10-16").unwrap().add_days(n).iso().replace('-', ""))).collect();
    let all = |title: &str| {
        file(&[&(0..30)
            .map(|n| event(&format!("c{n}"), &format!("{title} {n}"), &format!("{EVENING}\r\nRRULE:FREQ=DAILY{skipped}")))
            .collect::<String>()])
    };
    import(&mut s, &all("Club"), None).unwrap();
    let whole = crate::cmd::base64_encode(all("Group").as_bytes());
    let said = s.run("file.import", &json!({"name": "f.ics", "data": whole, "calendar": calendar})).unwrap();
    assert_eq!(said["updated"].as_u64(), Some(30));
    assert!(s.mailbox.event_changes.is_empty() && titled(&s, "Club 1").is_empty());
}

/// The calendar that `calendar.readFile` names by 0 may be named so to `file.import`.
#[test]
fn a_calendar_that_is_not_there_yet_is_named_by_nought() {
    let mut s = session();
    let data = crate::cmd::base64_encode(file(&[&event("a", "Fair", EVENING)]).as_bytes());
    run(&mut s, "file.import", json!({"name": "f.ics", "data": data, "calendar": 0, "skipKnown": true}));
    assert!(titled(&s, "Fair")[0].origin.is_local());
    assert!(s.run("file.import", &json!({"name": "f.ics", "data": data, "calendar": "0"})).is_err());
}

/// The first day that isn't skipped, however far; and none when all of them are.
#[test]
fn a_series_is_never_told_by_a_day_it_skips() {
    let mut s = session();
    let years = "DTSTART;VALUE=DATE:20261015\r\nRRULE:FREQ=YEARLY;INTERVAL=2;COUNT=2\r\nEXDATE;VALUE=DATE:20261015";
    let said = read(&mut s, &file(&[&event("a", "Fair", years)]));
    assert_eq!(
        (said["from"].as_str(), said["to"].as_str(), said["items"][0]["start"].as_str()),
        (Some("2028-10-15"), Some("2028-10-15"), Some("2028-10-15"))
    );
    let said = read(&mut s, &file(&[&event("a", "Fair", &format!("{years},20281015"))]));
    assert_eq!((said["items"][0]["start"].as_str(), said["items"][0]["end"].as_str()), (Some(""), Some("")), "{said}");
    assert!(said["from"].is_null() && said["to"].is_null() && said["conflicts"] == json!([]) && said["day"] == json!([]), "{said}");
}

/// A series that ends before it starts never happens: nothing is told of when it is.
#[test]
fn a_series_that_ends_before_it_starts_is_told_by_no_day() {
    let mut s = session();
    let said = read(&mut s, &file(&[&event("a", "Fair", &format!("{EVENING}\r\nRRULE:FREQ=DAILY;UNTIL=20261014T000000Z"))]));
    assert_eq!((said["items"][0]["start"].as_str(), &said["conflicts"]), (Some(""), &json!([])), "{said}");
    assert!(said["from"].is_null() && said["day"] == json!([]), "{said}");
}

/// A series that skips every day it has goes to no server, which would be given its days first; not
/// either when another series is the one that is tried.
#[test]
fn a_series_with_no_day_left_goes_to_no_server() {
    let none = format!("{EVENING}\r\nRRULE:FREQ=DAILY;COUNT=2\r\nEXDATE:20261015T183000Z\r\nEXDATE:20261016T183000Z");
    let some = format!("{EVENING}\r\nRRULE:FREQ=DAILY;COUNT=2\r\nEXDATE:20261015T183000Z");
    for server in [with_server, with_exchange] {
        for (lines, goes) in [(&some, true), (&none, false)] {
            let (mut s, _) = server(&[("Calendar", true)]);
            let calendar = named(&s, "Calendar");
            let text = file(&[&event("a", "Club", &format!("{EVENING}\r\nRRULE:FREQ=DAILY;COUNT=2")), &event("b", "Fair", lines)]);
            assert_eq!(offered(&read(&mut s, &text)).contains(&calendar), goes, "{lines}");
            assert_eq!(import(&mut s, &text, Some(calendar)).is_ok(), goes, "{lines}");
            assert_eq!(s.mailbox.event_changes.is_empty(), !goes, "{lines}");
        }
    }
}

/// A series of the same title, time and rule under another UID is this one only when it skips the
/// same days.
#[test]
fn a_series_that_skips_other_days_is_another() {
    let mut s = session();
    let weekly = |uid: &str, skips: &str| file(&[&event(uid, "Club", &format!("{EVENING}\r\nRRULE:FREQ=WEEKLY{skips}"))]);
    import(&mut s, &weekly("a", "\r\nEXDATE:20261022T183000Z"), None).unwrap();
    assert_eq!(
        counts(&read(&mut s, &weekly("b", "\r\nEXDATE:20261022T183000Z"))),
        counts(&read(&mut s, &weekly("a", "\r\nEXDATE:20261022T183000Z")))
    );
    assert_eq!(read(&mut s, &weekly("b", "\r\nEXDATE:20261022T183000Z"))["items"][0]["state"], "already");
    assert_eq!(read(&mut s, &weekly("b", ""))["items"][0]["state"], "new");
    import(&mut s, &weekly("b", ""), None).unwrap();
    assert_eq!(titled(&s, "Club").len(), 2);
}

/// Into the calendar on this computer, named as 0, goes the later of two versions, without the day
/// that is changed: as into any other that is named.
#[test]
fn two_versions_go_by_nought_as_by_a_calendars_number() {
    let weekly = |title: &str| event("a", title, &format!("{EVENING}\r\nRRULE:FREQ=WEEKLY;COUNT=4"));
    let moved = event("a", "Moved", "RECURRENCE-ID:20261022T183000Z\r\nDTSTART:20261022T193000Z\r\nDTEND:20261022T203000Z");
    let data = base64_encode(file(&[&weekly("Club"), &moved, &weekly("Group")]).as_bytes());
    let mut s = session();
    let other = local_calendar(&mut s, "Other");
    for calendar in [0, other] {
        let mut s = session();
        local_calendar(&mut s, "Other");
        run(&mut s, "file.import", json!({"name": "a.ics", "data": data, "calendar": calendar}));
        assert_eq!(titled(&s, "Group")[0].exceptions, [Date::parse_iso("2026-10-22").unwrap()], "{calendar}");
    }
}

/// Past the last year there is, no end is made up.
#[test]
fn an_end_past_the_last_year_is_not_told() {
    let mut s = session();
    let said = read(&mut s, &file(&[&event("a", "Club", "DTSTART;VALUE=DATE:99991220\r\nRRULE:FREQ=DAILY;BYDAY=MO;COUNT=3")]));
    assert!(said["to"].is_null() && said["from"].as_str() == Some("9999-12-20"), "{said}");
}
