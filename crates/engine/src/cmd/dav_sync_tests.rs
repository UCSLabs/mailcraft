// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Calendars down from a calendar server (#209 D5): what is asked, what is taken in, and what is
//! never believed.

use mailcraft_model::{DavChange, DavDownload, DavListing, DavProblem, DavRead, DavReadState, Id, Rights};
use mailcraft_time::Date;
use serde_json::{Value, json};

use crate::Session;

pub(super) const COLLECTION: &str = "https://dav.example.org/cal/ada/work/";

fn session() -> (Session, Id) {
    let mut s = Session::empty();
    s.dav_enabled = true;
    s.clock.offset = Some(0);
    let id = s
        .run("account.add", &json!({"email": "ada@example.org", "incoming": {"host": "imap.example.org"}, "outgoing": {"host": "smtp.example.org"}}))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    s.run("account.davSet", &json!({"id": id, "calendarHomes": ["https://dav.example.org/cal/ada/"]})).unwrap();
    (s, id)
}

fn event(uid: &str, day: u32, title: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:{uid}\r\nDTSTART:202611{day:02}T100000Z\r\nDTEND:202611{day:02}T110000Z\r\nSUMMARY:{title}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
    )
}

pub(super) fn change(name: &str, etag: &str, raw: &str) -> DavChange {
    DavChange { href: format!("{COLLECTION}{name}"), etag: etag.into(), raw: Some(raw.into()), gone: false }
}

fn gone(name: &str) -> DavChange {
    DavChange { href: format!("{COLLECTION}{name}"), gone: true, ..Default::default() }
}

pub(super) fn listing() -> DavListing {
    DavListing {
        calendars: vec![mailcraft_model::DavCalendar { href: COLLECTION.into(), name: "Work".into(), read_only: false, ..Default::default() }],
        complete: true,
        capped: false,
        ..Default::default()
    }
}

/// A read: with `listed`, of a whole listing of the collection (what isn't among `changes` is
/// gone), else of changes alone.
pub(super) fn read(changes: Vec<DavChange>, listed: bool, complete: bool, token: &str) -> DavRead {
    let members = listed.then(|| changes.iter().filter(|c| !c.gone).map(|c| c.href.clone()).collect());
    DavRead {
        href: COLLECTION.into(),
        state: DavReadState::Read,
        complete,
        sync_token: token.into(),
        ctag: if complete { "ctag-1".into() } else { String::new() },
        changes,
        members,
    }
}

/// The settings a read of the account is made under now.
fn server_of(s: &Session, id: Id) -> String {
    let a = s.mailbox.account(id).unwrap();
    a.dav.as_ref().unwrap().identity(&a.email)
}

pub(super) fn apply(s: &mut Session, id: Id, listing: Option<DavListing>, reads: Vec<DavRead>) -> Value {
    let server = server_of(s, id);
    let generation = s.dav_generation.get(&id).copied().unwrap_or(0);
    let download =
        DavDownload { account: id, email: "ada@example.org".into(), server, generation, listing, collections: reads, ..Default::default() };
    s.run("sync.applyDav", &json!({"result": download})).unwrap()
}

fn titles(s: &Session) -> Vec<String> {
    let mut t: Vec<String> = s.mailbox.events.values().filter(|e| e.origin.account != 0).map(|e| e.title.clone()).collect();
    t.sort();
    t
}

#[test]
fn it_asks_what_the_settings_name_and_the_calendars_it_knows() {
    let mut s = Session::empty();
    s.dav_enabled = true;
    assert!(s.run("sync.davRequest", &json!({})).is_err(), "no account has a server");
    let (mut s, id) = session();
    let ask = s.run("sync.davRequest", &json!({})).unwrap();
    assert_eq!(ask["ask"]["account"], id);
    assert_eq!(ask["ask"]["username"], "ada@example.org", "the account's own name when none is set");
    assert_eq!(ask["ask"]["listHomes"], true, "nothing is known yet");
    assert_eq!(ask["ask"]["homes"], json!(["https://dav.example.org/cal/ada/"]));
    apply(&mut s, id, Some(listing()), vec![read(vec![change("a.ics", "\"1\"", &event("a", 2, "A"))], true, true, "")]);
    let ask = s.run("sync.davRequest", &json!({})).unwrap();
    assert_eq!(ask["ask"]["listHomes"], false, "listed a moment ago");
    // Without a token the read is told what is here, so that only what changed is fetched.
    assert_eq!(ask["ask"]["collections"][0]["known"], json!([{"href": format!("{COLLECTION}a.ics"), "etag": "\"1\""}]));
    assert_eq!(ask["ask"]["collections"][0]["ctag"], "ctag-1");
    apply(&mut s, id, None, vec![read(vec![], false, true, "tok-1")]);
    let ask = s.run("sync.davRequest", &json!({"relist": true})).unwrap();
    assert_eq!(ask["ask"]["listHomes"], true);
    assert_eq!(ask["ask"]["collections"][0]["syncToken"], "tok-1");
    assert_eq!(ask["ask"]["server"], server_of(&s, id), "the settings the read is made under");
}

#[test]
fn a_first_sync_makes_a_read_only_calendar_and_its_events_under_their_addresses() {
    let (mut s, id) = session();
    let said = apply(
        &mut s,
        id,
        Some(listing()),
        vec![read(vec![change("a.ics", "\"1\"", &event("a", 2, "A")), change("b.ics", "\"2\"", &event("b", 3, "B"))], true, true, "tok-1")],
    );
    assert_eq!((said["added"].clone(), said["calendars"].clone(), said["problem"].clone()), (json!(2), json!(1), json!("none")));
    let calendar = s.mailbox.calendars.iter().find(|c| c.origin.account == id).unwrap();
    assert_eq!((calendar.name.as_str(), calendar.rights, calendar.origin.id.as_str()), ("Work", Rights::Read, COLLECTION));
    assert_eq!(titles(&s), vec!["A", "B"]);
    let a = s.mailbox.events.values().find(|e| e.title == "A").unwrap();
    assert_eq!((a.origin.id.as_str(), a.origin.change_key.as_str(), a.calendar), (format!("{COLLECTION}a.ics").as_str(), "\"1\"", calendar.id));
    let state = &s.mailbox.account(id).unwrap().dav.as_ref().unwrap().collections[0];
    assert_eq!((state.sync_token.as_str(), state.ctag.as_str(), state.read_only), ("tok-1", "ctag-1", false));
    // Taking the same in again changes nothing.
    let again = apply(&mut s, id, None, vec![read(vec![change("a.ics", "\"1\"", &event("a", 2, "A"))], false, true, "tok-1")]);
    assert_eq!((again["added"].clone(), again["updated"].clone()), (json!(0), json!(0)));
    // The calendar is the server's: nothing here can change it yet.
    assert!(!s.mailbox.calendars.iter().any(|c| c.origin.account == id && c.rights.can_edit()));
}

#[test]
fn a_delta_changes_adds_and_removes_and_the_token_moves_with_it() {
    let (mut s, id) = session();
    apply(
        &mut s,
        id,
        Some(listing()),
        vec![read(vec![change("a.ics", "\"1\"", &event("a", 2, "A")), change("b.ics", "\"2\"", &event("b", 3, "B"))], true, true, "tok-1")],
    );
    let said = apply(
        &mut s,
        id,
        None,
        vec![read(
            vec![change("a.ics", "\"3\"", &event("a", 2, "A renamed")), change("c.ics", "\"4\"", &event("c", 4, "C")), gone("b.ics")],
            false,
            true,
            "tok-2",
        )],
    );
    assert_eq!((said["added"].clone(), said["updated"].clone(), said["removed"].clone()), (json!(1), json!(1), json!(1)));
    assert_eq!(titles(&s), vec!["A renamed", "C"]);
    assert_eq!(s.mailbox.account(id).unwrap().dav.as_ref().unwrap().collections[0].sync_token, "tok-2");
}

#[test]
fn a_deletion_is_believed_only_from_a_whole_listing_or_the_servers_own_word() {
    let (mut s, id) = session();
    apply(
        &mut s,
        id,
        Some(listing()),
        vec![read(vec![change("a.ics", "\"1\"", &event("a", 2, "A")), change("b.ics", "\"2\"", &event("b", 3, "B"))], true, true, "")],
    );
    // A read without a whole listing leaves what it didn't name alone, however it ended.
    for complete in [false, true] {
        apply(&mut s, id, None, vec![read(vec![change("a.ics", "\"1\"", &event("a", 2, "A"))], false, complete, "")]);
        assert_eq!(titles(&s), vec!["A", "B"]);
    }
    // A listing too long to be one is none.
    let mut long = read(vec![], true, false, "");
    long.members = Some((0..=mailcraft_model::dav_down::MAX_RESOURCES).map(|n| format!("{COLLECTION}{n}.ics")).collect());
    apply(&mut s, id, None, vec![long]);
    assert_eq!(titles(&s), vec!["A", "B"]);
    // A whole one removes what isn't in it (even when fetching what changed stopped short).
    let said = apply(&mut s, id, None, vec![read(vec![change("a.ics", "\"1\"", &event("a", 2, "A"))], true, false, "")]);
    assert_eq!(said["removed"], 1);
    assert_eq!(titles(&s), vec!["A"]);
    // And the server's own "gone" does.
    apply(&mut s, id, None, vec![read(vec![gone("a.ics")], false, true, "t")]);
    assert!(titles(&s).is_empty());
}

#[test]
fn a_series_with_changed_and_skipped_occurrences_is_shown_right() {
    let (mut s, id) = session();
    let ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n\
        BEGIN:VEVENT\r\nUID:s1\r\nDTSTART:20261102T100000Z\r\nDTEND:20261102T110000Z\r\nRRULE:FREQ=DAILY;COUNT=5\r\nEXDATE:20261104T100000Z\r\nSUMMARY:Standup\r\nEND:VEVENT\r\n\
        BEGIN:VEVENT\r\nUID:s1\r\nRECURRENCE-ID:20261103T100000Z\r\nDTSTART:20261103T150000Z\r\nDTEND:20261103T160000Z\r\nSUMMARY:Moved\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let said = apply(&mut s, id, Some(listing()), vec![read(vec![change("s.ics", "\"1\"", ics)], true, true, "")]);
    assert_eq!(said["added"], 2, "the series and its changed occurrence");
    let master = s.mailbox.events.values().find(|e| e.title == "Standup").unwrap();
    assert_eq!(master.origin.id, format!("{COLLECTION}s.ics"));
    let moved = s.mailbox.events.values().find(|e| e.title == "Moved").unwrap();
    assert_eq!(
        (moved.origin.id.as_str(), moved.origin.series.as_str()),
        (format!("{COLLECTION}s.ics#s1#20261103T100000Z").as_str(), format!("{COLLECTION}s.ics").as_str())
    );
    assert_eq!(moved.start.hour, 15);
    let days: Vec<u8> =
        master.occurrences(Date::new(2026, 11, 1).unwrap(), Date::new(2026, 11, 10).unwrap()).iter().map(|o| o.start.date.day).collect();
    assert_eq!(days, vec![2, 5, 6], "the skipped day and the changed one are not the series'");
    // The same resource again, and then the override gone: the key follows the document.
    let again = apply(&mut s, id, None, vec![read(vec![change("s.ics", "\"2\"", ics)], false, true, "t")]);
    assert_eq!((again["added"].clone(), again["updated"].clone()), (json!(0), json!(2)), "a new ETag is a new mark on both");
    let plain = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:s1\r\nDTSTART:20261102T100000Z\r\nDTEND:20261102T110000Z\r\nRRULE:FREQ=DAILY;COUNT=5\r\nSUMMARY:Standup\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let said = apply(&mut s, id, None, vec![read(vec![change("s.ics", "\"3\"", plain)], false, true, "t")]);
    assert_eq!(said["removed"], 1);
    assert_eq!(titles(&s), vec!["Standup"]);
}

#[test]
fn a_meeting_is_shown_with_its_people_and_the_owner_as_a_guest() {
    let (mut s, id) = session();
    let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:m\r\nDTSTART:20261102T100000Z\r\nDTEND:20261102T110000Z\r\nSUMMARY:Review\r\nORGANIZER:mailto:grace@example.org\r\nATTENDEE;PARTSTAT=ACCEPTED:mailto:ada@example.org\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    apply(&mut s, id, Some(listing()), vec![read(vec![change("m.ics", "\"1\"", ics)], true, true, "")]);
    let m = s.mailbox.events.values().find(|e| e.title == "Review").unwrap();
    assert!(m.origin.guest && m.is_meeting() && m.organizer.is_some());
}

#[test]
fn an_address_off_the_collection_or_the_origin_is_never_taken_in() {
    let (mut s, id) = session();
    let raw = event("x", 2, "Stolen");
    let bad = |href: &str| DavChange { href: href.into(), etag: "\"1\"".into(), raw: Some(raw.clone()), gone: false };
    let reads = vec![read(
        vec![
            bad("https://dav.example.org/cal/ada/other/x.ics"),
            bad("https://evil.example.net/cal/ada/work/x.ics"),
            bad("https://dav.example.org/cal/ada/work/../other/x.ics"),
            bad("https://dav.example.org/cal/ada/work/%2e%2e/other/x.ics"),
            bad("https://dav.example.org/cal/ada/work/"),
            bad("http://dav.example.org/cal/ada/work/x.ics"),
            bad("https://outlook.office365.com/cal/ada/work/x.ics"),
            change("ok.ics", "\"1\"", &event("ok", 2, "Fine")),
        ],
        false,
        true,
        "t",
    )];
    let said = apply(&mut s, id, Some(listing()), reads);
    assert_eq!(titles(&s), vec!["Fine"]);
    assert!(said["skipped"].as_u64().unwrap() >= 7);
    // A collection that isn't the account's, or is on a server the settings don't name, is not read.
    let mut elsewhere = read(vec![change("y.ics", "\"1\"", &event("y", 2, "Y"))], false, true, "t");
    elsewhere.href = "https://evil.example.net/cal/x/".into();
    apply(&mut s, id, None, vec![elsewhere]);
    assert_eq!(titles(&s), vec!["Fine"]);
    // Nor does a listing make a calendar of one.
    let mut l = listing();
    l.calendars.push(mailcraft_model::DavCalendar { href: "https://evil.example.net/cal/x/".into(), name: "Evil".into(), ..Default::default() });
    l.calendars.push(mailcraft_model::DavCalendar { href: "https://outlook.office365.com/cal/x/".into(), name: "MS".into(), ..Default::default() });
    apply(&mut s, id, Some(l), vec![]);
    assert!(s.mailbox.calendars.iter().all(|c| c.name != "Evil" && c.name != "MS"));
}

#[test]
fn a_calendar_the_server_stops_listing_goes_with_its_events_but_only_from_a_complete_listing() {
    let (mut s, id) = session();
    apply(&mut s, id, Some(listing()), vec![read(vec![change("a.ics", "\"1\"", &event("a", 2, "A"))], true, true, "")]);
    let mut empty = DavListing { complete: false, ..Default::default() };
    apply(&mut s, id, Some(empty.clone()), vec![]);
    assert_eq!(titles(&s), vec!["A"]);
    empty.complete = true;
    apply(&mut s, id, Some(empty), vec![]);
    assert!(titles(&s).is_empty() && !s.mailbox.calendars.iter().any(|c| c.origin.account == id));
    assert!(s.mailbox.account(id).unwrap().dav.as_ref().unwrap().collections.is_empty());
}

#[test]
fn a_calendar_of_the_mailbox_stays_where_new_events_go() {
    let (mut s, id) = session();
    let own = s.mailbox.calendars.len();
    apply(&mut s, id, Some(listing()), vec![]);
    assert_eq!(s.mailbox.calendars.len(), own + 1, "the mailbox's own calendar is not taken for the server's");
}

#[test]
fn putting_the_server_away_or_changing_it_takes_what_it_gave() {
    let (mut s, id) = session();
    apply(&mut s, id, Some(listing()), vec![read(vec![change("a.ics", "\"1\"", &event("a", 2, "A"))], true, true, "")]);
    let calendar = s.mailbox.calendars.iter().find(|c| c.origin.account == id).unwrap().id;
    let a = s.mailbox.events.values().find(|e| e.title == "A").unwrap().id;
    // Nothing goes up in this version, and that is what the owner is told, not that the server
    // refused them (its listing said the calendar may be written).
    let said = "The calendar \"Work\" is on a calendar server: this version reads it but can't send changes to it yet.";
    for (command, params) in [
        ("calendar.new", json!({"title": "Mine", "start": "2026-11-05T09:00", "calendar": calendar})),
        ("calendar.edit", json!({"id": a, "title": "Mine"})),
        ("calendar.delete", json!({"id": a})),
    ] {
        assert_eq!(s.run(command, &params).unwrap_err().to_string(), said, "{command}");
    }
    s.run("account.davSet", &json!({"id": id, "username": "grace"})).unwrap();
    assert!(!titles(&s).contains(&"A".to_string()));
    apply(&mut s, id, Some(listing()), vec![read(vec![change("a.ics", "\"1\"", &event("a", 2, "A"))], true, true, "")]);
    s.run("account.davOff", &json!({"id": id})).unwrap();
    assert!(titles(&s).is_empty());
}

#[test]
fn documents_are_kept_as_they_came_within_their_caps_and_go_with_their_event() {
    let dir = std::env::temp_dir().join(format!("mc-dav-raw-{}-{:?}", std::process::id(), std::thread::current().id()).replace(['(', ')'], ""));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("mailbox.mailcraft");
    let (mut s, id) = session();
    s.path = Some(file.clone());
    let a = format!("{COLLECTION}a.ics");
    let kept = event("a", 2, "A");
    let big = format!(
        "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:big\r\nDTSTART:20261103T100000Z\r\nDTEND:20261103T110000Z\r\nSUMMARY:Big\r\nDESCRIPTION:{}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
        "x".repeat(1_100_000)
    );
    apply(&mut s, id, Some(listing()), vec![read(vec![change("a.ics", "\"1\"", &kept), change("big.ics", "\"2\"", &big)], true, true, "")]);
    assert_eq!(crate::dav_raw::read(&file, id, &a).as_deref(), Some(kept.as_str()), "kept whole, as it came");
    assert!(!crate::dav_raw::has(&file, id, &format!("{COLLECTION}big.ics")), "over a megabyte: not kept");
    assert!(titles(&s).contains(&"Big".to_string()), "but shown, read-only, from its parsed fields");
    // A new version replaces it; a deletion takes it away.
    let newer = event("a", 2, "A again");
    apply(&mut s, id, None, vec![read(vec![change("a.ics", "\"3\"", &newer)], false, true, "t")]);
    assert_eq!(crate::dav_raw::read(&file, id, &a).as_deref(), Some(newer.as_str()));
    apply(&mut s, id, None, vec![read(vec![gone("a.ics")], false, true, "t")]);
    assert!(!crate::dav_raw::has(&file, id, &a));
    // Another server: all of it goes.
    apply(&mut s, id, None, vec![read(vec![change("a.ics", "\"4\"", &kept)], false, true, "t")]);
    s.run("account.davSet", &json!({"id": id, "username": "grace"})).unwrap();
    assert!(!crate::dav_raw::has(&file, id, &a));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_account_keeps_at_most_sixty_four_megabytes_and_lets_the_oldest_past_events_go_first() {
    let dir = std::env::temp_dir().join(format!("mc-dav-cap-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("mailbox.mailcraft");
    let doc = "y".repeat(1_000_000);
    let hrefs: Vec<String> = (0..70).map(|i| format!("{COLLECTION}{i}.ics")).collect();
    // Document i is of an event that ended at time i.
    let ends: std::collections::HashMap<String, i64> = hrefs.iter().enumerate().map(|(i, h)| (crate::dav_raw::name_of(h), i as i64)).collect();
    let asked = std::cell::Cell::new(0);
    let mut store = crate::dav_raw::Store::open(&file, 1);
    for href in &hrefs {
        assert!(store.keep(href, &doc, ends[&crate::dav_raw::name_of(href)], &|| {
            asked.set(asked.get() + 1);
            ends.clone()
        }));
    }
    assert!(asked.get() < 70, "the events are looked at when there is no room, not at every document");
    let kept: Vec<bool> = hrefs.iter().map(|h| crate::dav_raw::has(&file, 1, h)).collect();
    let count = kept.iter().filter(|k| **k).count();
    assert!(count as u64 * 1_000_000 <= crate::dav_raw::MAX_ACCOUNT_RAW && count >= 55, "{count}");
    assert!(!kept[0] && kept[69], "the oldest went, the newest stayed");
    // Another account's budget is its own, and a document over the cap is never kept.
    assert!(!crate::dav_raw::Store::open(&file, 2).keep("x", &"z".repeat(crate::dav_raw::MAX_RAW + 1), 0, &|| ends.clone()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn junk_and_a_wrong_account_are_refused_and_change_nothing() {
    let (mut s, id) = session();
    apply(&mut s, id, Some(listing()), vec![read(vec![change("a.ics", "\"1\"", &event("a", 2, "A"))], true, true, "")]);
    for junk in [
        json!({}),
        json!({"result": 5}),
        json!({"result": {"problem": "bogus"}}),
        json!({"result": {"account": 999}}),
        json!({"result": {"account": id, "email": "other@example.org"}}),
    ] {
        assert!(s.run("sync.applyDav", &junk).is_err(), "{junk}");
    }
    assert_eq!(titles(&s), vec!["A"]);
    for hostile in [
        "BEGIN:VCALENDAR",
        "\u{0}\u{1}",
        &"BEGIN:VEVENT\r\n".repeat(5_000),
        "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nDTSTART:99999999T999999\r\nEND:VEVENT\r\nEND:VCALENDAR",
    ] {
        let said = apply(&mut s, id, None, vec![read(vec![change("h.ics", "\"9\"", hostile)], false, true, "t")]);
        assert!(said["problem"] == "none", "{said}");
    }
    let mut bad = read(vec![], false, true, "t".repeat(5_000).as_str());
    bad.ctag = "c".repeat(5_000);
    apply(&mut s, id, None, vec![bad]);
    let state = &s.mailbox.account(id).unwrap().dav.as_ref().unwrap().collections[0];
    assert!(state.sync_token.is_empty() && state.ctag != "c".repeat(5_000));
}

#[test]
fn the_problem_and_the_wait_are_answered_and_the_wait_is_capped() {
    let (mut s, id) = session();
    let download = DavDownload {
        account: id,
        email: "ada@example.org".into(),
        server: server_of(&s, id),
        problem: DavProblem::Busy,
        wait: 99_999,
        ..Default::default()
    };
    let said = s.run("sync.applyDav", &json!({"result": download})).unwrap();
    assert_eq!((said["problem"].clone(), said["wait"].clone()), (json!("busy"), json!(600)));
}

fn graph_data(s: &mut Session, account: Id) -> (Id, Id) {
    use mailcraft_model::remote::{EventChange, EventChangeKind};
    use mailcraft_model::{Calendar, Event, Origin, Task};
    let calendar = s.mailbox.alloc_id();
    s.mailbox.calendars.push(Calendar {
        id: calendar,
        name: "Graph calendar".into(),
        origin: Origin { account, id: "AAMkGraphCalendar".into(), ..Default::default() },
        ..Default::default()
    });
    let event = s
        .mailbox
        .add_event(Event {
            title: "Graph meeting".into(),
            calendar,
            origin: Origin { account, id: "AAMkGraphEvent".into(), change_key: "ck".into(), ..Default::default() },
            ..Default::default()
        })
        .unwrap();
    s.mailbox.event_changes.push(EventChange {
        account,
        kind: EventChangeKind::Update,
        event,
        remote: "AAMkGraphEvent".into(),
        ..Default::default()
    });
    let task = s.mailbox.add_task(Task {
        title: "Graph task".into(),
        origin: Origin { account, id: "AAMkTask".into(), ..Default::default() },
        ..Default::default()
    });
    (event, task)
}

#[test]
fn putting_the_server_away_or_changing_it_leaves_what_microsoft_gave_the_account() {
    for how in ["off", "server"] {
        let (mut s, id) = session();
        apply(&mut s, id, Some(listing()), vec![read(vec![change("a.ics", "\"1\"", &event("a", 2, "A"))], true, true, "")]);
        let (graph_event, graph_task) = graph_data(&mut s, id);
        let calendars = s.mailbox.calendars.len();
        if how == "off" {
            s.run("account.davOff", &json!({"id": id})).unwrap();
        } else {
            s.run("account.davSet", &json!({"id": id, "username": "grace"})).unwrap();
        }
        assert!(!titles(&s).contains(&"A".to_string()), "{how}: the server's own goes");
        assert!(!s.mailbox.calendars.iter().any(|c| c.origin.id == COLLECTION), "{how}");
        assert_eq!(s.mailbox.calendars.len(), calendars - 1, "{how}: only its calendar");
        assert!(s.mailbox.calendars.iter().any(|c| c.origin.id == "AAMkGraphCalendar"), "{how}");
        assert!(s.mailbox.event(graph_event).is_some(), "{how}: Graph's event stays");
        assert!(s.mailbox.event_changes.iter().any(|c| c.event == graph_event), "{how}: and what waits to be sent for it");
        assert!(s.mailbox.tasks.contains_key(&graph_task), "{how}: and its to-dos");
    }
}

#[test]
fn each_account_with_a_server_has_its_turn() {
    let (mut s, first) = session();
    let second = s
        .run(
            "account.add",
            &json!({"email": "grace@example.org", "incoming": {"host": "imap2.example.org"}, "outgoing": {"host": "smtp2.example.org"}}),
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    s.run("account.davSet", &json!({"id": second, "calendarHomes": ["https://dav2.example.org/cal/grace/"]})).unwrap();
    let mut order: Vec<u64> = Vec::new();
    for _ in 0..4 {
        order.push(s.run("sync.davRequest", &json!({})).unwrap()["ask"]["account"].as_u64().unwrap());
    }
    assert_eq!(order[0], first);
    assert_eq!(order[1], second, "the one asked longest ago is next");
    assert_eq!(order[..2], order[2..]);
    // An account can still be named.
    assert_eq!(s.run("sync.davRequest", &json!({"account": second})).unwrap()["ask"]["account"], second);
    s.run("account.davOff", &json!({"id": first})).unwrap();
    assert_eq!(s.run("sync.davRequest", &json!({})).unwrap()["ask"]["account"], second);
}

#[test]
fn five_thousand_changes_look_at_the_documents_folder_once() {
    let dir = std::env::temp_dir().join(format!("mc-dav-many-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (mut s, id) = session();
    s.path = Some(dir.join("mailbox.mailcraft"));
    apply(&mut s, id, Some(listing()), vec![]);
    let changes: Vec<DavChange> =
        (0..5_000).map(|i| change(&format!("{i}.ics"), "\"1\"", &event(&format!("u{i}"), 2 + (i % 25) as u32, "E"))).collect();
    // (Work is counted, not timed: a disk's speed is not the code's.)
    let before = crate::dav_raw::LISTINGS.with(|n| n.get());
    let out = apply(&mut s, id, None, vec![read(changes, true, true, "t")]);
    assert_eq!(out["added"], 5_000);
    assert_eq!(crate::dav_raw::LISTINGS.with(|n| n.get()) - before, 1, "the folder is listed once for the read, not for each change");
    // (The writing is done on the documents' own thread: what is on disk is looked at once it is.)
    crate::dav_raw::settle();
    assert_eq!(std::fs::read_dir(crate::store::dav_dir(s.path.as_ref().unwrap()).join(id.to_string())).unwrap().count(), 5_000);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_oldest_events_of_this_run_go_first_when_the_documents_do_not_fit() {
    let dir = std::env::temp_dir().join(format!("mc-dav-evict-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("mailbox.mailcraft");
    let (mut s, id) = session();
    s.path = Some(file.clone());
    // 70 documents of almost a megabyte in one read: event i is in the year 2000 + i.
    let doc = |i: usize| {
        format!(
            "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:u{i}\r\nDTSTART:{y}0601T100000Z\r\nDTEND:{y}0601T110000Z\r\nSUMMARY:E{i}\r\nDESCRIPTION:{}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
            "x".repeat(990_000),
            y = 2000 + i
        )
    };
    let changes: Vec<DavChange> = (0..70).map(|i| change(&format!("{i}.ics"), "\"1\"", &doc(i))).collect();
    apply(&mut s, id, Some(listing()), vec![read(changes, true, true, "")]);
    let has = |i: usize| crate::dav_raw::has(&file, id, &format!("{COLLECTION}{i}.ics"));
    assert!(!has(0) && !has(1), "the oldest of what this read brought went");
    assert!(has(69) && has(68), "the newest stayed");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn removing_an_account_takes_its_kept_documents() {
    let dir = std::env::temp_dir().join(format!("mc-dav-remove-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("mailbox.mailcraft");
    let (mut s, id) = session();
    s.path = Some(file.clone());
    apply(&mut s, id, Some(listing()), vec![read(vec![change("a.ics", "\"1\"", &event("a", 2, "A"))], true, true, "")]);
    assert!(crate::dav_raw::has(&file, id, &format!("{COLLECTION}a.ics")));
    s.run(
        "account.add",
        &json!({"email": "grace@example.org", "incoming": {"host": "imap2.example.org"}, "outgoing": {"host": "smtp2.example.org"}}),
    )
    .unwrap();
    s.run("account.remove", &json!({"id": id})).unwrap();
    assert!(!crate::dav_raw::has(&file, id, &format!("{COLLECTION}a.ics")));
    crate::dav_raw::settle();
    assert!(!crate::store::dav_dir(&file).join(id.to_string()).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_mailbox_keeps_a_calendar_of_its_own_when_the_server_goes() {
    let (mut s, id) = session();
    apply(&mut s, id, Some(listing()), vec![]);
    // Only the server's calendar, and a copy of one on the web (which is nobody's to put events in).
    s.mailbox.calendars.retain(|c| c.origin.account == id);
    let copy = s.mailbox.alloc_id();
    s.mailbox.calendars.push(mailcraft_model::Calendar {
        id: copy,
        name: "Holidays".into(),
        subscription: Some(mailcraft_model::subscription::Subscription::default()),
        ..Default::default()
    });
    s.run("account.davOff", &json!({"id": id})).unwrap();
    assert!(
        s.mailbox.calendars.iter().any(|c| c.origin.is_local() && c.subscription.is_none()),
        "a calendar of the mailbox's own is left: {:?}",
        s.mailbox.calendars.iter().map(|c| &c.name).collect::<Vec<_>>()
    );
}

#[test]
fn what_is_here_without_an_etag_is_named_in_what_is_asked_so_that_it_is_not_fetched_again() {
    let (mut s, id) = session();
    apply(&mut s, id, Some(listing()), vec![read(vec![change("a.ics", "", &event("a", 2, "A"))], true, true, "")]);
    let ask = s.run("sync.davRequest", &json!({})).unwrap();
    assert_eq!(ask["ask"]["collections"][0]["known"], json!([{"href": format!("{COLLECTION}a.ics"), "etag": ""}]));
}

#[test]
fn accounts_named_to_skip_are_passed_over() {
    let (mut s, first) = session();
    let second = s
        .run(
            "account.add",
            &json!({"email": "grace@example.org", "incoming": {"host": "imap2.example.org"}, "outgoing": {"host": "smtp2.example.org"}}),
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    s.run("account.davSet", &json!({"id": second, "calendarHomes": ["https://dav2.example.org/cal/grace/"]})).unwrap();
    for _ in 0..3 {
        assert_eq!(s.run("sync.davRequest", &json!({"skip": [first]})).unwrap()["ask"]["account"], second);
    }
    assert!(s.run("sync.davRequest", &json!({"skip": [first, second]})).is_err());
}

#[test]
fn a_document_older_than_everything_held_makes_no_room_and_is_not_kept() {
    let dir = std::env::temp_dir().join(format!("mc-dav-newest-first-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("mailbox.mailcraft");
    let doc = "y".repeat(1_000_000);
    let hrefs: Vec<String> = (0..70).map(|i| format!("{COLLECTION}{i}.ics")).collect();
    // Newest first: document 0 is of the event that ends last.
    let ends: std::collections::HashMap<String, i64> =
        hrefs.iter().enumerate().map(|(i, h)| (crate::dav_raw::name_of(h), 1_000 - i as i64)).collect();
    let mut store = crate::dav_raw::Store::open(&file, 1);
    let kept: Vec<bool> = hrefs.iter().map(|h| store.keep(h, &doc, ends[&crate::dav_raw::name_of(h)], &|| ends.clone())).collect();
    assert!(kept[0] && kept[10], "the newest are kept");
    assert!(!kept[69] && !crate::dav_raw::has(&file, 1, &hrefs[69]), "the oldest has no room made by throwing out newer ones");
    assert!(crate::dav_raw::has(&file, 1, &hrefs[0]), "and nothing newer was thrown out for it");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Folders made read-only by a test, made writable again when it ends, whatever happens in it.
#[cfg(unix)]
struct Locked(Vec<std::path::PathBuf>);

#[cfg(unix)]
impl Locked {
    /// Makes `folder` one whose entries the computer won't let go of; false (and nothing locked)
    /// when this user can remove them anyway, as the superuser can.
    fn down(&mut self, folder: &std::path::Path) -> bool {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o555)).unwrap();
        self.0.push(folder.to_path_buf());
        let refused = std::fs::File::create(folder.join("probe")).is_err();
        if !refused {
            eprintln!("SKIPPED: permissions don't bind this user (the superuser), so nothing is refused");
        }
        refused
    }

    fn up(&mut self, folder: &std::path::Path) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[cfg(unix)]
impl Drop for Locked {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        for folder in &self.0 {
            let _ = std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o755));
        }
    }
}

/// A mailbox file in a folder of its own, removed with the guard.
#[cfg(unix)]
struct Scratch(std::path::PathBuf);

#[cfg(unix)]
impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("mc-dav-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Refusals are kept under the mailbox's resolved folder: the scratch is spelled that way.
        Scratch(std::fs::canonicalize(&dir).unwrap())
    }

    fn file(&self) -> std::path::PathBuf {
        self.0.join("mailbox.mailcraft")
    }
}

#[cfg(unix)]
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
fn with_documents(name: &str) -> (Scratch, Session, Id) {
    let scratch = Scratch::new(name);
    let (mut s, id) = session();
    s.path = Some(scratch.file());
    apply(&mut s, id, Some(listing()), vec![read(vec![change("a.ics", "\"1\"", &event("a", 2, "A"))], true, true, "")]);
    crate::dav_raw::settle();
    (scratch, s, id)
}

#[cfg(unix)]
fn remove_account(s: &mut Session, id: Id) {
    s.run(
        "account.add",
        &json!({"email": "grace@example.org", "incoming": {"host": "imap2.example.org"}, "outgoing": {"host": "smtp2.example.org"}}),
    )
    .unwrap();
    s.run("account.remove", &json!({"id": id})).unwrap();
    crate::dav_raw::settle();
}

#[cfg(unix)]
fn said_lines(s: &mut Session) -> Vec<String> {
    let said = s.take_refused_documents();
    said.named.into_iter().chain(said.more).map(|d| d.said).collect()
}

#[cfg(unix)]
fn leftovers(file: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(crate::store::dav_dir(file))
        .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect())
        .unwrap_or_default();
    names.sort();
    names
}

#[cfg(unix)]
#[test]
fn a_removal_the_computer_refuses_is_said_after_other_commands_and_tried_again_by_any_opener() {
    let (scratch, mut s, id) = with_documents("refused");
    let file = scratch.file();
    let kept = crate::store::dav_dir(&file).join(id.to_string());
    let mut locked = Locked(Vec::new());
    if !locked.down(&kept) {
        return;
    }
    remove_account(&mut s, id);
    let names = leftovers(&file);
    assert_eq!(names.len(), 1, "{names:?}");
    assert!(names[0].starts_with(&format!("{id}.gone-")), "the folder was put out of every account's way: {names:?}");
    let gone = crate::store::dav_dir(&file).join(&names[0]);
    locked.0.push(gone.clone());
    // Send/Receive of an Exchange or JMAP account runs commands, and the window writes its status
    // bar: nothing of that takes the refusal.
    s.run("account.list", &json!({})).unwrap();
    let said = said_lines(&mut s);
    assert!(said.iter().any(|l| l.contains(&gone.display().to_string())), "with where the documents are: {said:?}");
    assert!(said_lines(&mut s).is_empty(), "said once");
    locked.up(&gone);
    crate::cmd::file::after_opening(&mut s);
    crate::dav_raw::settle();
    assert!(leftovers(&file).is_empty(), "any opener, with nobody asked");
    assert!(said_lines(&mut s).is_empty());
}

#[cfg(unix)]
#[test]
fn a_folder_the_computer_will_not_even_rename_is_emptied_where_it_is_and_said() {
    let (scratch, mut s, id) = with_documents("renamed");
    let file = scratch.file();
    let root = crate::store::dav_dir(&file);
    let mut locked = Locked(Vec::new());
    if !locked.down(&root) {
        return;
    }
    let doc = root.join(id.to_string()).join(crate::dav_raw::name_of(&format!("{COLLECTION}a.ics")));
    remove_account(&mut s, id);
    assert_eq!(leftovers(&file), [id.to_string()]);
    assert!(!doc.exists(), "what could be removed where it is was, though the folder could not be moved");
    let said = said_lines(&mut s);
    assert!(said.iter().any(|l| l.contains(&root.join(id.to_string()).display().to_string())), "{said:?}");
    locked.up(&root);
    crate::cmd::file::after_opening(&mut s);
    crate::dav_raw::settle();
    assert_eq!(leftovers(&file), [id.to_string()], "said, not tried again by an opener: the folder of an account that may be set up again");
}

#[cfg(unix)]
#[test]
fn what_forget_could_not_let_go_of_goes_with_the_next_whole_reading_and_the_account_keeps_its_server() {
    let (scratch, mut s, id) = with_documents("forget");
    let file = scratch.file();
    let root = crate::store::dav_dir(&file);
    let doc = root.join(id.to_string()).join(crate::dav_raw::name_of(&format!("{COLLECTION}a.ics")));
    let mut locked = Locked(Vec::new());
    if !locked.down(&root) || !locked.down(&root.join(id.to_string())) {
        return;
    }
    s.run("sync.forgetRemote", &json!({"account": id})).unwrap();
    crate::dav_raw::settle();
    assert!(doc.exists(), "refused");
    assert!(said_lines(&mut s).iter().any(|l| l.contains(&root.join(id.to_string()).display().to_string())));
    locked.up(&root);
    locked.up(&root.join(id.to_string()));
    crate::cmd::file::after_opening(&mut s);
    crate::dav_raw::settle();
    assert!(doc.exists(), "the account keeps its server: its folder is not an orphan");
    apply(&mut s, id, Some(listing()), vec![read(vec![], true, true, "")]);
    crate::dav_raw::settle();
    assert!(!doc.exists(), "the documents no event names are let go of by the next whole reading");
}

#[cfg(unix)]
#[test]
fn a_folder_that_is_not_there_is_no_error() {
    let (scratch, mut s, id) = with_documents("missing");
    let file = scratch.file();
    std::fs::remove_dir_all(crate::store::dav_dir(&file).join(id.to_string())).unwrap();
    remove_account(&mut s, id);
    assert!(said_lines(&mut s).is_empty());
    crate::dav_raw::drop_all(&file, 99);
    crate::dav_raw::settle();
    assert!(said_lines(&mut s).is_empty());
    std::fs::remove_dir_all(crate::store::dav_dir(&file)).unwrap();
    crate::dav_raw::drop_all(&file, id);
    crate::dav_raw::retry_removals(&file);
    crate::dav_raw::settle();
    assert!(said_lines(&mut s).is_empty(), "nor is a mailbox that has no folder of documents");
}

/// A refusal recorded while the mailbox was opened by one spelling of its path is found by
/// another, and made good by a third (#3059 review): one key for the same place.
#[cfg(unix)]
#[test]
fn a_refusal_is_found_however_the_mailbox_path_is_spelled() {
    let scratch = Scratch::new("spelling");
    let file = scratch.file();
    std::fs::create_dir_all(scratch.0.join("sub")).unwrap();
    std::os::unix::fs::symlink(&scratch.0, scratch.0.join("linked")).unwrap();
    let dotted = scratch.0.join("sub").join("..").join("mailbox.mailcraft");
    let linked = scratch.0.join("linked").join("mailbox.mailcraft");
    let outside = scratch.0.join("outside");
    std::fs::create_dir_all(outside.join("2")).unwrap();
    std::os::unix::fs::symlink(&outside, crate::store::dav_dir(&file)).unwrap();
    let place = crate::dav_raw::place;
    crate::dav_raw::drop_all(&place(&dotted), 2);
    crate::dav_raw::settle();
    assert_eq!(crate::dav_raw::take_refused(&place(&linked)).folders.len(), 1, "recorded by one spelling, found by another");
    crate::dav_raw::drop_all(&place(&linked), 2);
    crate::dav_raw::drop_all(&place(&dotted), 2);
    crate::dav_raw::settle();
    assert_eq!(crate::dav_raw::take_refused(&place(&file)).folders.len(), 1, "the same folder by two spellings is one refusal");
}

/// A mailbox opened through a link, with a folder on its way out that is refused: the refusal is
/// recorded when it opens. (The scratch `linked` leads to `outer/real`.)
#[cfg(unix)]
fn opened_with_a_refusal(scratch: &Scratch, locked: &mut Locked) -> Option<Session> {
    let real = scratch.0.join("outer").join("real");
    std::fs::create_dir_all(&real).unwrap();
    std::os::unix::fs::symlink(&real, scratch.0.join("linked")).unwrap();
    let stuck = crate::store::dav_dir(&real.join("mailbox.mailcraft")).join("5.gone-1-2-3");
    std::fs::create_dir_all(&stuck).unwrap();
    std::fs::write(stuck.join("doc"), "d").unwrap();
    if !locked.down(&stuck) {
        return None;
    }
    let mut s = Session::empty();
    s.path = Some(scratch.0.join("linked").join("mailbox.mailcraft"));
    crate::cmd::file::after_opening(&mut s);
    crate::dav_raw::settle();
    Some(s)
}

/// The mailbox's place is worked out once, when it opens: a refusal recorded then is still found
/// when its folder can no longer be resolved, as when the permissions above it change meanwhile
/// (#3059 review).
#[cfg(unix)]
#[test]
fn a_refusal_is_found_when_the_mailbox_folder_can_no_longer_be_resolved() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("place-once");
    let mut locked = Locked(Vec::new());
    let Some(mut s) = opened_with_a_refusal(&scratch, &mut locked) else { return };
    let outer = scratch.0.join("outer");
    std::fs::set_permissions(&outer, std::fs::Permissions::from_mode(0o000)).unwrap();
    locked.0.insert(0, outer.clone());
    let refused = s.take_refused_documents();
    locked.up(&outer);
    assert_eq!(refused.named.len(), 1, "found under the place it was recorded under");
}

/// Saved elsewhere, the mailbox takes the refusals not yet said along (#3059 review).
#[cfg(unix)]
#[test]
fn a_refusal_not_yet_said_moves_with_the_mailbox_saved_elsewhere() {
    let scratch = Scratch::new("place-moved");
    let mut locked = Locked(Vec::new());
    let Some(mut s) = opened_with_a_refusal(&scratch, &mut locked) else { return };
    std::fs::create_dir_all(scratch.0.join("copy")).unwrap();
    s.run("file.save", &json!({"path": scratch.0.join("copy").join("mailbox.mailcraft").to_string_lossy()})).unwrap();
    assert_eq!(s.take_refused_documents().named.len(), 1, "said where the mailbox is kept now");
}

/// A clean-up queued before a save elsewhere records its refusal under the old place; the save
/// waits for it, so the warning moves with the mailbox (#3059 review).
#[cfg(unix)]
#[test]
fn a_cleanup_queued_before_a_save_elsewhere_has_its_refusal_moved_too() {
    let scratch = Scratch::new("place-moved-late");
    let mut locked = Locked(Vec::new());
    let Some(mut s) = opened_with_a_refusal(&scratch, &mut locked) else { return };
    assert_eq!(s.take_refused_documents().named.len(), 1);
    let path = s.mailbox_place().unwrap();
    let (hold, release) = std::sync::mpsc::channel::<()>();
    crate::dav_raw::queue(Box::new(move || {
        let _ = release.recv();
    }));
    crate::dav_raw::retry_removals(&path);
    let later = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(150));
        let _ = hold.send(());
    });
    std::fs::create_dir_all(scratch.0.join("copy")).unwrap();
    s.run("file.save", &json!({"path": scratch.0.join("copy").join("mailbox.mailcraft").to_string_lossy()})).unwrap();
    later.join().unwrap();
    assert_eq!(s.take_refused_documents().named.len(), 1, "recorded late, said where the mailbox is kept now");
}

#[cfg(unix)]
#[test]
fn a_documents_folder_that_is_a_link_is_never_followed() {
    let scratch = Scratch::new("link");
    let file = scratch.file();
    let outside = scratch.0.join("outside");
    std::fs::create_dir_all(outside.join("2")).unwrap();
    std::fs::create_dir_all(outside.join("3.gone-1-2-3")).unwrap();
    std::os::unix::fs::symlink(&outside, crate::store::dav_dir(&file)).unwrap();
    crate::dav_raw::retry_removals(&file);
    crate::dav_raw::settle();
    assert!(crate::dav_raw::take_refused(&file).folders.is_empty(), "nothing to do at an opening, and nothing said");
    crate::dav_raw::drop_all(&file, 2);
    crate::dav_raw::settle();
    assert!(outside.join("2").exists() && outside.join("3.gone-1-2-3").exists());
    let refused = crate::dav_raw::take_refused(&file);
    assert_eq!(refused.folders, [crate::dav_raw::Refused { folder: crate::store::dav_dir(&file) }], "letting go of documents is said");
}

#[cfg(unix)]
#[test]
fn the_retry_at_opening_keeps_accounts_with_a_server_links_and_what_is_no_account() {
    let scratch = Scratch::new("orphans");
    let file = scratch.file();
    let outside = scratch.0.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("precious"), "x").unwrap();
    let root = crate::store::dav_dir(&file);
    for name in ["1", "2", "notes", "007", "5.gone-12-3-4", "6.gone-", "7.gone-x", "notes.gone-1"] {
        std::fs::create_dir_all(root.join(name)).unwrap();
        std::fs::write(root.join(name).join("doc"), "d").unwrap();
    }
    std::fs::write(root.join("9.gone-5"), "a file on its way out").unwrap();
    std::os::unix::fs::symlink(&outside, root.join("3")).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("8.gone-1")).unwrap();
    std::fs::write(root.join("4"), "a file").unwrap();
    crate::dav_raw::retry_removals(&file);
    crate::dav_raw::settle();
    assert_eq!(
        leftovers(&file),
        ["007", "1", "2", "3", "4", "6.gone-", "7.gone-x", "notes", "notes.gone-1"],
        "an opener removes only a folder on its way out"
    );
    assert!(outside.join("precious").exists(), "never out of the folder");
    assert!(crate::dav_raw::take_refused(&file).folders.is_empty());
}

#[cfg(unix)]
#[test]
fn the_refusals_kept_are_few_and_the_rest_are_counted() {
    let scratch = Scratch::new("many-refused");
    let file = scratch.file();
    let root = crate::store::dav_dir(&file);
    let mut locked = Locked(Vec::new());
    for n in 0..40 {
        let folder = root.join(format!("{n}.gone-1-2-3"));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("doc"), "d").unwrap();
    }
    for n in 0..40 {
        if !locked.down(&root.join(format!("{n}.gone-1-2-3"))) {
            return;
        }
    }
    crate::dav_raw::retry_removals(&file);
    crate::dav_raw::settle();
    crate::dav_raw::retry_removals(&file);
    crate::dav_raw::settle();
    let refused = crate::dav_raw::take_refused(&file);
    assert_eq!((refused.folders.len(), refused.more.len()), (32, 8), "each folder once, however many openings");
}

#[cfg(unix)]
#[test]
fn a_folder_refused_at_two_openings_is_kept_once() {
    let scratch = Scratch::new("twice");
    let file = scratch.file();
    let root = crate::store::dav_dir(&file);
    let mut locked = Locked(Vec::new());
    for n in 0..3 {
        let folder = root.join(format!("{n}.gone-1-2-3"));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("doc"), "d").unwrap();
        if !locked.down(&folder) {
            return;
        }
    }
    crate::dav_raw::retry_removals(&file);
    crate::dav_raw::retry_removals(&file);
    crate::dav_raw::settle();
    assert_eq!(crate::dav_raw::take_refused(&file).folders.len(), 3);
}

#[test]
fn a_document_is_let_go_of_whether_or_not_it_was_there_when_the_folder_was_listed() {
    let dir = std::env::temp_dir().join(format!("mc-dav-late-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("mailbox.mailcraft");
    let href = format!("{COLLECTION}a.ics");
    let mut store = crate::dav_raw::Store::open(&file, 1);
    // Written by another store after this one listed the folder.
    assert!(crate::dav_raw::Store::open(&file, 1).keep(&href, "doc", 0, &std::collections::HashMap::new));
    assert!(crate::dav_raw::has(&file, 1, &href));
    store.drop_one(&href);
    assert!(!crate::dav_raw::has(&file, 1, &href));
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- the invariants, held by design (round 5) -------------------------------------------------

#[test]
fn i1_a_series_the_expansion_misjudges_is_never_removed_by_a_read_of_a_stretch() {
    // BYMONTH is not expanded here: read as daily it has days in the stretch, and the server (which
    // knows better) leaves it out of the stretch's answer. Nothing but the server's own word may
    // remove it.
    let (mut s, id) = session();
    s.clock.now = Some(1_793_000_000);
    let series = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:s\r\nDTSTART:20261101T100000Z\r\nDTEND:20261101T110000Z\r\nRRULE:FREQ=DAILY;BYMONTH=7;COUNT=3\r\nSUMMARY:Summer\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    apply(&mut s, id, Some(listing()), vec![read(vec![change("s.ics", "\"1\"", series)], true, true, "")]);
    // What a time-range read would have been: complete, not naming it. It is no listing of the
    // collection, so it says nothing of what is gone.
    apply(&mut s, id, None, vec![read(vec![], false, true, "")]);
    assert_eq!(titles(&s), vec!["Summer"]);
}

#[test]
fn i1_a_body_that_is_not_a_whole_calendar_leaves_the_events_as_they_were() {
    let (mut s, id) = session();
    apply(&mut s, id, Some(listing()), vec![read(vec![change("a.ics", "\"1\"", &event("a", 2, "A"))], true, true, "t1")]);
    for junk in ["BEGIN:VCALENDAR\r\n", "", "<html>Service Unavailable</html>", "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:a\r\n"] {
        let said = apply(&mut s, id, None, vec![read(vec![change("a.ics", "\"2\"", junk)], false, true, "t2")]);
        assert_eq!(said["removed"], 0, "{junk:?}");
        assert_eq!(titles(&s), vec!["A"], "{junk:?}");
    }
}

#[test]
fn i1_a_listing_longer_than_is_taken_in_removes_no_calendar() {
    let (mut s, id) = session();
    let mut first = listing();
    first.calendars[0].href = "https://dav.example.org/cal/ada/zz-last/".into();
    apply(&mut s, id, Some(first), vec![]);
    assert!(s.mailbox.calendars.iter().any(|c| c.origin.account == id));
    // The server lists more than are taken in, the held one last, and says it is complete.
    let mut long = DavListing { complete: true, capped: false, calendars: Vec::new(), ..Default::default() };
    for n in 0..mailcraft_model::DavServer::MAX_COLLECTIONS {
        long.calendars.push(mailcraft_model::DavCalendar { href: format!("https://dav.example.org/cal/ada/c{n:03}/"), ..Default::default() });
    }
    long.calendars.push(mailcraft_model::DavCalendar { href: "https://dav.example.org/cal/ada/zz-last/".into(), ..Default::default() });
    apply(&mut s, id, Some(long), vec![]);
    assert!(
        s.mailbox.account(id).unwrap().dav.as_ref().unwrap().collections.iter().any(|c| c.href.ends_with("zz-last/")),
        "a calendar past the cap was listed: it is not gone"
    );
}

#[test]
fn i2_the_token_does_not_move_past_changes_that_were_not_taken_in() {
    let (mut s, id) = session();
    apply(&mut s, id, Some(listing()), vec![read(vec![], true, true, "t1")]);
    let changes: Vec<DavChange> =
        (0..mailcraft_model::dav_down::MAX_CHANGES + 1).map(|n| change(&format!("{n}.ics"), "\"1\"", &event(&format!("u{n}"), 2, "E"))).collect();
    apply(&mut s, id, None, vec![read(changes, false, true, "t2")]);
    let state = &s.mailbox.account(id).unwrap().dav.as_ref().unwrap().collections[0];
    assert_eq!(state.sync_token, "t1", "the last change was never taken in: the token stays where it was");
}

#[test]
fn i2_a_download_read_for_other_settings_is_not_taken_in() {
    let (mut s, id) = session();
    s.run("account.davSet", &json!({"id": id, "username": "grace"})).unwrap();
    // A job that went out under the old user name comes back now.
    let stale = DavDownload { account: id, email: "ada@example.org".into(), listing: Some(listing()), ..Default::default() };
    let _ = s.run("sync.applyDav", &json!({"result": stale}));
    assert!(!s.mailbox.calendars.iter().any(|c| c.origin.account == id), "nothing of the old settings' read is taken in");
}

#[test]
fn i2_another_mailbox_starts_with_no_memory_of_when_calendars_were_listed() {
    let (mut s, id) = session();
    apply(&mut s, id, Some(listing()), vec![]);
    assert!(!s.dav_listed.is_empty());
    let other = s.mailbox.clone();
    s.replace_mailbox(other, None);
    assert!(s.dav_listed.is_empty() && s.dav_asked.is_empty());
}

#[test]
fn i2_what_is_here_is_named_even_while_a_token_is_kept_so_a_retry_skips_it() {
    let (mut s, id) = session();
    apply(&mut s, id, Some(listing()), vec![read(vec![change("a.ics", "\"1\"", &event("a", 2, "A"))], true, true, "t1")]);
    let ask = s.run("sync.davRequest", &json!({})).unwrap();
    assert_eq!(ask["ask"]["collections"][0]["syncToken"], "t1");
    assert_eq!(ask["ask"]["collections"][0]["known"], json!([{"href": format!("{COLLECTION}a.ics"), "etag": "\"1\""}]));
}

#[test]
fn i2_what_is_here_without_an_etag_is_read_again_once_a_day() {
    let (mut s, id) = session();
    s.clock.now = Some(1_793_000_000);
    apply(&mut s, id, Some(listing()), vec![read(vec![change("a.ics", "", &event("a", 2, "A"))], true, true, "")]);
    let known = |s: &mut Session| s.run("sync.davRequest", &json!({})).unwrap()["ask"]["collections"][0]["known"].clone();
    assert_eq!(known(&mut s), json!([{"href": format!("{COLLECTION}a.ics"), "etag": ""}]), "read a moment ago");
    s.clock.now = Some(1_793_000_000 + 86_400 + 1);
    assert_eq!(known(&mut s), json!([]), "a day on: it is not named, so a read fetches it again");
}

#[test]
fn i3_the_events_are_looked_at_once_for_a_whole_store_however_many_documents_are_refused() {
    let dir = std::env::temp_dir().join(format!("mc-dav-once-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("mailbox.mailcraft");
    let doc = "y".repeat(1_000_000);
    let hrefs: Vec<String> = (0..120).map(|i| format!("{COLLECTION}{i}.ics")).collect();
    // Newest first: from the cap on, every one that comes is older than all that is held.
    let ends: std::collections::HashMap<String, i64> =
        hrefs.iter().enumerate().map(|(i, h)| (crate::dav_raw::name_of(h), 1_000 - i as i64)).collect();
    let asked = std::cell::Cell::new(0);
    let mut store = crate::dav_raw::Store::open(&file, 1);
    for href in &hrefs {
        store.keep(href, &doc, ends[&crate::dav_raw::name_of(href)], &|| {
            asked.set(asked.get() + 1);
            ends.clone()
        });
    }
    assert_eq!(asked.get(), 1, "once, not at every document that finds no room");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- found in review ---------------------------------------------------------------------------

#[test]
fn r_a_resource_that_gives_no_event_is_named_in_what_is_asked_so_that_it_is_not_fetched_again() {
    let (mut s, id) = session();
    let todo = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTODO\r\nUID:t\r\nSUMMARY:Task\r\nEND:VTODO\r\nEND:VCALENDAR\r\n";
    apply(&mut s, id, Some(listing()), vec![read(vec![change("t.ics", "\"7\"", todo), change("x.ics", "\"8\"", "not a calendar")], true, false, "")]);
    let ask = s.run("sync.davRequest", &json!({})).unwrap();
    let known = &ask["ask"]["collections"][0]["known"];
    for name in ["t.ics", "x.ics"] {
        assert!(known.as_array().unwrap().iter().any(|k| k["href"] == format!("{COLLECTION}{name}")), "{name}: {known}");
    }
    // Gone from a whole listing: forgotten.
    apply(&mut s, id, None, vec![read(vec![], true, true, "")]);
    let ask = s.run("sync.davRequest", &json!({})).unwrap();
    assert_eq!(ask["ask"]["collections"][0]["known"], json!([]));
}

#[test]
fn r_a_new_version_that_cannot_be_read_whole_removes_nothing_of_the_old() {
    let (mut s, id) = session();
    apply(&mut s, id, Some(listing()), vec![read(vec![change("a.ics", "\"1\"", &event("a", 2, "A"))], true, true, "")]);
    // A calendar with an event that doesn't parse: what is here stays.
    let broken = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nEND:VCALENDAR\r\n";
    apply(&mut s, id, None, vec![read(vec![change("a.ics", "\"2\"", broken)], false, true, "t")]);
    assert_eq!(titles(&s), vec!["A"]);
}

#[test]
fn r_a_read_that_stopped_short_with_no_token_leaves_the_token_where_it_was() {
    let (mut s, id) = session();
    apply(&mut s, id, Some(listing()), vec![read(vec![], false, true, "tok-1")]);
    apply(&mut s, id, None, vec![read(vec![], true, false, "")]);
    assert_eq!(s.mailbox.account(id).unwrap().dav.as_ref().unwrap().collections[0].sync_token, "tok-1");
}

#[test]
fn r_a_calendar_the_server_no_longer_lists_stays_while_something_in_it_waits_to_be_sent() {
    use mailcraft_model::remote::{EventChange, EventChangeKind};
    let (mut s, id) = session();
    apply(&mut s, id, Some(listing()), vec![read(vec![change("a.ics", "\"1\"", &event("a", 2, "A"))], true, true, "")]);
    let event = *s.mailbox.events.keys().next().unwrap();
    s.mailbox.event_changes.push(EventChange { account: id, kind: EventChangeKind::Update, event, ..Default::default() });
    let mut empty = listing();
    empty.calendars.clear();
    apply(&mut s, id, Some(empty), vec![]);
    assert_eq!(titles(&s), vec!["A"]);
}

#[test]
fn r_a_document_with_an_event_the_reader_could_not_make_out_removes_nothing_of_it() {
    let (mut s, id) = session();
    let two = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:a\r\nDTSTART:20261102T100000Z\r\nDTEND:20261102T110000Z\r\nSUMMARY:A\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:a\r\nRECURRENCE-ID:20261103T100000Z\r\nDTSTART:20261103T120000Z\r\nDTEND:20261103T130000Z\r\nSUMMARY:A moved\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    apply(&mut s, id, Some(listing()), vec![read(vec![change("a.ics", "\"1\"", two)], true, true, "")]);
    let before = titles(&s);
    // The second event is cut off before its end.
    let cut = two.replacen("SUMMARY:A moved\r\nEND:VEVENT\r\n", "SUMMARY:A moved\r\n", 1);
    apply(&mut s, id, None, vec![read(vec![change("a.ics", "\"2\"", &cut)], false, true, "t")]);
    assert_eq!(titles(&s), before);
}

#[test]
fn r_a_calendar_that_replaces_one_finds_room_when_the_calendars_are_at_their_cap() {
    let (mut s, id) = session();
    apply(&mut s, id, Some(listing()), vec![]);
    {
        let d = s.mailbox.account_mut(id).unwrap().dav.as_mut().unwrap();
        while d.collections.len() < mailcraft_model::DavServer::MAX_COLLECTIONS {
            let n = d.collections.len();
            d.collections
                .push(mailcraft_model::DavCollectionState { href: format!("https://dav.example.org/cal/ada/old{n}/"), ..Default::default() });
        }
    }
    let mut new = listing();
    new.calendars[0].href = "https://dav.example.org/cal/ada/new/".into();
    apply(&mut s, id, Some(new), vec![]);
    let d = s.mailbox.account(id).unwrap().dav.as_ref().unwrap();
    assert_eq!(d.collections.iter().map(|c| c.href.as_str()).collect::<Vec<_>>(), vec!["https://dav.example.org/cal/ada/new/"]);
}

// ---- found in review, round 6 ------------------------------------------------------------------

/// An event of the server's put straight into the mailbox, in the account's calendar.
fn held(s: &mut Session, id: Id, key: &str, description: String) -> Id {
    let calendar = s.mailbox.calendars.iter().find(|c| c.origin.account == id).unwrap().id;
    let origin = mailcraft_model::Origin { account: id, id: key.into(), change_key: "\"1\"".into(), ..Default::default() };
    s.mailbox.add_event(mailcraft_model::Event { calendar, title: key.into(), description, origin, ..Default::default() }).unwrap()
}

#[test]
fn r6_event_text_past_the_accounts_budget_is_not_taken_in_nothing_held_goes_and_it_is_said() {
    use mailcraft_model::dav_down::MAX_ACCOUNT_TEXT;
    let (mut s, id) = session();
    apply(&mut s, id, Some(listing()), vec![read(vec![change("a.ics", "\"1\"", &event("a", 2, "A"))], false, true, "tok-1")]);
    // What is held already comes to all but a few bytes of the budget.
    let filler = held(&mut s, id, &format!("{COLLECTION}big.ics"), String::new());
    let used: usize = s.mailbox.events.values().filter(|e| e.origin.account == id).map(|e| super::dav_sync::text_size(e)).sum();
    s.mailbox.event_mut(filler).unwrap().description = "x".repeat(MAX_ACCOUNT_TEXT - used - 10);
    let said = apply(&mut s, id, None, vec![read(vec![change("b.ics", "\"1\"", &event("b", 3, "B"))], false, true, "tok-2")]);
    assert_eq!((said["added"].clone(), said["problem"].clone()), (json!(0), json!("full")), "{said}");
    assert!(!titles(&s).contains(&"B".to_string()));
    assert_eq!(s.mailbox.account(id).unwrap().dav.as_ref().unwrap().collections[0].sync_token, "tok-1", "asked for again");
    // A new version of one held that would go past it: the one held stays as it was.
    let longer = event("a", 2, &"A".repeat(400));
    let said = apply(&mut s, id, None, vec![read(vec![change("a.ics", "\"2\"", &longer)], false, true, "tok-2")]);
    assert_eq!((said["updated"].clone(), said["problem"].clone()), (json!(0), json!("full")));
    assert!(titles(&s).contains(&"A".to_string()), "nothing held is let go of to make room");
    // Room made on the server's own word: then it comes in.
    let said = apply(&mut s, id, None, vec![read(vec![gone("big.ics"), change("b.ics", "\"1\"", &event("b", 3, "B"))], false, true, "tok-3")]);
    assert_eq!((said["added"].clone(), said["problem"].clone()), (json!(1), json!("none")));
}

#[test]
fn r6_a_read_asked_for_before_the_server_was_put_away_and_set_again_is_not_taken_in() {
    let (mut s, id) = session();
    let homes = json!({"id": id, "calendarHomes": ["https://dav.example.org/cal/ada/"]});
    let stale = |s: &mut Session| {
        let ask: mailcraft_model::DavAsk = serde_json::from_value(s.run("sync.davRequest", &json!({})).unwrap()["ask"].clone()).unwrap();
        DavDownload {
            account: id,
            email: ask.email,
            server: ask.server,
            generation: ask.generation,
            listing: Some(listing()),
            collections: vec![read(vec![change("a.ics", "\"1\"", &event("a", 2, "A"))], true, true, "")],
            ..Default::default()
        }
    };
    // Off and on again while the job is out.
    let job = stale(&mut s);
    s.run("account.davOff", &json!({"id": id})).unwrap();
    s.run("account.davSet", &homes).unwrap();
    assert!(s.run("sync.applyDav", &json!({"result": job})).is_err());
    assert!(titles(&s).is_empty() && !s.mailbox.calendars.iter().any(|c| c.origin.account == id));
    // To another server and back.
    let job = stale(&mut s);
    s.run("account.davSet", &json!({"id": id, "username": "grace"})).unwrap();
    s.run("account.davSet", &json!({"id": id, "username": ""})).unwrap();
    assert_eq!(job.server, server_of(&s, id), "the same settings again");
    assert!(s.run("sync.applyDav", &json!({"result": job})).is_err());
    // One asked for now is taken in.
    let job = stale(&mut s);
    s.run("sync.applyDav", &json!({"result": job})).unwrap();
    assert_eq!(titles(&s), vec!["A"]);
}

#[test]
fn r6_format_characters_are_stripped_and_every_text_is_capped() {
    let (mut s, id) = session();
    let categories: Vec<String> = (0..80).map(|i| format!("c{i}{}", "k".repeat(600))).collect();
    let doc = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:{}\u{202e}u\r\nDTSTART:20261102T100000Z\r\nSUMMARY:Pay\u{202e}fdp.exe\r\nLOCATION:Room\u{200b} 1\r\nDESCRIPTION:Note\u{2066}d\r\nCATEGORIES:{}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
        "u".repeat(200),
        categories.join(",")
    );
    apply(&mut s, id, Some(listing()), vec![read(vec![change("a.ics", "\"1\"", &doc)], true, true, "")]);
    let e = s.mailbox.events.values().find(|e| e.origin.account == id).unwrap();
    for text in [&e.title, &e.location, &e.description, &e.uid] {
        assert!(!text.chars().any(mailcraft_names::is_format), "{text:?}");
    }
    assert_eq!(e.title, "Payfdp.exe");
    assert!(e.uid.chars().count() <= mailcraft_model::remote::MAX_KEY);
    assert!(e.categories.len() <= 50 && e.categories.iter().all(|c| c.chars().count() <= 500), "{}", e.categories.len());
}

#[test]
fn r6_a_new_version_that_could_not_be_read_is_named_by_its_new_etag_so_it_is_not_fetched_again() {
    let (mut s, id) = session();
    apply(&mut s, id, Some(listing()), vec![read(vec![change("a.ics", "\"1\"", &event("a", 2, "A"))], true, true, "")]);
    apply(&mut s, id, None, vec![read(vec![change("a.ics", "\"2\"", "not a calendar")], false, true, "")]);
    assert_eq!(titles(&s), vec!["A"], "what is here stays");
    let ask = s.run("sync.davRequest", &json!({})).unwrap();
    assert_eq!(ask["ask"]["collections"][0]["known"], json!([{"href": format!("{COLLECTION}a.ics"), "etag": "\"2\""}]));
}

#[test]
fn r6_a_calendar_the_mailbox_has_no_room_for_is_never_read_and_that_is_said() {
    let (mut s, id) = session();
    while s.mailbox.calendars.len() < 200 {
        let cid = s.mailbox.alloc_id();
        s.mailbox.calendars.push(mailcraft_model::Calendar { id: cid, name: format!("Mine {cid}"), ..Default::default() });
    }
    let said = apply(&mut s, id, Some(listing()), vec![]);
    assert_eq!(said["problem"], "full");
    assert!(!s.mailbox.calendars.iter().any(|c| c.origin.account == id));
    let ask = s.run("sync.davRequest", &json!({})).unwrap();
    assert_eq!((ask["ask"]["collections"].clone(), ask["ask"]["noRoom"].clone()), (json!([]), json!(true)), "nothing to read, and none to find");
}

#[test]
fn r6_a_calendar_no_longer_listed_and_a_whole_listing_keep_what_is_not_the_servers() {
    let (mut s, id) = session();
    apply(&mut s, id, Some(listing()), vec![read(vec![change("a.ics", "\"1\"", &event("a", 2, "A"))], true, true, "")]);
    // Something in the calendar without an address of the server's.
    let own = held(&mut s, id, "", String::new());
    s.mailbox.event_mut(own).unwrap().title = "Mine".into();
    apply(&mut s, id, None, vec![read(vec![], true, true, "")]);
    assert_eq!(titles(&s), vec!["Mine"], "a whole listing of the collection takes only what the server gave");
    let mut empty = listing();
    empty.calendars.clear();
    apply(&mut s, id, Some(empty), vec![]);
    assert_eq!(titles(&s), vec!["Mine"]);
    let calendar = s.mailbox.event(own).unwrap().calendar;
    let c = s.mailbox.calendar(calendar).unwrap();
    assert_eq!((c.origin.account, c.origin.id.as_str()), (0, ""), "the calendar stays, as the mailbox's own");
}

#[test]
fn r7_a_calendars_name_loses_its_format_characters() {
    let (mut s, id) = session();
    let mut named = listing();
    named.calendars[0].name = format!("Pay\u{202e}fdp.exe{}", "x".repeat(2_000));
    apply(&mut s, id, Some(named), vec![]);
    let c = s.mailbox.calendars.iter().find(|c| c.origin.account == id).unwrap();
    assert!(c.name.starts_with("Payfdp.exe") && !c.name.chars().any(mailcraft_names::is_format), "{:?}", c.name);
    assert!(c.name.chars().count() <= mailcraft_model::MAX_NAME);
    let state = &s.mailbox.account(id).unwrap().dav.as_ref().unwrap().collections[0];
    assert!(!state.name.chars().any(mailcraft_names::is_format));
}

#[test]
fn r7_a_whole_listing_that_empties_a_collection_keeps_no_token_so_the_next_run_looks_again() {
    let (mut s, id) = session();
    apply(
        &mut s,
        id,
        Some(listing()),
        vec![read(vec![change("a.ics", "\"1\"", &event("a", 2, "A")), change("b.ics", "\"2\"", &event("b", 3, "B"))], true, true, "tok-1")],
    );
    let state = |s: &Session| {
        let c = &s.mailbox.account(id).unwrap().dav.as_ref().unwrap().collections[0];
        (c.sync_token.clone(), c.ctag.clone())
    };
    // A whole listing with nothing in it: believed, but the token and change tag stay.
    let mut empty = read(vec![], true, true, "tok-2");
    empty.ctag = "ctag-2".into();
    let said = apply(&mut s, id, None, vec![empty.clone()]);
    assert_eq!(said["removed"], 2);
    assert!(titles(&s).is_empty());
    assert_eq!(state(&s), ("tok-1".to_string(), "ctag-1".to_string()));
    // Said again at the next run: now nothing is held, and they are kept.
    apply(&mut s, id, None, vec![empty]);
    assert_eq!(state(&s), ("tok-2".to_string(), "ctag-2".to_string()));
}

/// An account edited to a kind that has no calendar server of its own loses its settings: what
/// the server gave stays whole as the mailbox's own, the owner's changes not sent yet in it
/// included, and nothing of it goes to any server, nor points at one nothing reads (#2280 review).
#[test]
fn an_edit_that_drops_the_server_keeps_what_it_gave_as_the_mailboxs_own() {
    for edit in [json!({"incoming": null, "outgoing": null}), json!({"kind": "microsoft"})] {
        let (mut s, id) = session();
        apply(&mut s, id, Some(listing()), vec![read(vec![change("a.ics", "\"1\"", &event("a", 2, "A"))], true, true, "")]);
        let event = s.mailbox.events.values().find(|e| e.title == "A").map(|e| e.id).unwrap();
        s.mailbox.event_changes.push(mailcraft_model::remote::EventChange {
            account: id,
            event,
            remote: format!("{COLLECTION}a.ics"),
            ..Default::default()
        });
        s.dav_asked.insert(id, (1, 1));
        s.dav_seen.entry(id).or_default();
        assert!(s.dav_listed.contains_key(&id), "{edit}");
        let generation = s.dav_generation.get(&id).copied().unwrap_or(0);
        let mut params = edit.clone();
        params["id"] = json!(id);
        s.run("account.edit", &params).unwrap();
        assert!(s.mailbox.account(id).unwrap().dav.is_none(), "{edit}");
        // What was known of the server goes as when its settings are turned off (#2419).
        assert_ne!(s.dav_generation.get(&id).copied().unwrap_or(0), generation, "{edit}: a read under way is not taken in");
        assert!(!s.dav_listed.contains_key(&id) && !s.dav_asked.contains_key(&id) && !s.dav_seen.contains_key(&id), "{edit}");
        assert!(s.mailbox.event(event).is_some_and(|e| e.origin.is_local()), "{edit}: kept, as the mailbox's own");
        assert!(!s.mailbox.calendars.iter().any(|c| c.origin.id == COLLECTION), "{edit}");
        assert!(!s.mailbox.event_changes.iter().any(|c| c.event == event), "{edit}: nothing of it goes to a server");
    }
}

/// Only what calendar servers gave counts against their room: not the events the account has from
/// another server (Microsoft's, say).
#[test]
fn events_of_the_accounts_other_server_take_no_room() {
    use mailcraft_model::dav_down::MAX_ACCOUNT_TEXT;
    let (mut s, id) = session();
    let origin = mailcraft_model::Origin { account: id, ..Default::default() };
    s.mailbox.calendars.push(mailcraft_model::Calendar { id: 900, origin: origin.clone(), ..Default::default() });
    let origin = mailcraft_model::Origin { id: "V1".into(), ..origin };
    let event = mailcraft_model::Event { calendar: 900, origin, description: "x".repeat(MAX_ACCOUNT_TEXT), ..Default::default() };
    s.mailbox.add_event(event).unwrap();
    let said = apply(&mut s, id, Some(listing()), vec![read(vec![change("a.ics", "\"1\"", &self::event("a", 2, "A"))], true, true, "")]);
    assert_eq!((said["added"].clone(), said["problem"].clone()), (json!(1), json!("none")), "{said}");
}

fn vtodo_ics(uid: &str, title: &str) -> String {
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTODO\r\nUID:{uid}\r\nSUMMARY:{title}\r\nSTATUS:NEEDS-ACTION\r\nEND:VTODO\r\nEND:VCALENDAR\r\n")
}

#[test]
fn caldav_vtodo_task_lists_sync_down_read_only() {
    const TASKS: &str = "https://dav.example.org/cal/ada/tasks/";
    let (mut s, id) = session();

    // 1. Listing with task_lists only: must not create a phantom Calendar.
    let listing = DavListing {
        task_lists: vec![mailcraft_model::DavCalendar {
            href: TASKS.into(),
            name: "To Do".into(),
            read_only: false,
            components: vec!["VTODO".into()],
            ..Default::default()
        }],
        complete: true,
        ..Default::default()
    };
    let task_read = DavRead {
        href: TASKS.into(),
        state: DavReadState::Read,
        complete: true,
        sync_token: "t-1".into(),
        ctag: "ct-1".into(),
        changes: vec![DavChange { href: format!("{TASKS}t1.ics"), etag: "\"e1\"".into(), raw: Some(vtodo_ics("t1", "Server Task")), gone: false }],
        members: Some(vec![format!("{TASKS}t1.ics")]),
    };
    let res = apply(&mut s, id, Some(listing), vec![task_read]);
    assert_eq!(res["added"], 1);
    assert!(!s.mailbox.calendars.iter().any(|c| c.origin.account == id && c.origin.id == TASKS), "no phantom calendar for VTODO-only collection");
    let col = s.mailbox.account(id).unwrap().dav.as_ref().unwrap().collections.iter().find(|c| c.href == TASKS).unwrap();
    assert_eq!(col.components, vec!["VTODO"]);
    assert!(col.tasks_synced);

    let t1_id = s.mailbox.tasks.values().find(|t| t.title == "Server Task").unwrap().id;
    assert_eq!(s.mailbox.tasks[&t1_id].list, TASKS);
    assert_eq!(s.mailbox.tasks[&t1_id].origin.id, format!("{TASKS}t1.ics"));
    assert_eq!(s.mailbox.tasks[&t1_id].origin.change_key, "\"e1\"");

    // 2. davRequest includes the VTODO collection and its known tasks.
    let ask = s.run("sync.davRequest", &json!({"account": id})).unwrap();
    let cols = ask["ask"]["collections"].as_array().unwrap();
    assert_eq!(cols.len(), 1);
    assert_eq!(cols[0]["href"], TASKS);
    assert_eq!(cols[0]["known"], json!([{"href": format!("{TASKS}t1.ics"), "etag": "\"e1\""}]));

    // 3. Server updates t1.
    let update_read = DavRead {
        href: TASKS.into(),
        state: DavReadState::Read,
        complete: true,
        sync_token: "t-2".into(),
        ctag: "ct-2".into(),
        changes: vec![DavChange { href: format!("{TASKS}t1.ics"), etag: "\"e2\"".into(), raw: Some(vtodo_ics("t1", "Updated Task")), gone: false }],
        members: None,
    };
    let res = apply(&mut s, id, None, vec![update_read]);
    assert_eq!(res["updated"], 1);
    assert_eq!(s.mailbox.task(t1_id).unwrap().title, "Updated Task");

    // 4. Server removes t1 via change.gone.
    let gone_read = DavRead {
        href: TASKS.into(),
        state: DavReadState::Read,
        complete: true,
        sync_token: "t-3".into(),
        ctag: "ct-3".into(),
        changes: vec![DavChange { href: format!("{TASKS}t1.ics"), gone: true, ..Default::default() }],
        members: None,
    };
    let res = apply(&mut s, id, None, vec![gone_read]);
    assert_eq!(res["removed"], 1);
    assert!(s.mailbox.task(t1_id).is_none());
}

#[test]
fn caldav_mixed_calendar_and_dav_seen_bare_with_tasks_synced() {
    const MIXED: &str = "https://dav.example.org/cal/ada/mixed/";
    let (mut s, id) = session();

    let listing = DavListing {
        calendars: vec![mailcraft_model::DavCalendar {
            href: MIXED.into(),
            name: "Mixed".into(),
            components: vec!["VEVENT".into(), "VTODO".into()],
            ..Default::default()
        }],
        complete: true,
        ..Default::default()
    };
    apply(&mut s, id, Some(listing), vec![]);

    // Simulate a legacy state where the mixed calendar had a sync_token and a `bare` entry in dav_seen
    // for a VTODO resource, while `tasks_synced` is still false.
    {
        let col = s.mailbox.account_mut(id).unwrap().dav.as_mut().unwrap().collections.iter_mut().find(|c| c.href == MIXED).unwrap();
        col.sync_token = "old-tok".into();
        col.ctag = "old-ctag".into();
        col.tasks_synced = false;
    }
    s.dav_task_backfill.clear();
    let now = s.now();
    s.dav_seen
        .entry(id)
        .or_default()
        .insert(format!("{MIXED}todo1.ics"), crate::cmd::dav_sync::Seen { collection: MIXED.into(), etag: "\"e-bare\"".into(), at: now, bare: true });

    let ask = s.run("sync.davRequest", &json!({"account": id})).unwrap();
    let col_ask = &ask["ask"]["collections"][0];
    assert_eq!(col_ask["syncToken"], "");
    assert_eq!(col_ask["ctag"], "");
    assert!(col_ask["known"].as_array().unwrap().is_empty(), "bare entries are excluded when needs_task_init is true");

    // Complete read ingests the VTODO and marks tasks_synced = true.
    let read = DavRead {
        href: MIXED.into(),
        state: DavReadState::Read,
        complete: true,
        sync_token: "tok-2".into(),
        ctag: "ct-2".into(),
        changes: vec![DavChange {
            href: format!("{MIXED}todo1.ics"),
            etag: "\"e-bare\"".into(),
            raw: Some(vtodo_ics("u1", "Mixed Todo")),
            gone: false,
        }],
        members: Some(vec![format!("{MIXED}todo1.ics")]),
    };
    let res = apply(&mut s, id, None, vec![read]);
    assert_eq!(res["added"], 1);
    let col = s.mailbox.account(id).unwrap().dav.as_ref().unwrap().collections.iter().find(|c| c.href == MIXED).unwrap();
    assert!(col.tasks_synced);
    assert_eq!(col.sync_token, "tok-2");

    // Subsequent davRequest preserves sync_token and ctag.
    let ask2 = s.run("sync.davRequest", &json!({"account": id})).unwrap();
    assert_eq!(ask2["ask"]["collections"][0]["syncToken"], "tok-2");
    assert_eq!(ask2["ask"]["collections"][0]["ctag"], "ct-2");

    // Turning DAV off forgets synced tasks for this collection.
    s.run("account.davOff", &json!({"id": id})).unwrap();
    assert!(s.mailbox.tasks.values().all(|t| t.origin.account != id));
}

#[test]
fn view_task_account_and_task_list_filter_dav_tasks() {
    const LIST_A: &str = "https://dav.example.org/cal/ada/list-a/";
    const LIST_B: &str = "https://dav.example.org/cal/ada/list-b/";
    let (mut s, id) = session();

    let listing = DavListing {
        task_lists: vec![
            mailcraft_model::DavCalendar { href: LIST_A.into(), name: "List A".into(), components: vec!["VTODO".into()], ..Default::default() },
            mailcraft_model::DavCalendar { href: LIST_B.into(), name: "List B".into(), components: vec!["VTODO".into()], ..Default::default() },
        ],
        complete: true,
        ..Default::default()
    };
    let reads = vec![
        DavRead {
            href: LIST_A.into(),
            state: DavReadState::Read,
            complete: true,
            sync_token: "ta-1".into(),
            ctag: "ca-1".into(),
            changes: vec![DavChange { href: format!("{LIST_A}a1.ics"), etag: "\"ea1\"".into(), raw: Some(vtodo_ics("a1", "Task A")), gone: false }],
            members: Some(vec![format!("{LIST_A}a1.ics")]),
        },
        DavRead {
            href: LIST_B.into(),
            state: DavReadState::Read,
            complete: true,
            sync_token: "tb-1".into(),
            ctag: "cb-1".into(),
            changes: vec![DavChange { href: format!("{LIST_B}b1.ics"), etag: "\"eb1\"".into(), raw: Some(vtodo_ics("b1", "Task B")), gone: false }],
            members: Some(vec![format!("{LIST_B}b1.ics")]),
        },
    ];
    apply(&mut s, id, Some(listing), reads);

    assert_eq!(crate::cmd::tasks_remote::visible_task_accounts(&s.mailbox, true), vec![id]);
    assert!(crate::cmd::tasks_remote::visible_task_accounts(&s.mailbox, false).is_empty());

    // view.taskAccount accepts a DAV account with VTODO collections.
    s.run("view.taskAccount", &json!({"value": id})).unwrap();
    assert_eq!(s.view.task_account, mailcraft_model::AccountChoice::Account(id));
    assert_eq!(s.view.task_list, None);

    let all_tasks = s.run("tasks.list", &json!({})).unwrap();
    assert_eq!(all_tasks["tasks"].as_array().unwrap().len(), 2);

    // Filter by LIST_B via view.taskList.
    s.run("view.taskList", &json!({"value": LIST_B})).unwrap();
    assert_eq!(s.view.task_list.as_deref(), Some(LIST_B));
    assert_eq!(s.view.task_account, mailcraft_model::AccountChoice::Account(id));

    let list_b_tasks = s.run("tasks.list", &json!({})).unwrap();
    let titles_b: Vec<&str> = list_b_tasks["tasks"].as_array().unwrap().iter().map(|t| t["title"].as_str().unwrap()).collect();
    assert_eq!(titles_b, vec!["Task B"]);

    // tasks.new under a read-only DAV account does not put a local task on the DAV account.
    assert_eq!(crate::cmd::tasks::new_task_place(&s), None);

    // Unknown list href is rejected.
    assert!(s.run("view.taskList", &json!({"value": "https://dav.example.org/cal/ada/missing/"})).is_err());

    // view.taskList with null clears the list filter so both lists show again.
    s.run("view.taskList", &json!({"value": null})).unwrap();
    assert_eq!(s.view.task_list, None);
    let all_after = s.run("tasks.list", &json!({})).unwrap();
    assert_eq!(all_after["tasks"].as_array().unwrap().len(), 2);

    // view.taskAccount resets task_list to None.
    s.run("view.taskList", &json!({"value": LIST_A})).unwrap();
    assert_eq!(s.view.task_list.as_deref(), Some(LIST_A));
    s.run("view.taskAccount", &json!({"value": id})).unwrap();
    assert_eq!(s.view.task_list, None);
}

#[test]
fn view_task_account_here_filters_to_local_tasks_with_only_dav_vtodo() {
    const LIST_A: &str = "https://dav.example.org/cal/ada/list-a/";
    let (mut s, id) = session();

    let listing = DavListing {
        task_lists: vec![mailcraft_model::DavCalendar {
            href: LIST_A.into(),
            name: "List A".into(),
            components: vec!["VTODO".into()],
            ..Default::default()
        }],
        complete: true,
        ..Default::default()
    };
    let reads = vec![DavRead {
        href: LIST_A.into(),
        state: DavReadState::Read,
        complete: true,
        sync_token: "ta-1".into(),
        ctag: "ca-1".into(),
        changes: vec![DavChange { href: format!("{LIST_A}a1.ics"), etag: "\"ea1\"".into(), raw: Some(vtodo_ics("a1", "DAV Task")), gone: false }],
        members: Some(vec![format!("{LIST_A}a1.ics")]),
    }];
    apply(&mut s, id, Some(listing), reads);

    // Create a local task (account 0).
    s.run("tasks.new", &json!({"title": "Local Task", "account": 0})).unwrap();

    // Selecting "here" with only a DAV VTODO account present must show only local tasks.
    s.run("view.taskAccount", &json!({"value": "here"})).unwrap();
    assert_eq!(crate::cmd::tasks::shown_account(&s), mailcraft_model::AccountChoice::Here);
    let listed = s.run("tasks.list", &json!({})).unwrap();
    let titles: Vec<&str> = listed["tasks"].as_array().unwrap().iter().map(|t| t["title"].as_str().unwrap()).collect();
    assert_eq!(titles, vec!["Local Task"]);
}

#[test]
fn dav_account_off_and_set_preserve_other_accounts_task_list_with_same_href() {
    const SHARED_LIST: &str = "https://dav.example.org/cal/shared/tasks/";
    let (mut s, id1) = session();
    let id2 = s
        .run("account.add", &json!({"email": "bob@example.org", "incoming": {"host": "imap.example.org"}, "outgoing": {"host": "smtp.example.org"}}))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    s.run("account.davSet", &json!({"id": id2, "calendarHomes": ["https://dav.example.org/cal/shared/"]})).unwrap();

    for acc in [id1, id2] {
        let listing = DavListing {
            task_lists: vec![mailcraft_model::DavCalendar {
                href: SHARED_LIST.into(),
                name: "Shared".into(),
                components: vec!["VTODO".into()],
                ..Default::default()
            }],
            complete: true,
            ..Default::default()
        };
        let email = s.mailbox.account(acc).unwrap().email.clone();
        let download = DavDownload {
            account: acc,
            email,
            server: server_of(&s, acc),
            generation: s.dav_generation.get(&acc).copied().unwrap_or(0),
            listing: Some(listing),
            ..Default::default()
        };
        s.run("sync.applyDav", &json!({"result": download})).unwrap();
    }

    s.run("view.taskList", &json!({"value": SHARED_LIST, "account": id2})).unwrap();
    assert_eq!(s.view.task_list.as_deref(), Some(SHARED_LIST));
    assert_eq!(s.view.task_list_account, Some(id2));

    // Changing id1's DAV server or turning DAV off for id1 must not clear id2's task_list.
    s.run("account.davSet", &json!({"id": id1, "calendarHomes": ["https://other.example.org/cal/ada/"]})).unwrap();
    assert_eq!(s.view.task_list.as_deref(), Some(SHARED_LIST));
    assert_eq!(s.view.task_list_account, Some(id2));

    s.run("account.davOff", &json!({"id": id1})).unwrap();
    assert_eq!(s.view.task_list.as_deref(), Some(SHARED_LIST));
    assert_eq!(s.view.task_list_account, Some(id2));

    // Turning DAV off for id2 itself clears both task_list and task_list_account.
    s.run("account.davOff", &json!({"id": id2})).unwrap();
    assert_eq!(s.view.task_list, None);
    assert_eq!(s.view.task_list_account, None);
}

#[test]
fn todo_list_ignores_stale_task_list_for_flagged_messages() {
    let (mut s, id) = session();
    let folder_id = s.mailbox.folders.iter().find(|f| f.account == id).unwrap().id;
    let mid = s
        .mailbox
        .add_message(mailcraft_model::Message {
            account: id,
            folder: folder_id,
            subject: "Flagged".into(),
            flag: mailcraft_model::FlagStatus::Flagged,
            ..Default::default()
        })
        .unwrap();
    s.view.task_list = Some("https://dav.example.org/cal/ada/missing-list/".into());
    let items = crate::cmd::todo::sorted(&s, crate::TaskFilter::All);
    assert!(items.contains(&crate::cmd::todo::Item::Message(mid)));
}

#[test]
fn tasks_remote_excludes_dav_from_delete_known_and_same_todo() {
    const TASKS: &str = "https://dav.example.org/cal/ada/tasks/";
    let (mut s, id) = session();
    s.mailbox.account_mut(id).unwrap().oauth =
        Some(mailcraft_model::OAuth { provider: mailcraft_model::OAuthProvider::Microsoft, ..Default::default() });
    let list = DavListing {
        task_lists: vec![mailcraft_model::DavCalendar {
            href: TASKS.into(),
            name: "Tasks".into(),
            components: vec!["VTODO".into()],
            ..Default::default()
        }],
        complete: true,
        ..Default::default()
    };
    apply(&mut s, id, Some(list), vec![]);

    let dav_clean_id = s.mailbox.add_task(mailcraft_model::Task {
        title: "Clean DAV".into(),
        origin: mailcraft_model::Origin { account: id, id: format!("{TASKS}clean.ics"), change_key: "\"de1\"".into(), ..Default::default() },
        list: TASKS.into(),
        synced: Some(mailcraft_model::TaskFields { title: "Clean DAV".into(), ..Default::default() }),
        ..Default::default()
    });
    s.mailbox.task_gone.push(mailcraft_model::TaskGone { account: id, id: format!("{TASKS}gone-dav.ics"), list: TASKS.into(), ..Default::default() });
    s.mailbox.task_gone.push(mailcraft_model::TaskGone { account: id, id: "ms-gone-1".into(), list: "L1".into(), ..Default::default() });

    let upload = crate::cmd::tasks_remote::task_upload(&s.mailbox, id).unwrap();
    assert_eq!(upload.ops.len(), 1);
    assert_eq!(upload.ops[0].kind, mailcraft_model::remote_tasks::TaskOpKind::Delete);
    assert_eq!(upload.ops[0].id, "ms-gone-1");

    let download = mailcraft_model::remote_tasks::TasksDownload {
        account: id,
        email: "ada@example.org".into(),
        complete: true,
        lists: vec![mailcraft_model::remote_tasks::RemoteTaskList { id: "L1".into(), complete: true, ..Default::default() }],
        tasks: vec![],
    };
    let merged = crate::cmd::tasks_remote::merge_tasks(&mut s.mailbox, &download).unwrap();
    assert_eq!(merged.removed, 0);

    let dav_clean = s.mailbox.task(dav_clean_id).expect("clean DAV task must remain");
    assert_eq!(dav_clean.origin.id, format!("{TASKS}clean.ics"));
    assert_eq!(dav_clean.list, TASKS);
}

#[test]
fn caldav_mixed_calendar_excludes_event_etags_when_needs_task_init() {
    const MIXED: &str = "https://dav.example.org/cal/ada/mixed/";
    let (mut s, id) = session();

    let listing = DavListing {
        calendars: vec![mailcraft_model::DavCalendar {
            href: MIXED.into(),
            name: "Mixed".into(),
            components: vec!["VEVENT".into(), "VTODO".into()],
            ..Default::default()
        }],
        complete: true,
        ..Default::default()
    };
    apply(&mut s, id, Some(listing), vec![]);

    // Import a mixed VEVENT+VTODO resource while only VEVENT was previously tracked,
    // or simulate a legacy state where the event is already in `s.mailbox.events` with an ETag
    // and `tasks_synced` is still false.
    let mixed_ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n\
BEGIN:VEVENT\r\nUID:ev-1\r\nDTSTART:20261102T100000Z\r\nDTEND:20261102T110000Z\r\nSUMMARY:Mixed Event\r\nEND:VEVENT\r\n\
BEGIN:VTODO\r\nUID:td-1\r\nSUMMARY:Mixed Todo\r\nEND:VTODO\r\n\
END:VCALENDAR\r\n";
    let initial_event = DavRead {
        href: MIXED.into(),
        state: DavReadState::Read,
        complete: false,
        sync_token: "old-tok".into(),
        ctag: "old-ctag".into(),
        changes: vec![DavChange {
            href: format!("{MIXED}shared.ics"),
            etag: "\"e-shared\"".into(),
            raw: Some(event("ev-1", 2, "Mixed Event")),
            gone: false,
        }],
        members: None,
    };
    apply(&mut s, id, None, vec![initial_event]);
    {
        let col = s.mailbox.account_mut(id).unwrap().dav.as_mut().unwrap().collections.iter_mut().find(|c| c.href == MIXED).unwrap();
        col.sync_token = "old-tok".into();
        col.ctag = "old-ctag".into();
        col.tasks_synced = false;
    }
    s.dav_task_backfill.clear();
    assert_eq!(s.mailbox.events.len(), 1);
    assert!(s.mailbox.tasks.is_empty());

    let ask = s.run("sync.davRequest", &json!({"account": id})).unwrap();
    let col_ask = &ask["ask"]["collections"][0];
    assert_eq!(col_ask["syncToken"], "");
    assert_eq!(col_ask["ctag"], "");
    assert!(
        col_ask["known"].as_array().unwrap().is_empty(),
        "already-imported event ETags must be excluded from known during needs_task_init backfill"
    );

    // The unchanged mixed VEVENT+VTODO resource is fetched and its VTODO is ingested.
    let backfill = DavRead {
        href: MIXED.into(),
        state: DavReadState::Read,
        complete: true,
        sync_token: "tok-2".into(),
        ctag: "ct-2".into(),
        changes: vec![DavChange { href: format!("{MIXED}shared.ics"), etag: "\"e-shared\"".into(), raw: Some(mixed_ics.into()), gone: false }],
        members: Some(vec![format!("{MIXED}shared.ics")]),
    };
    let res = apply(&mut s, id, None, vec![backfill]);
    assert_eq!(res["added"], 1);
    assert_eq!(s.mailbox.tasks.len(), 1);
    let col = s.mailbox.account(id).unwrap().dav.as_ref().unwrap().collections.iter().find(|c| c.href == MIXED).unwrap();
    assert!(col.tasks_synced);

    // Once tasks_synced is true, subsequent davRequest includes the event ETag in known.
    let ask2 = s.run("sync.davRequest", &json!({"account": id})).unwrap();
    let known2 = ask2["ask"]["collections"][0]["known"].as_array().unwrap();
    assert!(!known2.is_empty());
    assert_eq!(known2[0]["href"], format!("{MIXED}shared.ics"));
    assert_eq!(known2[0]["etag"], "\"e-shared\"");
}

#[test]
fn caldav_task_gone_does_not_mask_new_uid_at_same_url() {
    const TASKS: &str = "https://dav.example.org/cal/ada/tasks/";
    let (mut s, id) = session();

    let list = DavListing {
        calendars: vec![mailcraft_model::DavCalendar {
            href: TASKS.into(),
            name: "Tasks".into(),
            components: vec!["VTODO".into()],
            ..Default::default()
        }],
        complete: true,
        ..Default::default()
    };
    apply(&mut s, id, Some(list), vec![]);

    let url = format!("{TASKS}reused.ics");
    let read1 = DavRead {
        href: TASKS.into(),
        state: DavReadState::Read,
        complete: true,
        sync_token: "t1".into(),
        ctag: "c1".into(),
        changes: vec![DavChange { href: url.clone(), etag: "\"e1\"".into(), raw: Some(vtodo_ics("uid-old", "Old Todo")), gone: false }],
        members: Some(vec![url.clone()]),
    };
    let res1 = apply(&mut s, id, None, vec![read1]);
    assert_eq!(res1["added"], 1);
    let old_id = *s.mailbox.tasks.keys().next().unwrap();

    // Delete locally: TaskGone records both the resource URL and the UID.
    s.mailbox.remove_task(old_id).unwrap();
    assert!(s.mailbox.tasks.is_empty());
    assert_eq!(s.mailbox.task_gone.len(), 1);
    assert_eq!(s.mailbox.task_gone[0].uid, "uid-old");

    // Re-reading the same UID at the same URL stays suppressed.
    let read_same = DavRead {
        href: TASKS.into(),
        state: DavReadState::Read,
        complete: false,
        sync_token: "t1".into(),
        ctag: "c1".into(),
        changes: vec![DavChange { href: url.clone(), etag: "\"e1\"".into(), raw: Some(vtodo_ics("uid-old", "Old Todo")), gone: false }],
        members: None,
    };
    let res_same = apply(&mut s, id, None, vec![read_same]);
    assert_eq!(res_same["added"], 0);
    assert!(s.mailbox.tasks.is_empty());
    assert_eq!(s.mailbox.task_gone.len(), 1);

    // A new task with a different UID created at the same URL is NOT masked.
    let read_new = DavRead {
        href: TASKS.into(),
        state: DavReadState::Read,
        complete: true,
        sync_token: "t2".into(),
        ctag: "c2".into(),
        changes: vec![DavChange { href: url.clone(), etag: "\"e2\"".into(), raw: Some(vtodo_ics("uid-new", "New Todo")), gone: false }],
        members: Some(vec![url]),
    };
    let res_new = apply(&mut s, id, None, vec![read_new]);
    assert_eq!(res_new["added"], 1);
    let imported = s.mailbox.tasks.values().next().expect("new UID task must be imported");
    assert_eq!(imported.uid, "uid-new");
    assert_eq!(imported.title, "New Todo");
    assert!(s.mailbox.task_gone.is_empty(), "stale TaskGone for old UID should be cleared");
}

#[test]
fn caldav_mixed_calendar_backfill_progresses_across_two_passes() {
    const MIXED: &str = "https://dav.example.org/cal/ada/mixed/";
    let (mut s, id) = session();

    let listing = DavListing {
        calendars: vec![mailcraft_model::DavCalendar {
            href: MIXED.into(),
            name: "Mixed".into(),
            components: vec!["VEVENT".into(), "VTODO".into()],
            ..Default::default()
        }],
        complete: true,
        ..Default::default()
    };
    apply(&mut s, id, Some(listing), vec![]);

    // Seed two existing events (from before VTODO support) and one bare dav_seen resource.
    let ev1_ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:ev1\r\nDTSTART:20261101T100000Z\r\nDTEND:20261101T110000Z\r\nSUMMARY:Event 1\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let ev2_ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:ev2\r\nDTSTART:20261102T100000Z\r\nDTEND:20261102T110000Z\r\nSUMMARY:Event 2\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let ev1_href = format!("{MIXED}ev1.ics");
    let ev2_href = format!("{MIXED}ev2.ics");
    let todo_href = format!("{MIXED}todo.ics");
    apply(
        &mut s,
        id,
        None,
        vec![DavRead {
            href: MIXED.into(),
            state: DavReadState::Read,
            complete: true,
            sync_token: "old-tok".into(),
            ctag: "old-ctag".into(),
            changes: vec![
                DavChange { href: ev1_href.clone(), etag: "\"e1\"".into(), raw: Some(ev1_ics.into()), gone: false },
                DavChange { href: ev2_href.clone(), etag: "\"e2\"".into(), raw: Some(ev2_ics.into()), gone: false },
            ],
            members: Some(vec![ev1_href.clone(), ev2_href.clone()]),
        }],
    );
    // Simulate pre-VTODO state: tasks_synced is false, and todo_href is bare in dav_seen.
    {
        let col = s.mailbox.account_mut(id).unwrap().dav.as_mut().unwrap().collections.iter_mut().find(|c| c.href == MIXED).unwrap();
        col.tasks_synced = false;
    }
    let now = s.now();
    s.dav_seen
        .entry(id)
        .or_default()
        .insert(todo_href.clone(), crate::cmd::dav_sync::Seen { collection: MIXED.into(), etag: "\"et1\"".into(), at: now, bare: true });

    // Pass 1 ask: known is empty because nothing has been backfilled yet.
    let ask1 = s.run("sync.davRequest", &json!({"account": id})).unwrap();
    assert_eq!(ask1["ask"]["collections"][0]["syncToken"], "");
    assert!(ask1["ask"]["collections"][0]["known"].as_array().unwrap().is_empty());

    // Pass 1 read stops short (complete = false) after ingesting ev1 and ev2.
    apply(
        &mut s,
        id,
        None,
        vec![DavRead {
            href: MIXED.into(),
            state: DavReadState::Read,
            complete: false,
            sync_token: String::new(),
            ctag: String::new(),
            changes: vec![
                DavChange { href: ev1_href.clone(), etag: "\"e1\"".into(), raw: Some(ev1_ics.into()), gone: false },
                DavChange { href: ev2_href.clone(), etag: "\"e2\"".into(), raw: Some(ev2_ics.into()), gone: false },
            ],
            members: None,
        }],
    );
    assert!(!s.mailbox.account(id).unwrap().dav.as_ref().unwrap().collections[0].tasks_synced);

    // Pass 2 ask: ev1 and ev2 are now in `known` so Pass 2 skips them and progresses!
    let ask2 = s.run("sync.davRequest", &json!({"account": id})).unwrap();
    assert_eq!(ask2["ask"]["collections"][0]["syncToken"], "");
    let known2 = ask2["ask"]["collections"][0]["known"].as_array().unwrap();
    assert_eq!(known2.len(), 2, "Pass 1 resources must stay in known during multi-pass backfill");

    // Pass 2 completes with todo_href.
    let res2 = apply(
        &mut s,
        id,
        None,
        vec![DavRead {
            href: MIXED.into(),
            state: DavReadState::Read,
            complete: true,
            sync_token: "tok-done".into(),
            ctag: "ct-done".into(),
            changes: vec![DavChange { href: todo_href.clone(), etag: "\"et1\"".into(), raw: Some(vtodo_ics("u-todo", "Backfilled")), gone: false }],
            members: Some(vec![ev1_href, ev2_href, todo_href]),
        }],
    );
    assert_eq!(res2["added"], 1);
    let col = &s.mailbox.account(id).unwrap().dav.as_ref().unwrap().collections[0];
    assert!(col.tasks_synced);
    assert_eq!(col.sync_token, "tok-done");
    assert!(s.dav_task_backfill.get(&id).is_none_or(|b| b.is_empty()));
}

#[test]
fn caldav_tasks_refuse_edit_complete_delete_categorize_and_new() {
    const TASKS: &str = "https://dav.example.org/cal/ada/tasks/";
    let (mut s, id) = session();

    let listing = DavListing {
        calendars: vec![mailcraft_model::DavCalendar {
            href: "https://dav.example.org/cal/ada/cal/".into(),
            name: "Cal".into(),
            components: vec!["VEVENT".into()],
            ..Default::default()
        }],
        task_lists: vec![mailcraft_model::DavCalendar {
            href: TASKS.into(),
            name: "Tasks".into(),
            components: vec!["VTODO".into()],
            ..Default::default()
        }],
        complete: true,
        ..Default::default()
    };
    let read = DavRead {
        href: TASKS.into(),
        state: DavReadState::Read,
        complete: true,
        sync_token: "t1".into(),
        ctag: "c1".into(),
        changes: vec![DavChange { href: format!("{TASKS}t1.ics"), etag: "\"e1\"".into(), raw: Some(vtodo_ics("u1", "Read-only todo")), gone: false }],
        members: Some(vec![format!("{TASKS}t1.ics")]),
    };
    apply(&mut s, id, Some(listing), vec![read]);
    let tid = *s.mailbox.tasks.keys().next().unwrap();
    s.sel.task = Some(tid);

    for (cmd, params) in [
        ("tasks.edit", json!({"id": tid, "title": "Changed"})),
        ("tasks.complete", json!({"id": tid, "value": true})),
        ("tasks.delete", json!({"id": tid})),
        ("tasks.categorize", json!({"id": tid, "category": "Work", "value": true})),
    ] {
        let err = s.run(cmd, &params).unwrap_err().to_string();
        assert!(err.contains("read-only"), "{cmd} should say read-only, got: {err}");
        assert!((s.registry.get(cmd).unwrap().enabled)(&s).is_some(), "{cmd} should be disabled when CalDAV task selected");
    }
    assert!((s.registry.get("tasks.statusReport").unwrap().enabled)(&s).is_none(), "statusReport remains enabled");

    let new_err = s.run("tasks.new", &json!({"title": "New", "account": id})).unwrap_err().to_string();
    assert!(new_err.contains("read-only"), "got: {new_err}");
}

#[test]
fn caldav_tasks_enforce_text_budget_and_dedicated_counter() {
    const TASKS: &str = "https://dav.example.org/cal/ada/tasks/";
    let (mut s, id) = session();
    let listing = DavListing {
        calendars: vec![mailcraft_model::DavCalendar {
            href: "https://dav.example.org/cal/ada/cal/".into(),
            name: "Cal".into(),
            components: vec!["VEVENT".into()],
            ..Default::default()
        }],
        task_lists: vec![mailcraft_model::DavCalendar {
            href: TASKS.into(),
            name: "Tasks".into(),
            components: vec!["VTODO".into()],
            ..Default::default()
        }],
        complete: true,
        ..Default::default()
    };
    apply(&mut s, id, Some(listing), vec![]);

    // 1. Dedicated counter: even when MAX_TASKS local/Microsoft tasks exist, CalDAV still imports.
    for i in 0..mailcraft_model::remote_tasks::MAX_TASKS {
        s.mailbox.add_task(mailcraft_model::Task { title: format!("L{i}"), kept_here: true, ..Default::default() });
    }
    let small_read = DavRead {
        href: TASKS.into(),
        state: DavReadState::Read,
        complete: true,
        sync_token: "t1".into(),
        ctag: "c1".into(),
        changes: vec![DavChange { href: format!("{TASKS}t1.ics"), etag: "\"e1\"".into(), raw: Some(vtodo_ics("u1", "Small")), gone: false }],
        members: Some(vec![format!("{TASKS}t1.ics")]),
    };
    let res = apply(&mut s, id, None, vec![small_read]);
    assert_eq!(res["added"], 1, "CalDAV tasks use dedicated counter, not MAX_TASKS");
    let tid = s.mailbox.tasks.values().find(|t| t.origin.account == id).unwrap().id;
    assert!(s.mailbox.tasks[&tid].synced.is_none(), "read-only CalDAV task does not store synced copy");

    // 2. Text budget on update: fill account's Room with a large event, then grow the task note past MAX_ACCOUNT_TEXT.
    let cal_id = s.mailbox.calendars.iter().find(|c| c.origin.account == id).unwrap().id;
    s.mailbox
        .add_event(mailcraft_model::Event {
            calendar: cal_id,
            title: "Huge".into(),
            description: "x".repeat(mailcraft_model::dav_down::MAX_ACCOUNT_TEXT - 500),
            origin: mailcraft_model::Origin { account: id, id: "https://dav.example.org/cal/ada/cal/big.ics".into(), ..Default::default() },
            ..Default::default()
        })
        .unwrap();

    let big_note = "n".repeat(1_000);
    let big_ics = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTODO\r\nUID:u1\r\nSUMMARY:Small\r\nDESCRIPTION:{big_note}\r\nEND:VTODO\r\nEND:VCALENDAR\r\n"
    );
    let update_over = DavRead {
        href: TASKS.into(),
        state: DavReadState::Read,
        complete: true,
        sync_token: "t2".into(),
        ctag: "c2".into(),
        changes: vec![DavChange { href: format!("{TASKS}t1.ics"), etag: "\"e2\"".into(), raw: Some(big_ics), gone: false }],
        members: Some(vec![format!("{TASKS}t1.ics")]),
    };
    let res_up = apply(&mut s, id, None, vec![update_over]);
    assert_eq!(res_up["problem"], "full");
    assert_eq!(res_up["updated"], 0);
    assert_eq!(s.mailbox.tasks[&tid].notes, "");
    assert_eq!(s.mailbox.account(id).unwrap().dav.as_ref().unwrap().collections.iter().find(|c| c.href == TASKS).unwrap().sync_token, "t1");

    // 3. Text budget on add: adding a new task that exceeds MAX_ACCOUNT_TEXT is skipped.
    let add_over_ics = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTODO\r\nUID:u2\r\nSUMMARY:TooBig\r\nDESCRIPTION:{big_note}\r\nEND:VTODO\r\nEND:VCALENDAR\r\n"
    );
    let add_over = DavRead {
        href: TASKS.into(),
        state: DavReadState::Read,
        complete: true,
        sync_token: "t2".into(),
        ctag: "c2".into(),
        changes: vec![DavChange { href: format!("{TASKS}t2.ics"), etag: "\"e3\"".into(), raw: Some(add_over_ics), gone: false }],
        members: None,
    };
    let res_add = apply(&mut s, id, None, vec![add_over]);
    assert_eq!(res_add["problem"], "full");
    assert_eq!(res_add["added"], 0);
}

#[test]
fn caldav_task_gone_snapshot_updated_in_same_read() {
    const TASKS: &str = "https://dav.example.org/cal/ada/tasks/";
    let (mut s, id) = session();
    let listing = DavListing {
        calendars: vec![mailcraft_model::DavCalendar {
            href: "https://dav.example.org/cal/ada/cal/".into(),
            name: "Cal".into(),
            components: vec!["VEVENT".into()],
            ..Default::default()
        }],
        task_lists: vec![mailcraft_model::DavCalendar {
            href: TASKS.into(),
            name: "Tasks".into(),
            components: vec!["VTODO".into()],
            ..Default::default()
        }],
        complete: true,
        ..Default::default()
    };
    apply(&mut s, id, Some(listing), vec![]);
    let href = format!("{TASKS}t1.ics");
    s.mailbox.task_gone.push(mailcraft_model::TaskGone { account: id, id: href.clone(), list: TASKS.into(), uid: "u-old".into() });

    let read = DavRead {
        href: TASKS.into(),
        state: DavReadState::Read,
        complete: true,
        sync_token: "t1".into(),
        ctag: "c1".into(),
        changes: vec![
            DavChange { href: href.clone(), etag: String::new(), raw: None, gone: true },
            DavChange { href: href.clone(), etag: "\"e2\"".into(), raw: Some(vtodo_ics("u-old", "Recreated")), gone: false },
        ],
        members: Some(vec![href]),
    };
    let res = apply(&mut s, id, None, vec![read]);
    assert_eq!(res["added"], 1, "tombstone cleared earlier in same read must not block recreated task");
    assert!(s.mailbox.task_gone.is_empty());
}

#[test]
fn caldav_recurring_vtodo_overrides_partitioned_and_tidied() {
    const TASKS: &str = "https://dav.example.org/cal/ada/tasks/";
    let (mut s, id) = session();
    let listing = DavListing {
        calendars: vec![mailcraft_model::DavCalendar {
            href: "https://dav.example.org/cal/ada/cal/".into(),
            name: "Cal".into(),
            components: vec!["VEVENT".into()],
            ..Default::default()
        }],
        task_lists: vec![mailcraft_model::DavCalendar {
            href: TASKS.into(),
            name: "Tasks".into(),
            components: vec!["VTODO".into()],
            ..Default::default()
        }],
        complete: true,
        ..Default::default()
    };
    let href = format!("{TASKS}rec.ics");
    // Put overrides BEFORE master and include a control char in UID to verify tidy_task runs before keying.
    let ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n\
        BEGIN:VTODO\r\nUID:rec\x07-1\r\nRECURRENCE-ID:20261012T140000\r\nSUMMARY:Override 1\r\nEND:VTODO\r\n\
        BEGIN:VTODO\r\nUID:rec\x07-1\r\nRECURRENCE-ID:20261013T140000\r\nSUMMARY:Override 2\r\nEND:VTODO\r\n\
        BEGIN:VTODO\r\nUID:rec\x07-1\r\nSUMMARY:Master\r\nEND:VTODO\r\n\
        END:VCALENDAR\r\n";
    let read = DavRead {
        href: TASKS.into(),
        state: DavReadState::Read,
        complete: true,
        sync_token: "t1".into(),
        ctag: "c1".into(),
        changes: vec![DavChange { href: href.clone(), etag: "\"e1\"".into(), raw: Some(ics.into()), gone: false }],
        members: Some(vec![href.clone()]),
    };
    let res = apply(&mut s, id, Some(listing), vec![read]);
    assert_eq!(res["added"], 3);
    let master = s.mailbox.tasks.values().find(|t| t.origin.id == href).unwrap();
    assert_eq!(master.title, "Master");
    assert_eq!(master.uid, "rec-1");
    assert!(s.mailbox.tasks.values().any(|t| t.origin.id == format!("{href}#rec-1#20261012T140000") && t.title == "Override 1"));
    assert!(s.mailbox.tasks.values().any(|t| t.origin.id == format!("{href}#rec-1#20261013T140000") && t.title == "Override 2"));
}

#[test]
fn caldav_take_listing_cleans_task_gone_when_list_disappears() {
    const LIST_A: &str = "https://dav.example.org/cal/ada/a/";
    let (mut s, id) = session();
    let listing = DavListing {
        task_lists: vec![mailcraft_model::DavCalendar {
            href: LIST_A.into(),
            name: "A".into(),
            components: vec!["VTODO".into()],
            ..Default::default()
        }],
        complete: true,
        ..Default::default()
    };
    apply(&mut s, id, Some(listing), vec![]);
    s.mailbox.task_gone.push(mailcraft_model::TaskGone { account: id, id: format!("{LIST_A}t1.ics"), list: LIST_A.into(), uid: "u1".into() });
    // Whole listing without LIST_A removes it and cleans up task_gone.
    apply(&mut s, id, Some(DavListing { complete: true, ..Default::default() }), vec![]);
    assert!(s.mailbox.task_gone.is_empty());
}

#[test]
fn caldav_raw_doc_does_not_evict_events_and_drops_when_empty() {
    const TASKS: &str = "https://dav.example.org/cal/ada/tasks/";
    let (mut s, id) = session();
    let dir = std::env::temp_dir().join(format!("mc-dav-vtodo-raw-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join("mailbox.json");
    s.path = Some(file.clone());

    let listing = DavListing {
        calendars: vec![mailcraft_model::DavCalendar {
            href: "https://dav.example.org/cal/ada/cal/".into(),
            name: "Cal".into(),
            components: vec!["VEVENT".into()],
            ..Default::default()
        }],
        task_lists: vec![mailcraft_model::DavCalendar {
            href: TASKS.into(),
            name: "Tasks".into(),
            components: vec!["VTODO".into()],
            ..Default::default()
        }],
        complete: true,
        ..Default::default()
    };
    let href = format!("{TASKS}t1.ics");
    apply(
        &mut s,
        id,
        Some(listing),
        vec![DavRead {
            href: TASKS.into(),
            state: DavReadState::Read,
            complete: true,
            sync_token: "t1".into(),
            ctag: "c1".into(),
            changes: vec![DavChange { href: href.clone(), etag: "\"e1\"".into(), raw: Some(vtodo_ics("u1", "Todo")), gone: false }],
            members: Some(vec![href.clone()]),
        }],
    );
    assert!(crate::dav_raw::has(&file, id, &href));

    // When resource becomes empty of VTODO, store.drop_one removes the cached raw doc.
    let empty_ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nEND:VCALENDAR\r\n";
    apply(
        &mut s,
        id,
        None,
        vec![DavRead {
            href: TASKS.into(),
            state: DavReadState::Read,
            complete: true,
            sync_token: "t2".into(),
            ctag: "c2".into(),
            changes: vec![DavChange { href: href.clone(), etag: "\"e2\"".into(), raw: Some(empty_ics.into()), gone: false }],
            members: Some(vec![href.clone()]),
        }],
    );
    assert!(!crate::dav_raw::has(&file, id, &href));

    // Task-only raw doc (end = i64::MIN) must not evict an event doc when Store is full.
    let mut store = crate::dav_raw::Store::open(&file, id);
    let ev_href = "https://dav.example.org/cal/ada/cal/ev.ics";
    let half = "x".repeat(mailcraft_model::dav_down::MAX_RAW);
    // Fill store up to MAX_ACCOUNT_RAW with event docs.
    let count = (mailcraft_model::dav_down::MAX_ACCOUNT_RAW as usize) / mailcraft_model::dav_down::MAX_RAW;
    let mut ends = std::collections::HashMap::new();
    for i in 0..count {
        let h = format!("{ev_href}{i}");
        ends.insert(crate::dav_raw::name_of(&h), 1_000_000i64);
        assert!(store.keep(&h, &half, 1_000_000, &|| ends.clone()));
    }
    assert!(!store.keep(&href, &half, i64::MIN, &|| ends.clone()), "task-only doc must not evict finite-end event docs");
    drop(store);
    crate::dav_raw::settle();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn active_task_list_distinguishes_same_href_by_account_and_list_is_pure() {
    const SHARED_HREF: &str = "https://dav.example.org/shared/tasks/";
    let (mut s, id1) = session();
    let id2 = s.mailbox.add_account(mailcraft_model::Account {
        kind: mailcraft_model::AccountKind::Imap,
        dav: Some(mailcraft_model::DavServer {
            calendar_homes: vec!["https://dav.example.org/b/".into()],
            collections: vec![mailcraft_model::DavCollectionState {
                href: SHARED_HREF.into(),
                name: "B".into(),
                components: vec!["VTODO".into()],
                ..Default::default()
            }],
            ..Default::default()
        }),
        ..Default::default()
    });
    s.mailbox.account_mut(id2).unwrap().name.clear();
    apply(
        &mut s,
        id1,
        Some(DavListing {
            task_lists: vec![mailcraft_model::DavCalendar {
                href: SHARED_HREF.into(),
                name: "A".into(),
                components: vec!["VTODO".into()],
                ..Default::default()
            }],
            complete: true,
            ..Default::default()
        }),
        vec![DavRead {
            href: SHARED_HREF.into(),
            state: DavReadState::Read,
            complete: true,
            sync_token: "t1".into(),
            ctag: "c1".into(),
            changes: vec![DavChange {
                href: format!("{SHARED_HREF}a.ics"),
                etag: "\"e1\"".into(),
                raw: Some(vtodo_ics("ua", "Task A")),
                gone: false,
            }],
            members: Some(vec![format!("{SHARED_HREF}a.ics")]),
        }],
    );
    s.mailbox.add_task(mailcraft_model::Task {
        title: "Task B".into(),
        origin: mailcraft_model::Origin { account: id2, id: format!("{SHARED_HREF}b.ics"), ..Default::default() },
        list: SHARED_HREF.into(),
        ..Default::default()
    });

    s.run("view.taskList", &json!({"value": SHARED_HREF, "account": id1})).unwrap();
    // Omitting "account" uses the active view's task_list + task_list_account.
    let listed_default = s.run("tasks.list", &json!({"filter": "all"})).unwrap();
    let tasks_default = listed_default["tasks"].as_array().unwrap();
    assert_eq!(tasks_default.len(), 1);
    assert_eq!(tasks_default[0]["title"], "Task A");
    assert_eq!(tasks_default[0]["keptAt"], "ada@example.org");

    // Explicit "account": "all" ignores s.view.task_list and returns all tasks.
    let listed_all = s.run("tasks.list", &json!({"account": "all", "filter": "all"})).unwrap();
    let all_tasks = listed_all["tasks"].as_array().unwrap();
    assert_eq!(all_tasks.len(), 2);
    assert_eq!(all_tasks.iter().find(|t| t["title"] == "Task B").unwrap()["keptAt"], "dav.example.org");

    // tasks.list is .pure(): even when task_list points to an unknown href, it does not mutate s.view.
    s.view.task_list = Some("https://dav.example.org/gone/".into());
    s.view.task_list_account = Some(id1);
    let _ = s.run("tasks.list", &json!({"filter": "all"})).unwrap();
    assert_eq!(s.view.task_list.as_deref(), Some("https://dav.example.org/gone/"));
    assert_eq!(s.view.task_list_account, Some(id1));
}

#[test]
fn hybrid_microsoft_and_caldav_account_does_not_count_graph_tasks_against_dav_cap() {
    const TASKS: &str = "https://dav.example.org/cal/ada/tasks/";
    const CAL: &str = "https://dav.example.org/cal/ada/cal/";
    let (mut s, id) = session();
    // Make the account a Microsoft account too (hybrid Microsoft To Do + CalDAV).
    s.mailbox.account_mut(id).unwrap().kind = mailcraft_model::AccountKind::Microsoft;
    for i in 0..mailcraft_model::remote_tasks::MAX_TASKS {
        s.mailbox.add_task(mailcraft_model::Task {
            title: format!("Graph {i}"),
            origin: mailcraft_model::Origin { account: id, id: format!("graph-id-{i}"), ..Default::default() },
            list: "graph-list-id".into(),
            ..Default::default()
        });
    }
    let listing = DavListing {
        calendars: vec![mailcraft_model::DavCalendar {
            href: CAL.into(),
            name: "Cal".into(),
            components: vec!["VEVENT".into()],
            ..Default::default()
        }],
        task_lists: vec![mailcraft_model::DavCalendar {
            href: TASKS.into(),
            name: "Tasks".into(),
            components: vec!["VTODO".into()],
            ..Default::default()
        }],
        complete: true,
        ..Default::default()
    };
    let res = apply(
        &mut s,
        id,
        Some(listing),
        vec![
            DavRead {
                href: CAL.into(),
                state: DavReadState::Read,
                complete: true,
                sync_token: "ct1".into(),
                ctag: "cc1".into(),
                changes: vec![DavChange {
                    href: format!("{CAL}e1.ics"),
                    etag: "\"ee1\"".into(),
                    raw: Some(event("ev-h1", 2, "Hybrid Ev")),
                    gone: false,
                }],
                members: Some(vec![format!("{CAL}e1.ics")]),
            },
            DavRead {
                href: TASKS.into(),
                state: DavReadState::Read,
                complete: true,
                sync_token: "tt1".into(),
                ctag: "tc1".into(),
                changes: vec![DavChange {
                    href: format!("{TASKS}t1.ics"),
                    etag: "\"et1\"".into(),
                    raw: Some(vtodo_ics("ut-h1", "Hybrid Todo")),
                    gone: false,
                }],
                members: Some(vec![format!("{TASKS}t1.ics")]),
            },
        ],
    );
    assert_eq!(res["added"], 2);
    assert_eq!(res["problem"], "none");
}

#[test]
fn caldav_backfill_handles_etagless_unreadable_transitions_and_cap() {
    const MIXED: &str = "https://dav.example.org/cal/ada/mixed/";
    const OTHER: &str = "https://dav.example.org/cal/ada/other/";
    let (mut s, id) = session();

    // 1. Transition event-only -> mixed resets tasks_synced = false; mixed -> event-only cleans backfill.
    let ev_only = DavListing {
        calendars: vec![
            mailcraft_model::DavCalendar { href: MIXED.into(), name: "Mixed".into(), components: vec!["VEVENT".into()], ..Default::default() },
            mailcraft_model::DavCalendar {
                href: OTHER.into(),
                name: "Other".into(),
                components: vec!["VEVENT".into(), "VTODO".into()],
                ..Default::default()
            },
        ],
        complete: true,
        ..Default::default()
    };
    apply(&mut s, id, Some(ev_only), vec![]);
    {
        let col = s.mailbox.account_mut(id).unwrap().dav.as_mut().unwrap().collections.iter_mut().find(|c| c.href == MIXED).unwrap();
        col.tasks_synced = true;
    }
    let now_mixed = DavListing {
        calendars: vec![
            mailcraft_model::DavCalendar {
                href: MIXED.into(),
                name: "Mixed".into(),
                components: vec!["VEVENT".into(), "VTODO".into()],
                ..Default::default()
            },
            mailcraft_model::DavCalendar {
                href: OTHER.into(),
                name: "Other".into(),
                components: vec!["VEVENT".into(), "VTODO".into()],
                ..Default::default()
            },
        ],
        complete: true,
        ..Default::default()
    };
    apply(&mut s, id, Some(now_mixed), vec![]);
    assert!(!s.mailbox.account(id).unwrap().dav.as_ref().unwrap().collections.iter().find(|c| c.href == MIXED).unwrap().tasks_synced);

    // 2. ETag-less and unreadable (bare) resources are recorded in dav_task_backfill so Pass 2 includes them in known.
    let no_etag_ev = format!("{MIXED}no-etag.ics");
    let bad_href = format!("{MIXED}bad.ics");
    let todo_href = format!("{MIXED}todo.ics");
    apply(
        &mut s,
        id,
        None,
        vec![DavRead {
            href: MIXED.into(),
            state: DavReadState::Read,
            complete: false,
            sync_token: String::new(),
            ctag: String::new(),
            changes: vec![
                DavChange { href: no_etag_ev.clone(), etag: String::new(), raw: Some(event("ev-no-etag", 2, "No Etag")), gone: false },
                DavChange { href: bad_href.clone(), etag: "\"bad\"".into(), raw: Some("not-ical".into()), gone: false },
            ],
            members: None,
        }],
    );
    let ask = s.run("sync.davRequest", &json!({"account": id})).unwrap();
    let mixed_ask = ask["ask"]["collections"].as_array().unwrap().iter().find(|c| c["href"] == MIXED).unwrap();
    let known_hrefs: Vec<&str> = mixed_ask["known"].as_array().unwrap().iter().filter_map(|k| k["href"].as_str()).collect();
    assert!(known_hrefs.contains(&no_etag_ev.as_str()), "ETag-less resource must stay in known during backfill");
    assert!(known_hrefs.contains(&bad_href.as_str()), "unreadable/bare resource must stay in known during backfill");

    // 3. read.members prunes absent entries from dav_task_backfill.
    apply(
        &mut s,
        id,
        None,
        vec![DavRead {
            href: MIXED.into(),
            state: DavReadState::Read,
            complete: false,
            sync_token: String::new(),
            ctag: String::new(),
            changes: vec![DavChange { href: todo_href.clone(), etag: "\"t1\"".into(), raw: Some(vtodo_ics("u-t1", "T1")), gone: false }],
            members: Some(vec![todo_href.clone()]),
        }],
    );
    let bf = s.dav_task_backfill.get(&id).and_then(|b| b.get(MIXED)).unwrap();
    assert!(!bf.contains_key(&no_etag_ev));
    assert!(bf.contains_key(&todo_href));

    // 4. forget_account with some_stay == true cleans removed collection's backfill.
    crate::cmd::dav_sync::forget_account(&mut s, id, &[MIXED.into()]);
    assert!(!s.dav_task_backfill.get(&id).is_some_and(|b| b.contains_key(MIXED)));
}

#[test]
fn caldav_mixed_resource_partly_clears_both_event_and_task_change_keys() {
    const MIXED: &str = "https://dav.example.org/cal/ada/mixed/";
    let (mut s, id) = session();
    let listing = DavListing {
        calendars: vec![mailcraft_model::DavCalendar {
            href: MIXED.into(),
            name: "Mixed".into(),
            components: vec!["VEVENT".into(), "VTODO".into()],
            ..Default::default()
        }],
        complete: true,
        ..Default::default()
    };
    apply(&mut s, id, Some(listing), vec![]);
    let cal_id = s.mailbox.calendars.iter().find(|c| c.origin.account == id).unwrap().id;
    // Fill Room almost to MAX_ACCOUNT_TEXT so the VEVENT (large) fails while VTODO (small) succeeds, or vice versa.
    s.mailbox
        .add_event(mailcraft_model::Event {
            calendar: cal_id,
            title: "Filler".into(),
            description: "x".repeat(mailcraft_model::dav_down::MAX_ACCOUNT_TEXT - 400),
            origin: mailcraft_model::Origin { account: id, id: format!("{MIXED}filler.ics"), change_key: "\"ef\"".into(), ..Default::default() },
            ..Default::default()
        })
        .unwrap();

    // Direction A: VTODO fits, VEVENT exceeds MAX_ACCOUNT_TEXT -> partly in take_read clears task.origin.change_key too!
    let href_a = format!("{MIXED}a.ics");
    let big_desc = "y".repeat(600);
    let ics_a = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n\
        BEGIN:VTODO\r\nUID:ta\r\nSUMMARY:Small Todo\r\nEND:VTODO\r\n\
        BEGIN:VEVENT\r\nUID:ea\r\nDTSTART:20261102T100000Z\r\nDTEND:20261102T110000Z\r\nSUMMARY:Big Ev\r\nDESCRIPTION:{big_desc}\r\nEND:VEVENT\r\n\
        END:VCALENDAR\r\n"
    );
    apply(
        &mut s,
        id,
        None,
        vec![DavRead {
            href: MIXED.into(),
            state: DavReadState::Read,
            complete: true,
            sync_token: "t1".into(),
            ctag: "c1".into(),
            changes: vec![DavChange { href: href_a.clone(), etag: "\"ea\"".into(), raw: Some(ics_a), gone: false }],
            members: None,
        }],
    );
    let ta = s.mailbox.tasks.values().find(|t| t.uid == "ta").unwrap();
    assert_eq!(ta.origin.change_key, "", "task change_key must be cleared when VEVENT failed on same resource");

    // Direction B: VEVENT fits, VTODO exceeds MAX_ACCOUNT_TEXT -> partly in take_tasks_read clears event.origin.change_key too!
    let href_b = format!("{MIXED}b.ics");
    let big_note = "z".repeat(600);
    let ics_b = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n\
        BEGIN:VEVENT\r\nUID:eb\r\nDTSTART:20261103T100000Z\r\nDTEND:20261103T110000Z\r\nSUMMARY:Ok\r\nEND:VEVENT\r\n\
        BEGIN:VTODO\r\nUID:tb\r\nSUMMARY:Big Todo\r\nDESCRIPTION:{big_note}\r\nEND:VTODO\r\n\
        END:VCALENDAR\r\n"
    );
    apply(
        &mut s,
        id,
        None,
        vec![DavRead {
            href: MIXED.into(),
            state: DavReadState::Read,
            complete: true,
            sync_token: "t1".into(),
            ctag: "c1".into(),
            changes: vec![DavChange { href: href_b.clone(), etag: "\"eb\"".into(), raw: Some(ics_b), gone: false }],
            members: None,
        }],
    );
    let eb = s.mailbox.events.values().find(|e| e.uid == "eb").unwrap();
    assert_eq!(eb.origin.change_key, "", "event change_key must be cleared when VTODO failed on same resource");
}

#[test]
fn caldav_task_update_that_shrinks_text_succeeds_even_over_budget() {
    const TASKS: &str = "https://dav.example.org/cal/ada/tasks/";
    let (mut s, id) = session();
    apply(
        &mut s,
        id,
        Some(DavListing {
            task_lists: vec![mailcraft_model::DavCalendar {
                href: TASKS.into(),
                name: "Tasks".into(),
                components: vec!["VTODO".into()],
                ..Default::default()
            }],
            complete: true,
            ..Default::default()
        }),
        vec![],
    );
    let href = format!("{TASKS}t1.ics");
    // Simulate legacy task with large `synced` pushing room.text > MAX_ACCOUNT_TEXT.
    let mut old_task = mailcraft_model::Task {
        title: "Old".into(),
        notes: "n".repeat(1_000),
        uid: "u1".into(),
        list: TASKS.into(),
        origin: mailcraft_model::Origin { account: id, id: href.clone(), change_key: "\"e1\"".into(), ..Default::default() },
        ..Default::default()
    };
    old_task.synced = Some(old_task.fields());
    let tid = s.mailbox.add_task(old_task);
    s.mailbox.add_task(mailcraft_model::Task {
        title: "OverBudget".into(),
        notes: "x".repeat(mailcraft_model::dav_down::MAX_ACCOUNT_TEXT),
        uid: "u-big".into(),
        list: TASKS.into(),
        origin: mailcraft_model::Origin { account: id, id: format!("{TASKS}big.ics"), change_key: "\"eb\"".into(), ..Default::default() },
        ..Default::default()
    });

    let res = apply(
        &mut s,
        id,
        None,
        vec![DavRead {
            href: TASKS.into(),
            state: DavReadState::Read,
            complete: true,
            sync_token: "t2".into(),
            ctag: "c2".into(),
            changes: vec![DavChange { href, etag: "\"e2\"".into(), raw: Some(vtodo_ics("u1", "Shrunk")), gone: false }],
            members: None,
        }],
    );
    assert_eq!(res["updated"], 1);
    assert_eq!(s.mailbox.tasks[&tid].title, "Shrunk");
    assert!(s.mailbox.tasks[&tid].synced.is_none());
}

#[test]
fn caldav_uid_change_replaces_task_and_multi_vtodo_task_gone_and_hash_uid() {
    const TASKS: &str = "https://dav.example.org/cal/ada/tasks/";
    let (mut s, id) = session();
    apply(
        &mut s,
        id,
        Some(DavListing {
            task_lists: vec![mailcraft_model::DavCalendar {
                href: TASKS.into(),
                name: "Tasks".into(),
                components: vec!["VTODO".into()],
                ..Default::default()
            }],
            complete: true,
            ..Default::default()
        }),
        vec![],
    );
    let href = format!("{TASKS}t1.ics");
    apply(
        &mut s,
        id,
        None,
        vec![DavRead {
            href: TASKS.into(),
            state: DavReadState::Read,
            complete: true,
            sync_token: "t1".into(),
            ctag: "c1".into(),
            changes: vec![DavChange { href: href.clone(), etag: "\"e1\"".into(), raw: Some(vtodo_ics("u-first", "First")), gone: false }],
            members: Some(vec![href.clone()]),
        }],
    );
    let first_id = s.mailbox.tasks.values().find(|t| t.origin.id == href).unwrap().id;
    s.mailbox.task_mut(first_id).unwrap().kept_here = true;

    // UID changes at same URL -> new task ID, does not carry kept_here.
    apply(
        &mut s,
        id,
        None,
        vec![DavRead {
            href: TASKS.into(),
            state: DavReadState::Read,
            complete: true,
            sync_token: "t2".into(),
            ctag: "c2".into(),
            changes: vec![DavChange { href: href.clone(), etag: "\"e2\"".into(), raw: Some(vtodo_ics("u-second", "Second")), gone: false }],
            members: Some(vec![href.clone()]),
        }],
    );
    assert!(s.mailbox.task(first_id).is_none(), "old task must be removed when UID changes");
    let second = s.mailbox.tasks.values().find(|t| t.origin.id == href).unwrap();
    assert_eq!(second.uid, "u-second");
    assert!(!second.kept_here);

    // Multi-VTODO resource: 2nd VTODO has TaskGone with uid "u-gone2"; 1st VTODO is removed from server -> 2nd shifts to n==0 (key=href) and stays suppressed!
    let multi_href = format!("{TASKS}multi.ics");
    s.mailbox.task_gone.push(mailcraft_model::TaskGone {
        account: id,
        id: format!("{multi_href}#u-gone2"),
        list: TASKS.into(),
        uid: "u-gone2".into(),
    });
    let res_multi = apply(
        &mut s,
        id,
        None,
        vec![DavRead {
            href: TASKS.into(),
            state: DavReadState::Read,
            complete: true,
            sync_token: "t3".into(),
            ctag: "c3".into(),
            changes: vec![DavChange {
                href: multi_href.clone(),
                etag: "\"e3\"".into(),
                raw: Some(vtodo_ics("u-gone2", "Should stay suppressed")),
                gone: false,
            }],
            members: Some(vec![href, multi_href]),
        }],
    );
    assert_eq!(res_multi["added"], 0, "TaskGone must match by UID within resource even when shifted to key=href");

    // UID containing `#` with RECURRENCE-ID uses rsplit_once('#').
    let hash_href = format!("{TASKS}hash.ics");
    let hash_ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n\
        BEGIN:VTODO\r\nUID:proj#1\r\nRECURRENCE-ID:20261012T140000\r\nSUMMARY:Hash Override\r\nEND:VTODO\r\n\
        BEGIN:VTODO\r\nUID:proj#1\r\nSUMMARY:Hash Master\r\nEND:VTODO\r\n\
        END:VCALENDAR\r\n";
    let res_hash = apply(
        &mut s,
        id,
        None,
        vec![DavRead {
            href: TASKS.into(),
            state: DavReadState::Read,
            complete: true,
            sync_token: "t4".into(),
            ctag: "c4".into(),
            changes: vec![DavChange { href: hash_href.clone(), etag: "\"e4\"".into(), raw: Some(hash_ics.into()), gone: false }],
            members: None,
        }],
    );
    assert_eq!(res_hash["added"], 2);
    assert_eq!(s.mailbox.tasks.values().find(|t| t.origin.id == hash_href).unwrap().title, "Hash Master");
}

#[test]
fn caldav_mixed_calendar_keeps_raw_doc_for_vtodo_without_vevent_and_drops_when_swept() {
    const MIXED: &str = "https://dav.example.org/cal/ada/mixed/";
    let (mut s, id) = session();
    let dir = std::env::temp_dir().join(format!("mc-dav-mixed-raw-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join("mailbox.json");
    s.path = Some(file.clone());

    let href = format!("{MIXED}todo-only.ics");
    apply(
        &mut s,
        id,
        Some(DavListing {
            calendars: vec![mailcraft_model::DavCalendar {
                href: MIXED.into(),
                name: "Mixed".into(),
                components: vec!["VEVENT".into(), "VTODO".into()],
                ..Default::default()
            }],
            complete: true,
            ..Default::default()
        }),
        vec![DavRead {
            href: MIXED.into(),
            state: DavReadState::Read,
            complete: true,
            sync_token: "t1".into(),
            ctag: "c1".into(),
            changes: vec![DavChange { href: href.clone(), etag: "\"e1\"".into(), raw: Some(vtodo_ics("u1", "Mixed VTODO")), gone: false }],
            members: Some(vec![href.clone()]),
        }],
    );
    assert!(crate::dav_raw::has(&file, id, &href), "raw doc must be kept for VTODO-only resource in mixed calendar");

    // Sweep when removed from members.
    apply(
        &mut s,
        id,
        None,
        vec![DavRead {
            href: MIXED.into(),
            state: DavReadState::Read,
            complete: true,
            sync_token: "t2".into(),
            ctag: "c2".into(),
            changes: vec![],
            members: Some(vec![]),
        }],
    );
    assert!(!crate::dav_raw::has(&file, id, &href), "raw doc must be dropped when swept from members");
    crate::dav_raw::settle();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn category_rename_and_remove_do_not_mutate_caldav_tasks() {
    const TASKS: &str = "https://dav.example.org/cal/ada/tasks/";
    let (mut s, id) = session();
    let dav_task = s.mailbox.add_task(mailcraft_model::Task {
        title: "DAV Task".into(),
        categories: vec!["Work".into()],
        origin: mailcraft_model::Origin { account: id, id: format!("{TASKS}t1.ics"), ..Default::default() },
        list: TASKS.into(),
        ..Default::default()
    });
    let local_task = s.mailbox.add_task(mailcraft_model::Task {
        title: "Local Task".into(),
        origin: mailcraft_model::Origin { account: id, ..Default::default() },
        ..Default::default()
    });
    s.run("tasks.categorize", &json!({"id": local_task, "category": "Work", "value": true})).unwrap();
    s.run("category.rename", &json!({"account": id, "from": "Work", "to": "Office"})).unwrap();
    assert_eq!(s.mailbox.tasks[&local_task].categories, vec!["Office"]);
    assert_eq!(s.mailbox.tasks[&dav_task].categories, vec!["Work"], "CalDAV task categories must not be renamed");

    s.run("category.remove", &json!({"account": id, "name": "Office"})).unwrap();
    assert!(s.mailbox.tasks[&local_task].categories.is_empty());
    assert_eq!(s.mailbox.tasks[&dav_task].categories, vec!["Work"], "CalDAV task categories must not be removed");
}

#[test]
fn agent_check_refuses_caldav_task_delete_and_view_task_list_prefers_shown_account() {
    const SHARED_HREF: &str = "https://dav.example.org/shared/tasks/";
    let (mut s, id1) = session();
    let id2 = s.mailbox.add_account(mailcraft_model::Account {
        kind: mailcraft_model::AccountKind::Imap,
        dav: Some(mailcraft_model::DavServer {
            calendar_homes: vec!["https://dav.example.org/b/".into()],
            collections: vec![mailcraft_model::DavCollectionState {
                href: SHARED_HREF.into(),
                name: "B".into(),
                components: vec!["VTODO".into()],
                ..Default::default()
            }],
            ..Default::default()
        }),
        ..Default::default()
    });
    s.mailbox.account_mut(id2).unwrap().name.clear();
    apply(
        &mut s,
        id1,
        Some(DavListing {
            task_lists: vec![mailcraft_model::DavCalendar {
                href: SHARED_HREF.into(),
                name: "A".into(),
                components: vec!["VTODO".into()],
                ..Default::default()
            }],
            complete: true,
            ..Default::default()
        }),
        vec![],
    );
    let dav_task = s.mailbox.add_task(mailcraft_model::Task {
        title: "DAV Task".into(),
        origin: mailcraft_model::Origin { account: id1, id: format!("{SHARED_HREF}t1.ics"), ..Default::default() },
        list: SHARED_HREF.into(),
        ..Default::default()
    });

    let verdict = crate::agent::check(&s, "tasks.delete", &json!({"id": dav_task}), &crate::agent::Class::ALL);
    assert!(matches!(verdict, crate::agent::Verdict::Refuse(ref msg) if msg.contains("read-only")), "got: {verdict:?}");

    // view.taskList without "account" prefers s.view.task_account (id2) over id1.
    s.view.task_account = mailcraft_model::AccountChoice::Account(id2);
    s.run("view.taskList", &json!({"value": SHARED_HREF})).unwrap();
    assert_eq!(s.view.task_list_account, Some(id2));
}

#[test]
fn caldav_mixed_to_event_only_to_mixed_cleans_tasks_and_backfills_again() {
    const MIXED: &str = "https://dav.example.org/cal/ada/mixed/";
    let (mut s, id) = session();
    let href = format!("{MIXED}t1.ics");
    apply(
        &mut s,
        id,
        Some(DavListing {
            calendars: vec![mailcraft_model::DavCalendar {
                href: MIXED.into(),
                name: "Mixed".into(),
                components: vec!["VEVENT".into(), "VTODO".into()],
                ..Default::default()
            }],
            complete: true,
            ..Default::default()
        }),
        vec![DavRead {
            href: MIXED.into(),
            state: DavReadState::Read,
            complete: true,
            sync_token: "t1".into(),
            ctag: "c1".into(),
            changes: vec![DavChange { href: href.clone(), etag: "\"e1\"".into(), raw: Some(vtodo_ics("u1", "Mixed Todo")), gone: false }],
            members: Some(vec![href]),
        }],
    );
    s.mailbox.task_gone.push(mailcraft_model::TaskGone { account: id, id: format!("{MIXED}g.ics"), list: MIXED.into(), uid: "ug".into() });
    s.dav_task_backfill.entry(id).or_default().entry(MIXED.into()).or_default().insert(format!("{MIXED}bf.ics"), "\"ebf\"".into());
    s.run("view.taskList", &json!({"value": MIXED, "account": id})).unwrap();

    // Transition mixed -> VEVENT-only: tasks, task_gone, backfill, and active task_list are all cleared.
    apply(
        &mut s,
        id,
        Some(DavListing {
            calendars: vec![mailcraft_model::DavCalendar {
                href: MIXED.into(),
                name: "Mixed".into(),
                components: vec!["VEVENT".into()],
                ..Default::default()
            }],
            complete: true,
            ..Default::default()
        }),
        vec![],
    );
    assert!(s.mailbox.tasks.is_empty());
    assert!(s.mailbox.task_gone.is_empty());
    assert!(!s.dav_task_backfill.get(&id).is_some_and(|b| b.contains_key(MIXED)));
    assert!(s.view.task_list.is_none());
    assert!(s.view.task_list_account.is_none());

    // Transition VEVENT-only -> mixed: tasks_synced is false, and tasks not in backfill are excluded from known.
    apply(
        &mut s,
        id,
        Some(DavListing {
            calendars: vec![mailcraft_model::DavCalendar {
                href: MIXED.into(),
                name: "Mixed".into(),
                components: vec!["VEVENT".into(), "VTODO".into()],
                ..Default::default()
            }],
            complete: true,
            ..Default::default()
        }),
        vec![],
    );
    assert!(!s.mailbox.account(id).unwrap().dav.as_ref().unwrap().collections[0].tasks_synced);
    s.mailbox.add_task(mailcraft_model::Task {
        title: "Stale".into(),
        origin: mailcraft_model::Origin { account: id, id: format!("{MIXED}stale.ics"), change_key: "\"es\"".into(), ..Default::default() },
        list: MIXED.into(),
        ..Default::default()
    });
    let ask = s.run("sync.davRequest", &json!({"account": id})).unwrap();
    assert!(ask["ask"]["collections"][0]["known"].as_array().unwrap().is_empty());
}

#[test]
fn caldav_backfill_respects_reread_after_and_clock_rollback_for_etagless_resources() {
    const MIXED: &str = "https://dav.example.org/cal/ada/mixed/";
    let (mut s, id) = session();
    apply(
        &mut s,
        id,
        Some(DavListing {
            calendars: vec![mailcraft_model::DavCalendar {
                href: MIXED.into(),
                name: "Mixed".into(),
                components: vec!["VEVENT".into(), "VTODO".into()],
                ..Default::default()
            }],
            complete: true,
            ..Default::default()
        }),
        vec![],
    );
    let no_etag = format!("{MIXED}no-etag.ics");
    apply(
        &mut s,
        id,
        None,
        vec![DavRead {
            href: MIXED.into(),
            state: DavReadState::Read,
            complete: false,
            sync_token: String::new(),
            ctag: String::new(),
            changes: vec![DavChange { href: no_etag.clone(), etag: String::new(), raw: Some(event("ev-ne", 2, "No Etag")), gone: false }],
            members: None,
        }],
    );

    // Within 24h: included in known.
    let ask_now = s.run("sync.davRequest", &json!({"account": id})).unwrap();
    assert_eq!(ask_now["ask"]["collections"][0]["known"].as_array().unwrap().len(), 1);

    // After > 24h (REREAD_AFTER): omitted from known so it is re-read.
    let t0 = s.now();
    s.clock.now = Some(t0 + 25 * 3600);
    let ask_later = s.run("sync.davRequest", &json!({"account": id})).unwrap();
    assert!(ask_later["ask"]["collections"][0]["known"].as_array().unwrap().is_empty());

    // Clock rollback (now < seen.at): omitted from known so it is re-read.
    s.clock.now = Some(t0 - 10);
    let ask_back = s.run("sync.davRequest", &json!({"account": id})).unwrap();
    assert!(ask_back["ask"]["collections"][0]["known"].as_array().unwrap().is_empty());
}

#[test]
fn caldav_all_vtodos_filtered_by_task_gone_marks_bare_and_drops_raw_doc() {
    const TASKS: &str = "https://dav.example.org/cal/ada/tasks/";
    let (mut s, id) = session();
    let dir = std::env::temp_dir().join(format!("mc-dav-gone-bare-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join("mailbox.json");
    s.path = Some(file.clone());

    apply(
        &mut s,
        id,
        Some(DavListing {
            task_lists: vec![mailcraft_model::DavCalendar {
                href: TASKS.into(),
                name: "Tasks".into(),
                components: vec!["VTODO".into()],
                ..Default::default()
            }],
            complete: true,
            ..Default::default()
        }),
        vec![],
    );
    let href = format!("{TASKS}t1.ics");
    s.mailbox.task_gone.push(mailcraft_model::TaskGone { account: id, id: href.clone(), list: TASKS.into(), uid: "u1".into() });

    apply(
        &mut s,
        id,
        None,
        vec![DavRead {
            href: TASKS.into(),
            state: DavReadState::Read,
            complete: true,
            sync_token: "t1".into(),
            ctag: "c1".into(),
            changes: vec![DavChange { href: href.clone(), etag: "\"e1\"".into(), raw: Some(vtodo_ics("u1", "Gone")), gone: false }],
            members: Some(vec![href.clone()]),
        }],
    );
    assert!(s.dav_seen.get(&id).and_then(|m| m.get(&href)).is_some_and(|seen| seen.bare));
    assert!(!crate::dav_raw::has(&file, id, &href));
    let ask = s.run("sync.davRequest", &json!({"account": id})).unwrap();
    assert_eq!(ask["ask"]["collections"][0]["known"], json!([{"href": href, "etag": "\"e1\""}]));
    crate::dav_raw::settle();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn caldav_uid_change_checks_budget_before_removing_old_task() {
    const TASKS: &str = "https://dav.example.org/cal/ada/tasks/";
    let (mut s, id) = session();
    apply(
        &mut s,
        id,
        Some(DavListing {
            task_lists: vec![mailcraft_model::DavCalendar {
                href: TASKS.into(),
                name: "Tasks".into(),
                components: vec!["VTODO".into()],
                ..Default::default()
            }],
            complete: true,
            ..Default::default()
        }),
        vec![],
    );
    let href = format!("{TASKS}t1.ics");
    let big_ics = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTODO\r\nUID:u1\r\nSUMMARY:Old\r\nDESCRIPTION:{}\r\nEND:VTODO\r\nEND:VCALENDAR\r\n",
        "a".repeat(1_000)
    );
    apply(
        &mut s,
        id,
        None,
        vec![DavRead {
            href: TASKS.into(),
            state: DavReadState::Read,
            complete: true,
            sync_token: "t1".into(),
            ctag: "c1".into(),
            changes: vec![DavChange { href: href.clone(), etag: "\"e1\"".into(), raw: Some(big_ics), gone: false }],
            members: Some(vec![href.clone()]),
        }],
    );
    // Fill Room past MAX_ACCOUNT_TEXT.
    s.mailbox.add_task(mailcraft_model::Task {
        title: "Filler".into(),
        notes: "x".repeat(mailcraft_model::dav_down::MAX_ACCOUNT_TEXT),
        uid: "u-fill".into(),
        list: TASKS.into(),
        origin: mailcraft_model::Origin { account: id, id: format!("{TASKS}fill.ics"), change_key: "\"ef\"".into(), ..Default::default() },
        ..Default::default()
    });

    // UID change that GROWS text is refused AND preserves old task u1!
    let bigger_ics = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTODO\r\nUID:u2\r\nSUMMARY:Bigger\r\nDESCRIPTION:{}\r\nEND:VTODO\r\nEND:VCALENDAR\r\n",
        "b".repeat(2_000)
    );
    let res_grow = apply(
        &mut s,
        id,
        None,
        vec![DavRead {
            href: TASKS.into(),
            state: DavReadState::Read,
            complete: true,
            sync_token: "t2".into(),
            ctag: "c2".into(),
            changes: vec![DavChange { href: href.clone(), etag: "\"e2\"".into(), raw: Some(bigger_ics), gone: false }],
            members: Some(vec![href.clone()]),
        }],
    );
    assert_eq!(res_grow["problem"], "full");
    assert_eq!(s.mailbox.tasks.values().find(|t| t.origin.id == href).unwrap().uid, "u1", "old task must be preserved when replacement is refused");

    // UID change that SHRINKS text succeeds even when Room is over MAX_ACCOUNT_TEXT!
    let res_shrink = apply(
        &mut s,
        id,
        None,
        vec![DavRead {
            href: TASKS.into(),
            state: DavReadState::Read,
            complete: true,
            sync_token: "t3".into(),
            ctag: "c3".into(),
            changes: vec![DavChange { href: href.clone(), etag: "\"e3\"".into(), raw: Some(vtodo_ics("u3", "Smaller")), gone: false }],
            members: Some(vec![href.clone()]),
        }],
    );
    assert_eq!(res_shrink["added"], 1);
    assert_eq!(s.mailbox.tasks.values().find(|t| t.origin.id == href).unwrap().uid, "u3");
}

#[test]
fn caldav_take_listing_combined_calendars_and_task_lists_over_cap_is_not_whole() {
    const EXISTING: &str = "https://dav.example.org/cal/ada/existing/";
    let (mut s, id) = session();
    apply(
        &mut s,
        id,
        Some(DavListing {
            task_lists: vec![mailcraft_model::DavCalendar {
                href: EXISTING.into(),
                name: "Existing".into(),
                components: vec!["VTODO".into()],
                ..Default::default()
            }],
            complete: true,
            ..Default::default()
        }),
        vec![],
    );

    // 30 calendars + 30 task_lists = 60 > MAX_COLLECTIONS (50), even though each vec is <= 50.
    let calendars = (0..30)
        .map(|i| mailcraft_model::DavCalendar {
            href: format!("https://dav.example.org/cal/ada/c{i}/"),
            name: format!("C{i}"),
            components: vec!["VEVENT".into()],
            ..Default::default()
        })
        .collect();
    let task_lists = (0..30)
        .map(|i| mailcraft_model::DavCalendar {
            href: format!("https://dav.example.org/cal/ada/t{i}/"),
            name: format!("T{i}"),
            components: vec!["VTODO".into()],
            ..Default::default()
        })
        .collect();
    apply(&mut s, id, Some(DavListing { calendars, task_lists, complete: true, capped: false }), vec![]);
    assert!(
        s.mailbox.account(id).unwrap().dav.as_ref().unwrap().collections.iter().any(|c| c.href == EXISTING),
        "listing with calendars + task_lists > MAX_COLLECTIONS must not be treated as whole"
    );
}

#[test]
fn caldav_take_listing_gone_clears_active_view_task_list() {
    const LIST_A: &str = "https://dav.example.org/cal/ada/a/";
    let (mut s, id) = session();
    apply(
        &mut s,
        id,
        Some(DavListing {
            task_lists: vec![mailcraft_model::DavCalendar {
                href: LIST_A.into(),
                name: "A".into(),
                components: vec!["VTODO".into()],
                ..Default::default()
            }],
            complete: true,
            ..Default::default()
        }),
        vec![],
    );
    s.view.task_list = Some(LIST_A.into());
    s.view.task_list_account = None;
    apply(&mut s, id, Some(DavListing { complete: true, ..Default::default() }), vec![]);
    assert!(s.view.task_list.is_none());
    assert!(s.view.task_list_account.is_none());
}

#[test]
fn caldav_mixed_to_vtodo_only_drops_old_calendar_and_events() {
    const MIXED: &str = "https://dav.example.org/cal/ada/mixed/";
    let (mut s, id) = session();
    let ev_href = format!("{MIXED}ev1.ics");
    apply(
        &mut s,
        id,
        Some(DavListing {
            calendars: vec![mailcraft_model::DavCalendar {
                href: MIXED.into(),
                name: "Mixed".into(),
                components: vec!["VEVENT".into(), "VTODO".into()],
                ..Default::default()
            }],
            complete: true,
            ..Default::default()
        }),
        vec![DavRead {
            href: MIXED.into(),
            state: DavReadState::Read,
            complete: true,
            sync_token: "t1".into(),
            ctag: "c1".into(),
            changes: vec![DavChange { href: ev_href.clone(), etag: "\"e1\"".into(), raw: Some(event("ev1", 2, "Ev")), gone: false }],
            members: Some(vec![ev_href]),
        }],
    );
    assert!(s.mailbox.calendars.iter().any(|c| c.origin.account == id && c.origin.id == MIXED));
    assert!(!s.mailbox.events.is_empty());

    // Collection transitions to VTODO-only -> listed under task_lists instead of calendars.
    apply(
        &mut s,
        id,
        Some(DavListing {
            task_lists: vec![mailcraft_model::DavCalendar {
                href: MIXED.into(),
                name: "Mixed".into(),
                components: vec!["VTODO".into()],
                ..Default::default()
            }],
            complete: true,
            ..Default::default()
        }),
        vec![],
    );
    assert!(!s.mailbox.calendars.iter().any(|c| c.origin.account == id && c.origin.id == MIXED));
    assert!(s.mailbox.events.is_empty());
}

#[test]
fn caldav_tidy_task_truncates_multibyte_utf8_uid_by_bytes_and_preserves_recurrence_suffix() {
    let long_utf8 = "🦀".repeat(100); // 400 bytes > MAX_KEY (256)
    let mut master = mailcraft_model::Task { title: "Master".into(), uid: long_utf8.clone(), ..Default::default() };
    let mut ov = mailcraft_model::Task { title: "Override".into(), uid: format!("{long_utf8}#20261012T140000"), ..Default::default() };
    super::dav_sync::tidy_task(&mut master);
    super::dav_sync::tidy_task(&mut ov);

    assert!(master.uid.len() <= mailcraft_model::remote::MAX_KEY);
    assert!(ov.uid.len() <= mailcraft_model::remote::MAX_KEY);
    assert!(ov.uid.ends_with("#20261012T140000"));

    // Put override before master; keyed_tasks must still partition master first (n == 0 -> href).
    let href = "https://dav.example.org/t.ics";
    let keyed = super::dav_sync::keyed_tasks(href, vec![ov, master]);
    assert_eq!(keyed[0].0, href);
    assert_eq!(keyed[0].1.title, "Master");
}

#[test]
fn caldav_mixed_calendar_tasks_survive_undo_and_redo() {
    let (mut s, acct) = session();
    s.clock.zone = Some(mailcraft_time::Zone::UTC);
    s.mailbox.zone = "UTC".into();
    let inbox = s.mailbox.folder_of_kind(acct, mailcraft_model::FolderKind::Inbox).unwrap();
    let msg_id = s.mailbox.add_message(mailcraft_model::Message { folder: inbox, subject: "Mail to flag".into(), ..Default::default() }).unwrap();
    s.run("mail.flag", &serde_json::json!({"ids": [msg_id]})).unwrap();

    // Sync a mixed calendar with E1 + T1 after the mail action.
    let col_href = "https://dav.example.org/cal/ada/mixed/";
    let ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:e1\r\nSUMMARY:E1\r\nDTSTART:20261012T100000Z\r\nDTEND:20261012T110000Z\r\nEND:VEVENT\r\nBEGIN:VTODO\r\nUID:t1\r\nSUMMARY:T1\r\nEND:VTODO\r\nEND:VCALENDAR\r\n".to_string();
    let item_href = format!("{col_href}item.ics");
    apply(
        &mut s,
        acct,
        Some(DavListing {
            calendars: vec![mailcraft_model::DavCalendar {
                href: col_href.into(),
                name: "Mixed".into(),
                components: vec!["VEVENT".into(), "VTODO".into()],
                ..Default::default()
            }],
            complete: true,
            ..Default::default()
        }),
        vec![DavRead {
            href: col_href.into(),
            state: DavReadState::Read,
            complete: true,
            sync_token: "tok1".into(),
            ctag: "c1".into(),
            changes: vec![DavChange { href: item_href.clone(), etag: "\"e1\"".into(), raw: Some(ics), gone: false }],
            members: Some(vec![item_href]),
        }],
    );
    assert_eq!(s.mailbox.events.values().filter(|e| e.title == "E1").count(), 1);
    assert_eq!(s.mailbox.tasks.values().filter(|t| t.title == "T1").count(), 1);

    // Undo the mail action: E1 and T1 must remain!
    s.run("edit.undo", &serde_json::json!({})).unwrap();
    assert_ne!(s.mailbox.message(msg_id).unwrap().flag, mailcraft_model::FlagStatus::Flagged);
    assert_eq!(s.mailbox.events.values().filter(|e| e.title == "E1").count(), 1);
    assert_eq!(s.mailbox.tasks.values().filter(|t| t.title == "T1").count(), 1);

    // Redo: E1 and T1 must still remain!
    s.run("edit.redo", &serde_json::json!({})).unwrap();
    assert_eq!(s.mailbox.message(msg_id).unwrap().flag, mailcraft_model::FlagStatus::Flagged);
    assert_eq!(s.mailbox.events.values().filter(|e| e.title == "E1").count(), 1);
    assert_eq!(s.mailbox.tasks.values().filter(|t| t.title == "T1").count(), 1);
}

#[test]
fn caldav_vtodo_only_list_and_tasks_survive_undo_and_redo() {
    let (mut s, acct) = session();
    s.clock.zone = Some(mailcraft_time::Zone::UTC);
    s.mailbox.zone = "UTC".into();
    let inbox = s.mailbox.folder_of_kind(acct, mailcraft_model::FolderKind::Inbox).unwrap();
    let msg_id = s.mailbox.add_message(mailcraft_model::Message { folder: inbox, subject: "Mail to flag".into(), ..Default::default() }).unwrap();
    s.run("mail.flag", &serde_json::json!({"ids": [msg_id]})).unwrap();

    // Sync a VTODO-only list L + T1, T2 after the mail action.
    let list_href = "https://dav.example.org/cal/ada/tasks/";
    let h1 = format!("{list_href}t1.ics");
    let h2 = format!("{list_href}t2.ics");
    apply(
        &mut s,
        acct,
        Some(DavListing {
            task_lists: vec![mailcraft_model::DavCalendar {
                href: list_href.into(),
                name: "Work Tasks".into(),
                components: vec!["VTODO".into()],
                ..Default::default()
            }],
            complete: true,
            ..Default::default()
        }),
        vec![DavRead {
            href: list_href.into(),
            state: DavReadState::Read,
            complete: true,
            sync_token: "tok1".into(),
            ctag: "c1".into(),
            changes: vec![
                DavChange {
                    href: h1.clone(),
                    etag: "\"et1\"".into(),
                    raw: Some("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTODO\r\nUID:t1\r\nSUMMARY:T1\r\nEND:VTODO\r\nEND:VCALENDAR\r\n".into()),
                    gone: false,
                },
                DavChange {
                    href: h2.clone(),
                    etag: "\"et2\"".into(),
                    raw: Some("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTODO\r\nUID:t2\r\nSUMMARY:T2\r\nEND:VTODO\r\nEND:VCALENDAR\r\n".into()),
                    gone: false,
                },
            ],
            members: Some(vec![h1, h2]),
        }],
    );
    s.run("view.taskList", &serde_json::json!({"account": acct, "value": list_href})).unwrap();

    // Undo: VTODO-only list L, T1, T2 and view.task_list must be preserved!
    s.run("edit.undo", &serde_json::json!({})).unwrap();
    assert_ne!(s.mailbox.message(msg_id).unwrap().flag, mailcraft_model::FlagStatus::Flagged);
    assert!(s.mailbox.account(acct).unwrap().dav.as_ref().unwrap().collections.iter().any(|c| c.href == list_href && super::tasks::is_vtodo_col(c)));
    assert_eq!(s.mailbox.tasks.values().filter(|t| t.list == list_href).count(), 2);
    assert_eq!(s.view.task_list.as_deref(), Some(list_href));
    assert_eq!(s.view.task_list_account, Some(acct));

    // Redo: still preserved!
    s.run("edit.redo", &serde_json::json!({})).unwrap();
    assert_eq!(s.mailbox.message(msg_id).unwrap().flag, mailcraft_model::FlagStatus::Flagged);
    assert_eq!(s.mailbox.tasks.values().filter(|t| t.list == list_href).count(), 2);
}

#[test]
fn caldav_update_and_delete_after_action_not_reverted_by_undo() {
    let (mut s, acct) = session();
    let list_href = "https://dav.example.org/cal/ada/tasks/";
    let h1 = format!("{list_href}t1.ics");
    let h2 = format!("{list_href}t2.ics");
    apply(
        &mut s,
        acct,
        Some(DavListing {
            task_lists: vec![mailcraft_model::DavCalendar {
                href: list_href.into(),
                name: "Tasks".into(),
                components: vec!["VTODO".into()],
                ..Default::default()
            }],
            complete: true,
            ..Default::default()
        }),
        vec![DavRead {
            href: list_href.into(),
            state: DavReadState::Read,
            complete: true,
            sync_token: "tok1".into(),
            ctag: "c1".into(),
            changes: vec![
                DavChange {
                    href: h1.clone(),
                    etag: "\"et1\"".into(),
                    raw: Some("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTODO\r\nUID:t1\r\nSUMMARY:T1 old\r\nEND:VTODO\r\nEND:VCALENDAR\r\n".into()),
                    gone: false,
                },
                DavChange {
                    href: h2.clone(),
                    etag: "\"et2\"".into(),
                    raw: Some(
                        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTODO\r\nUID:t2\r\nSUMMARY:T2 initial\r\nEND:VTODO\r\nEND:VCALENDAR\r\n".into(),
                    ),
                    gone: false,
                },
            ],
            members: Some(vec![h1.clone(), h2.clone()]),
        }],
    );

    // Perform an undoable mail action.
    let inbox = s.mailbox.folder_of_kind(acct, mailcraft_model::FolderKind::Inbox).unwrap();
    let msg_id = s.mailbox.add_message(mailcraft_model::Message { folder: inbox, subject: "Mail".into(), ..Default::default() }).unwrap();
    s.run("mail.flag", &serde_json::json!({"ids": [msg_id]})).unwrap();

    // Server deletes t1 and updates t2 after the mail action.
    apply(
        &mut s,
        acct,
        None,
        vec![DavRead {
            href: list_href.into(),
            state: DavReadState::Read,
            complete: true,
            sync_token: "tok2".into(),
            ctag: "c2".into(),
            changes: vec![
                DavChange { href: h1, etag: String::new(), raw: None, gone: true },
                DavChange {
                    href: h2.clone(),
                    etag: "\"et2b\"".into(),
                    raw: Some(
                        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTODO\r\nUID:t2\r\nSUMMARY:T2 updated\r\nEND:VTODO\r\nEND:VCALENDAR\r\n".into(),
                    ),
                    gone: false,
                },
            ],
            members: Some(vec![h2]),
        }],
    );
    assert!(!s.mailbox.tasks.values().any(|t| t.uid == "t1"));
    assert_eq!(s.mailbox.tasks.values().find(|t| t.uid == "t2").unwrap().title, "T2 updated");

    // Undo the mail action: t1 must NOT resurrect, t2 must keep "T2 updated"!
    s.run("edit.undo", &serde_json::json!({})).unwrap();
    assert_ne!(s.mailbox.message(msg_id).unwrap().flag, mailcraft_model::FlagStatus::Flagged);
    assert!(!s.mailbox.tasks.values().any(|t| t.uid == "t1"));
    assert_eq!(s.mailbox.tasks.values().find(|t| t.uid == "t2").unwrap().title, "T2 updated");
}

#[test]
fn leaving_dav_via_account_edit_clears_active_view_task_list_and_dav_tasks() {
    let (mut s, acct) = session();
    let list_href = "https://dav.example.org/cal/ada/tasks/";
    let h1 = format!("{list_href}t1.ics");
    apply(
        &mut s,
        acct,
        Some(DavListing {
            task_lists: vec![mailcraft_model::DavCalendar {
                href: list_href.into(),
                name: "Tasks".into(),
                components: vec!["VTODO".into()],
                ..Default::default()
            }],
            complete: true,
            ..Default::default()
        }),
        vec![DavRead {
            href: list_href.into(),
            state: DavReadState::Read,
            complete: true,
            sync_token: "tok1".into(),
            ctag: "c1".into(),
            changes: vec![DavChange {
                href: h1.clone(),
                etag: "\"et1\"".into(),
                raw: Some("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTODO\r\nUID:t1\r\nSUMMARY:T1\r\nEND:VTODO\r\nEND:VCALENDAR\r\n".into()),
                gone: false,
            }],
            members: Some(vec![h1]),
        }],
    );
    s.run("view.taskList", &json!({"account": acct, "value": list_href})).unwrap();
    assert_eq!(s.view.task_list.as_deref(), Some(list_href));
    assert_eq!(s.view.task_list_account, Some(acct));
    assert_eq!(s.mailbox.tasks.values().filter(|t| t.origin.account == acct).count(), 1);

    // Switching the account away from DAV via account.edit drops a.dav, purges CalDAV tasks,
    // and clears the active view.task_list / task_list_account.
    s.run("account.edit", &json!({"id": acct, "kind": "microsoft", "incoming": {"host": "outlook.office365.com"}, "auth": "oauth2"})).unwrap();
    assert!(s.mailbox.account(acct).unwrap().dav.is_none());
    assert_eq!(s.mailbox.tasks.values().filter(|t| t.origin.account == acct).count(), 0);
    assert!(s.view.task_list.is_none());
    assert!(s.view.task_list_account.is_none());
}

#[test]
fn dav_off_purges_orphaned_caldav_tasks_and_resets_task_list() {
    use mailcraft_model::{AccountChoice, OAuth, OAuthProvider, Origin, Task, TaskGone};

    // Part 1: account.davOff purges orphaned CalDAV tasks & tombstones (not listed in
    // dav.collections), keeps Microsoft Graph tasks & tombstones untouched, and clears
    // view.task_list / task_list_account even when view.task_account is All and href is absent
    // from dav.collections.
    let (mut s, acct) = session();
    s.mailbox.account_mut(acct).unwrap().oauth = Some(OAuth { provider: OAuthProvider::Microsoft, ..Default::default() });
    assert!(s.mailbox.account(acct).unwrap().keeps_tasks());
    assert!(s.mailbox.account(acct).unwrap().dav.as_ref().unwrap().collections.is_empty());

    let orphan_list = "https://dav.example.org/cal/ada/orphaned-tasks/";
    let stale_view_list = "https://dav.example.org/cal/ada/stale-view-list/";
    let orphan_id = s.mailbox.add_task(Task {
        title: "Orphan CalDAV task".into(),
        uid: "orphan-1".into(),
        list: orphan_list.into(),
        origin: Origin { account: acct, id: format!("{orphan_list}t1.ics#orphan-1"), change_key: "\"e1\"".into(), ..Default::default() },
        ..Default::default()
    });
    let graph_id = s.mailbox.add_task(Task {
        title: "Graph task".into(),
        list: "AQMkADAwATM0MDAAMS1graph-list".into(),
        origin: Origin { account: acct, id: "AAMkGraphTaskId".into(), change_key: "ck1".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.task_gone.push(TaskGone { account: acct, list: orphan_list.into(), id: format!("{orphan_list}gone1.ics#g1"), uid: "g1".into() });
    s.mailbox.task_gone.push(TaskGone { account: acct, list: String::new(), id: format!("{orphan_list}gone2.ics#g2"), uid: "g2".into() });
    s.mailbox.task_gone.push(TaskGone {
        account: acct,
        list: "AQMkADAwATM0MDAAMS1graph-list".into(),
        id: "AAMkGraphGoneId".into(),
        uid: String::new(),
    });

    s.view.task_account = AccountChoice::All;
    s.view.task_list = Some(stale_view_list.into());
    s.view.task_list_account = Some(acct);

    s.run("account.davOff", &json!({"id": acct})).unwrap();
    assert!(s.mailbox.account(acct).unwrap().dav.is_none());
    assert!(s.mailbox.task(orphan_id).is_none(), "orphaned CalDAV task must be purged on davOff");
    assert!(s.mailbox.task(graph_id).is_some(), "Microsoft Graph task must not be touched by davOff");
    assert_eq!(s.mailbox.task_gone.len(), 1, "only Graph task_gone must remain: {:?}", s.mailbox.task_gone);
    assert_eq!(s.mailbox.task_gone[0].id, "AAMkGraphGoneId");
    assert!(s.view.task_list.is_none(), "view.task_list must be reset on davOff even if absent from old_collections");
    assert!(s.view.task_list_account.is_none());

    // Part 2: account.davSet changing server also purges orphaned CalDAV tasks & tombstones
    // under the old home and resets stale view.task_list for that account.
    s.run("account.davSet", &json!({"id": acct, "calendarHomes": ["https://dav.example.org/cal/ada/"]})).unwrap();
    let orphan2_id = s.mailbox.add_task(Task {
        title: "Orphan CalDAV task 2".into(),
        uid: "orphan-2".into(),
        list: orphan_list.into(),
        origin: Origin { account: acct, id: format!("{orphan_list}t2.ics#orphan-2"), change_key: "\"e2\"".into(), ..Default::default() },
        ..Default::default()
    });
    s.mailbox.task_gone.push(TaskGone { account: acct, list: orphan_list.into(), id: format!("{orphan_list}gone3.ics#g3"), uid: "g3".into() });
    s.view.task_account = AccountChoice::All;
    s.view.task_list = Some(stale_view_list.into());
    s.view.task_list_account = Some(acct);

    s.run("account.davSet", &json!({"id": acct, "calendarHomes": ["https://other.example.org/cal/ada/"]})).unwrap();
    assert!(s.mailbox.task(orphan2_id).is_none(), "orphaned CalDAV task must be purged on davSet");
    assert!(s.mailbox.task(graph_id).is_some(), "Microsoft Graph task must not be touched by davSet");
    assert_eq!(s.mailbox.task_gone.len(), 1, "only Graph task_gone must remain after davSet: {:?}", s.mailbox.task_gone);
    assert_eq!(s.mailbox.task_gone[0].id, "AAMkGraphGoneId");
    assert!(s.view.task_list.is_none(), "stale view.task_list must be reset on davSet");
    assert!(s.view.task_list_account.is_none());
}

#[cfg(unix)]
#[test]
fn a_documents_folder_that_cannot_be_read_is_said_at_the_opening() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("unreadable");
    let file = scratch.file();
    let root = crate::store::dav_dir(&file);
    std::fs::create_dir_all(root.join("5.gone-1-2-3")).unwrap();
    let mut locked = Locked(Vec::new());
    locked.0.push(root.clone());
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o300)).unwrap();
    if std::fs::read_dir(&root).is_ok() {
        eprintln!("SKIPPED: permissions don't bind this user (the superuser)");
        return;
    }
    crate::dav_raw::retry_removals(&file);
    crate::dav_raw::settle();
    assert_eq!(crate::dav_raw::take_refused(&file).folders, [crate::dav_raw::Refused { folder: root.clone() }]);
    locked.up(&root);
    crate::dav_raw::retry_removals(&file);
    crate::dav_raw::settle();
    assert!(crate::dav_raw::take_refused(&file).folders.is_empty(), "read now: nothing is refused, and the folder on its way out is gone");
    assert!(leftovers(&file).is_empty());
}

#[cfg(unix)]
#[test]
fn a_refusal_made_good_before_it_is_said_is_not_said() {
    let scratch = Scratch::new("made-good");
    let file = scratch.file();
    let root = crate::store::dav_dir(&file);
    let stuck = root.join("5.gone-1-2-3");
    std::fs::create_dir_all(&stuck).unwrap();
    std::fs::write(stuck.join("doc"), "d").unwrap();
    let mut locked = Locked(Vec::new());
    if !locked.down(&stuck) {
        return;
    }
    crate::dav_raw::retry_removals(&file);
    crate::dav_raw::settle();
    locked.up(&stuck);
    crate::dav_raw::retry_removals(&file);
    crate::dav_raw::settle();
    assert_eq!(crate::dav_raw::take_refused(&file), crate::dav_raw::Refusals::default(), "gone before anyone was told");
}

#[cfg(unix)]
#[test]
fn a_folder_refused_the_move_and_then_moved_by_a_later_drop_is_not_said_under_its_old_name() {
    let (scratch, _s, id) = with_documents("moved-later");
    let file = scratch.file();
    let root = crate::store::dav_dir(&file);
    let mut locked = Locked(Vec::new());
    if !locked.down(&root) {
        return;
    }
    crate::dav_raw::drop_all(&file, id);
    crate::dav_raw::settle();
    locked.up(&root);
    crate::dav_raw::drop_all(&file, id);
    crate::dav_raw::settle();
    assert_eq!(crate::dav_raw::take_refused(&file), crate::dav_raw::Refusals::default());
    assert!(leftovers(&file).is_empty());
}

#[cfg(unix)]
#[test]
fn folders_past_the_limit_refused_again_are_not_counted_again() {
    let scratch = Scratch::new("overflow");
    let file = scratch.file();
    let root = crate::store::dav_dir(&file);
    let mut locked = Locked(Vec::new());
    for n in 0..40 {
        let folder = root.join(format!("{n}.gone-1-2-3"));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("doc"), "d").unwrap();
        if !locked.down(&folder) {
            return;
        }
    }
    for _ in 0..3 {
        crate::dav_raw::retry_removals(&file);
    }
    crate::dav_raw::settle();
    let refused = crate::dav_raw::take_refused(&file);
    assert_eq!((refused.folders.len(), refused.more.len()), (32, 8));
}

#[test]
fn the_documents_thread_says_it_is_busy_while_a_job_is_held() {
    let (hold, release) = std::sync::mpsc::channel::<()>();
    let (started, wait) = std::sync::mpsc::channel::<()>();
    crate::dav_raw::queue(Box::new(move || {
        let _ = started.send(());
        let _ = release.recv();
    }));
    wait.recv().unwrap();
    assert!(crate::dav_raw::busy(), "held: busy, whatever else is queued meanwhile");
    hold.send(()).unwrap();
    crate::dav_raw::settle();
}
