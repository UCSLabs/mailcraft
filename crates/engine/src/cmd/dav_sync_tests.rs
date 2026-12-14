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
    apply(&mut s, id, Some(listing()), vec![read(vec![change("t.ics", "\"7\"", todo), change("x.ics", "\"8\"", "not a calendar")], true, true, "")]);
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

const BOOK: &str = "https://dav.example.org/card/ada/contacts/";

fn vcard(uid: &str, name: &str, email: &str) -> String {
    format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{uid}\r\nFN:{name}\r\nEMAIL:{email}\r\nEND:VCARD\r\n")
}

#[test]
fn carddav_sync_down_creates_folder_and_contacts_and_updates_and_deletes() {
    let mut s = Session::empty();
    s.dav_enabled = true;
    s.dav_writes = true;
    s.clock.offset = Some(0);
    let id = s
        .run("account.add", &json!({"email": "ada@example.org", "incoming": {"host": "imap.example.org"}, "outgoing": {"host": "smtp.example.org"}}))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    s.run("account.davSet", &json!({"id": id, "contactHomes": ["https://dav.example.org/card/ada/"]})).unwrap();

    let ask = s.run("sync.davRequest", &json!({})).unwrap();
    assert_eq!(ask["ask"]["contactHomes"], json!(["https://dav.example.org/card/ada/"]));
    assert_eq!(ask["ask"]["listHomes"], true);

    let listing = DavListing {
        addressbooks: vec![mailcraft_model::DavCalendar { href: BOOK.into(), name: "Personal".into(), read_only: false, ..Default::default() }],
        complete: true,
        ..Default::default()
    };
    let c1_href = format!("{BOOK}c1.vcf");
    let c2_href = format!("{BOOK}c2.vcf");
    let read_book = DavRead {
        href: BOOK.into(),
        state: DavReadState::Read,
        complete: true,
        sync_token: "ctok-1".into(),
        ctag: "cc-1".into(),
        changes: vec![
            DavChange { href: c1_href.clone(), etag: "\"v1\"".into(), raw: Some(vcard("u1", "Alice", "alice@example.org")), gone: false },
            DavChange { href: c2_href.clone(), etag: "\"v2\"".into(), raw: Some(vcard("u2", "Bob", "bob@example.org")), gone: false },
        ],
        members: Some(vec![c1_href.clone(), c2_href.clone()]),
    };
    let said = apply(&mut s, id, Some(listing), vec![read_book]);
    assert_eq!((said["added"].clone(), said["calendars"].clone()), (json!(2), json!(1)));

    let folder = s.mailbox.contact_folders.iter().find(|f| f.account == id && f.remote == BOOK).unwrap().clone();
    assert_eq!((folder.name.as_str(), folder.writable), ("Personal", true));

    let ask2 = s.run("sync.davRequest", &json!({})).unwrap();
    let cols = ask2["ask"]["collections"].as_array().unwrap();
    assert_eq!(cols.len(), 1);
    assert_eq!(cols[0]["contacts"], true);
    assert_eq!(cols[0]["known"].as_array().unwrap().len(), 2);

    let alice_id = s.mailbox.contacts.values().find(|c| c.name() == "Alice").unwrap().id;
    s.mailbox.contact_mut(alice_id).unwrap().favorite = true;

    let delta = DavRead {
        href: BOOK.into(),
        state: DavReadState::Read,
        complete: true,
        sync_token: "ctok-2".into(),
        ctag: "cc-2".into(),
        changes: vec![
            DavChange { href: c1_href.clone(), etag: "\"v3\"".into(), raw: Some(vcard("u1", "Alice Smith", "alice@example.org")), gone: false },
            DavChange { href: c2_href, etag: String::new(), raw: None, gone: true },
        ],
        members: None,
    };
    let said2 = apply(&mut s, id, None, vec![delta]);
    assert_eq!((said2["updated"].clone(), said2["removed"].clone()), (json!(1), json!(1)));
    let alice = s.mailbox.contact(alice_id).unwrap();
    assert_eq!(alice.name(), "Alice Smith");
    assert!(alice.favorite);
    assert_eq!(alice.origin.change_key, "\"v3\"");
}

#[test]
fn caldav_and_carddav_upload_dav_changes_and_apply_uploaded() {
    let (mut s, id) = session();
    s.dav_writes = true;
    s.run(
        "account.davSet",
        &json!({
            "id": id,
            "calendarHomes": ["https://dav.example.org/cal/ada/"],
            "contactHomes": ["https://dav.example.org/card/ada/"]
        }),
    )
    .unwrap();

    let listing = DavListing {
        calendars: vec![mailcraft_model::DavCalendar { href: COLLECTION.into(), name: "Work".into(), read_only: false, ..Default::default() }],
        addressbooks: vec![mailcraft_model::DavCalendar { href: BOOK.into(), name: "Contacts".into(), read_only: false, ..Default::default() }],
        complete: true,
        ..Default::default()
    };
    apply(&mut s, id, Some(listing), vec![]);
    let cal_id = s.mailbox.calendars.iter().find(|c| c.origin.account == id).unwrap().id;
    let folder_id = s.mailbox.contact_folders.iter().find(|f| f.account == id && f.remote == BOOK).unwrap().id;
    assert!(s.mailbox.calendar(cal_id).unwrap().can_edit());
    assert!(s.mailbox.contact_folder(folder_id).unwrap().writable);

    // Nothing to upload initially.
    let empty = s.run("sync.davChanges", &json!({"account": id})).unwrap();
    assert!(empty["upload"].is_null());

    // Create an event and a contact locally.
    let ev_id = s.run("calendar.new", &json!({"title": "Standup", "start": "2026-11-05T09:00", "calendar": cal_id})).unwrap()["id"].as_u64().unwrap();
    let ct_id = s.run("people.new", &json!({"name": "Carol", "emails": ["carol@example.org"], "folder": folder_id})).unwrap()["id"].as_u64().unwrap();

    let changes = s.run("sync.davChanges", &json!({"account": id})).unwrap();
    let ops = changes["upload"]["ops"].as_array().unwrap();
    assert_eq!(ops.len(), 2);
    assert_eq!(ops[0]["kind"], "create");
    assert_eq!(ops[0]["contacts"], Value::Null);
    assert!(ops[0]["raw"].as_str().unwrap().contains("BEGIN:VCALENDAR"));
    assert_eq!(ops[1]["kind"], "create");
    assert_eq!(ops[1]["contacts"], true);
    assert!(ops[1]["raw"].as_str().unwrap().contains("BEGIN:VCARD"));

    let uploaded = mailcraft_model::DavUploaded {
        account: id,
        email: "ada@example.org".into(),
        server: server_of(&s, id),
        generation: s.dav_generation.get(&id).copied().unwrap_or(0),
        items: vec![
            mailcraft_model::DavUploadedItem {
                id: ev_id,
                href: ops[0]["href"].as_str().unwrap().into(),
                new_href: format!("{COLLECTION}standup.ics"),
                new_etag: "\"e1\"".into(),
                ..Default::default()
            },
            mailcraft_model::DavUploadedItem {
                id: ct_id,
                href: ops[1]["href"].as_str().unwrap().into(),
                new_href: format!("{BOOK}carol.vcf"),
                new_etag: "\"c1\"".into(),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let res = s.run("sync.applyDavUploaded", &json!({"result": uploaded})).unwrap();
    assert_eq!(res["applied"], 2);
    assert!(s.mailbox.event_changes.is_empty());
    assert!(s.mailbox.contact_changes.is_empty());
    assert_eq!(s.mailbox.event(ev_id).unwrap().origin.change_key, "\"e1\"");
    assert_eq!(s.mailbox.contact(ct_id).unwrap().origin.change_key, "\"c1\"");

    // Edit & delete.
    s.run("calendar.edit", &json!({"id": ev_id, "title": "Standup 2"})).unwrap();
    s.run("people.delete", &json!({"id": ct_id})).unwrap();
    let changes2 = s.run("sync.davChanges", &json!({"account": id})).unwrap();
    let ops2 = changes2["upload"]["ops"].as_array().unwrap();
    assert_eq!(ops2.len(), 2);
    assert_eq!(ops2[0]["kind"], "update");
    assert_eq!(ops2[1]["kind"], "delete");
}

#[test]
fn calendar_and_contacts_set_default() {
    let (mut s, id) = session();
    s.dav_writes = true;
    s.run(
        "account.davSet",
        &json!({
            "id": id,
            "calendarHomes": ["https://dav.example.org/cal/ada/"],
            "contactHomes": ["https://dav.example.org/card/ada/"]
        }),
    )
    .unwrap();
    let listing = DavListing {
        calendars: vec![
            mailcraft_model::DavCalendar { href: COLLECTION.into(), name: "Work".into(), read_only: false, ..Default::default() },
            mailcraft_model::DavCalendar {
                href: "https://dav.example.org/cal/ada/ro/".into(),
                name: "RO".into(),
                read_only: true,
                ..Default::default()
            },
        ],
        addressbooks: vec![
            mailcraft_model::DavCalendar { href: BOOK.into(), name: "Contacts".into(), read_only: false, ..Default::default() },
            mailcraft_model::DavCalendar {
                href: "https://dav.example.org/card/ada/ro/".into(),
                name: "ROBook".into(),
                read_only: true,
                ..Default::default()
            },
        ],
        complete: true,
        ..Default::default()
    };
    apply(&mut s, id, Some(listing), vec![]);

    let cal_rw = s.mailbox.calendars.iter().find(|c| c.origin.id == COLLECTION).unwrap().id;
    let cal_ro = s.mailbox.calendars.iter().find(|c| c.name == "RO").unwrap().id;
    let book_rw = s.mailbox.contact_folders.iter().find(|f| f.remote == BOOK).unwrap().id;
    let book_ro = s.mailbox.contact_folders.iter().find(|f| f.name == "ROBook").unwrap().id;

    assert!(s.run("calendar.setDefault", &json!({"calendar": cal_ro})).is_err());
    assert!(s.run("calendar.setDefault", &json!({"calendar": 999_999})).is_err());
    s.run("calendar.setDefault", &json!({"calendar": cal_rw})).unwrap();
    assert_eq!(s.mailbox.default_calendar_id, Some(cal_rw));
    s.run("calendar.setDefault", &json!({"calendar": null})).unwrap();
    assert_eq!(s.mailbox.default_calendar_id, None);

    assert!(s.run("contacts.setDefault", &json!({"folder": book_ro})).is_err());
    assert!(s.run("contacts.setDefault", &json!({"folder": 999_999})).is_err());
    s.run("contacts.setDefault", &json!({"folder": book_rw})).unwrap();
    assert_eq!(s.mailbox.default_contact_folder_id, Some(book_rw));
    s.run("contacts.setDefault", &json!({"folder": 0})).unwrap();
    assert_eq!(s.mailbox.default_contact_folder_id, Some(0));
}

#[test]
fn conflict_on_upload_clears_pending_change_and_etag_so_next_pull_updates() {
    let (mut s, id) = session();
    s.dav_writes = true;
    apply(&mut s, id, Some(listing()), vec![read(vec![change("a.ics", "\"1\"", &event("a", 2, "Server A"))], true, true, "tok-1")]);
    let ev_id = s.mailbox.events.values().find(|e| e.title == "Server A").unwrap().id;
    let href = format!("{COLLECTION}a.ics");
    let now = s.now();
    s.dav_seen
        .entry(id)
        .or_default()
        .insert(href.clone(), crate::cmd::dav_sync::Seen { collection: COLLECTION.into(), etag: "\"1\"".into(), at: now, bare: false });

    s.run("calendar.edit", &json!({"id": ev_id, "title": "Local Edit"})).unwrap();
    assert_eq!(s.mailbox.event_changes.len(), 1);

    let uploaded = mailcraft_model::DavUploaded {
        account: id,
        email: "ada@example.org".into(),
        server: server_of(&s, id),
        generation: s.dav_generation.get(&id).copied().unwrap_or(0),
        items: vec![mailcraft_model::DavUploadedItem {
            id: ev_id,
            href: href.clone(),
            conflict: true,
            problem: mailcraft_model::DavProblem::None,
            ..Default::default()
        }],
        ..Default::default()
    };
    let res = s.run("sync.applyDavUploaded", &json!({"result": uploaded})).unwrap();
    assert_eq!(res["conflicts"], 1);
    assert!(s.mailbox.event_changes.is_empty(), "pending change must be cleared on 412 conflict");
    assert!(s.mailbox.event(ev_id).unwrap().origin.change_key.is_empty(), "etag must be cleared");
    assert!(!s.dav_seen.get(&id).is_some_and(|m| m.contains_key(&href)), "dav_seen entry must be cleared");

    // Next pull updates from server without deadlock.
    let pulled = apply(&mut s, id, None, vec![read(vec![change("a.ics", "\"2\"", &event("a", 2, "Server Wins"))], false, true, "tok-2")]);
    assert_eq!(pulled["updated"], 1);
    assert_eq!(s.mailbox.event(ev_id).unwrap().title, "Server Wins");
    assert_eq!(s.mailbox.event(ev_id).unwrap().origin.change_key, "\"2\"");
}

fn vtodo_ics(uid: &str, title: &str) -> String {
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTODO\r\nUID:{uid}\r\nSUMMARY:{title}\r\nSTATUS:NEEDS-ACTION\r\nEND:VTODO\r\nEND:VCALENDAR\r\n")
}

#[test]
fn caldav_vtodo_task_lists_sync_down_and_upload() {
    const TASKS: &str = "https://dav.example.org/cal/ada/tasks/";
    let (mut s, id) = session();
    s.dav_writes = true;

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

    let t1_id = s.mailbox.tasks.values().find(|t| t.title == "Server Task").unwrap().id;
    assert_eq!(s.mailbox.tasks[&t1_id].list, TASKS);
    assert_eq!(s.mailbox.tasks[&t1_id].origin.id, format!("{TASKS}t1.ics"));
    assert_eq!(s.mailbox.tasks[&t1_id].origin.change_key, "\"e1\"");

    // 2. davRequest includes the VTODO collection and its known tasks.
    let ask = s.run("sync.davRequest", &json!({"account": id})).unwrap();
    let cols = ask["ask"]["collections"].as_array().unwrap();
    assert_eq!(cols.len(), 1);
    assert_eq!(cols[0]["href"], TASKS);
    assert_eq!(cols[0]["isTask"], true);
    assert_eq!(cols[0]["known"], json!([{"href": format!("{TASKS}t1.ics"), "etag": "\"e1\""}]));

    // 3. Pending local edit is not overwritten by a server pull.
    s.run("tasks.edit", &json!({"id": t1_id, "title": "Local Task Edit"})).unwrap();
    let pull_skip = DavRead {
        href: TASKS.into(),
        state: DavReadState::Read,
        complete: true,
        sync_token: "t-2".into(),
        ctag: "ct-2".into(),
        changes: vec![DavChange {
            href: format!("{TASKS}t1.ics"),
            etag: "\"e2\"".into(),
            raw: Some(vtodo_ics("t1", "Server Overwrite")),
            gone: false,
        }],
        members: None,
    };
    let res = apply(&mut s, id, None, vec![pull_skip]);
    assert_eq!(res["updated"], 0);
    assert_eq!(s.mailbox.task(t1_id).unwrap().title, "Local Task Edit");

    // 4. Create a new task via tasks.new with list, complete it, and upload Create + Update.
    let t2_id = s.run("tasks.new", &json!({"title": "New DAV Task", "list": TASKS})).unwrap()["id"].as_u64().unwrap();
    s.run("tasks.complete", &json!({"id": t2_id, "value": true})).unwrap();
    let changes = s.run("sync.davChanges", &json!({"account": id})).unwrap();
    let ops = changes["upload"]["ops"].as_array().unwrap();
    assert_eq!(ops.len(), 2);
    assert!(ops.iter().all(|op| op["isTask"] == true));
    let create_op = ops.iter().find(|op| op["id"] == t2_id).unwrap();
    assert_eq!(create_op["kind"], "create");
    assert!(create_op["raw"].as_str().unwrap().contains("BEGIN:VTODO"));
    let update_op = ops.iter().find(|op| op["id"] == t1_id).unwrap();
    assert_eq!(update_op["kind"], "update");

    let uploaded = mailcraft_model::DavUploaded {
        account: id,
        email: "ada@example.org".into(),
        server: server_of(&s, id),
        generation: s.dav_generation.get(&id).copied().unwrap_or(0),
        items: vec![
            mailcraft_model::DavUploadedItem {
                id: t2_id,
                href: create_op["href"].as_str().unwrap().into(),
                new_href: format!("{TASKS}t2.ics"),
                new_etag: "\"e2-new\"".into(),
                ..Default::default()
            },
            mailcraft_model::DavUploadedItem {
                id: t1_id,
                href: update_op["href"].as_str().unwrap().into(),
                new_etag: "\"e3\"".into(),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let res = s.run("sync.applyDavUploaded", &json!({"result": uploaded})).unwrap();
    assert_eq!(res["applied"], 2);
    assert_eq!(s.mailbox.task(t2_id).unwrap().origin.id, format!("{TASKS}t2.ics"));
    assert_eq!(s.mailbox.task(t2_id).unwrap().origin.change_key, "\"e2-new\"");
    assert!(s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"].is_null());

    // 5. Delete t2 locally -> TaskGone -> davChanges emits Delete -> applyDavUploaded clears task_gone.
    s.run("tasks.delete", &json!({"id": t2_id})).unwrap();
    assert_eq!(s.mailbox.task_gone.len(), 1);
    let del_changes = s.run("sync.davChanges", &json!({"account": id})).unwrap();
    let del_ops = del_changes["upload"]["ops"].as_array().unwrap();
    assert_eq!(del_ops.len(), 1);
    assert_eq!(del_ops[0]["kind"], "delete");
    assert_eq!(del_ops[0]["isTask"], true);
    assert_eq!(del_ops[0]["href"], format!("{TASKS}t2.ics"));
    let del_uploaded = mailcraft_model::DavUploaded {
        account: id,
        email: "ada@example.org".into(),
        server: server_of(&s, id),
        generation: s.dav_generation.get(&id).copied().unwrap_or(0),
        items: vec![mailcraft_model::DavUploadedItem { id: 0, href: format!("{TASKS}t2.ics"), ..Default::default() }],
        ..Default::default()
    };
    let res = s.run("sync.applyDavUploaded", &json!({"result": del_uploaded})).unwrap();
    assert_eq!(res["applied"], 1);
    assert!(s.mailbox.task_gone.is_empty());

    // 6. Server removes t1 via change.gone.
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
fn view_task_account_and_task_list_filter_dav_tasks() {
    const LIST_A: &str = "https://dav.example.org/cal/ada/list-a/";
    const LIST_B: &str = "https://dav.example.org/cal/ada/list-b/";
    let (mut s, id) = session();
    s.dav_writes = true;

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

    // tasks.new without explicit list uses the active view.taskList.
    let new_id = s.run("tasks.new", &json!({"title": "Created In B"})).unwrap()["id"].as_u64().unwrap();
    assert_eq!(s.mailbox.tasks[&new_id].list, LIST_B);

    let list_b_after = s.run("tasks.list", &json!({})).unwrap();
    assert_eq!(list_b_after["tasks"].as_array().unwrap().len(), 2);

    // Unknown list href is rejected.
    assert!(s.run("view.taskList", &json!({"value": "https://dav.example.org/cal/ada/missing/"})).is_err());

    // view.taskList with null clears the list filter so both lists show again.
    s.run("view.taskList", &json!({"value": null})).unwrap();
    assert_eq!(s.view.task_list, None);
    let all_after = s.run("tasks.list", &json!({})).unwrap();
    assert_eq!(all_after["tasks"].as_array().unwrap().len(), 3);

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
    s.dav_writes = true;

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
fn tasks_new_under_read_only_task_list_falls_back_and_explicit_refuses() {
    const WRITABLE: &str = "https://dav.example.org/cal/ada/writable/";
    const READONLY: &str = "https://dav.example.org/cal/ada/readonly/";
    let (mut s, id) = session();
    s.dav_writes = true;

    let listing = DavListing {
        task_lists: vec![
            mailcraft_model::DavCalendar { href: WRITABLE.into(), name: "Writable".into(), components: vec!["VTODO".into()], ..Default::default() },
            mailcraft_model::DavCalendar {
                href: READONLY.into(),
                name: "ReadOnly".into(),
                read_only: true,
                components: vec!["VTODO".into()],
                ..Default::default()
            },
        ],
        complete: true,
        ..Default::default()
    };
    apply(&mut s, id, Some(listing), vec![]);

    // Explicit read-only list is refused.
    assert!(s.run("tasks.new", &json!({"title": "Nope", "list": READONLY})).is_err());

    // Implicit view.taskList on read-only list falls back to writable default list and reveal clears task_list.
    s.run("view.taskList", &json!({"value": READONLY})).unwrap();
    assert_eq!(s.view.task_list.as_deref(), Some(READONLY));
    let t1 = s.run("tasks.new", &json!({"title": "Fallback Writable"})).unwrap()["id"].as_u64().unwrap();
    assert_eq!(s.mailbox.tasks[&t1].origin.account, id);
    assert_eq!(s.mailbox.tasks[&t1].list, WRITABLE);
    assert_eq!(s.view.task_list, None);

    // When dav_writes is off (no writable list), implicit read-only view.taskList falls back to local (account 0)
    // and reveal clears task_list.
    s.dav_writes = false;
    s.run("view.taskList", &json!({"value": READONLY})).unwrap();
    let t2 = s.run("tasks.new", &json!({"title": "Fallback Local"})).unwrap()["id"].as_u64().unwrap();
    assert_eq!(s.mailbox.tasks[&t2].origin.account, 0);
    assert_eq!(s.mailbox.tasks[&t2].list, "");
    assert_eq!(s.view.task_list, None);
}

#[test]
fn calendar_new_prefers_default_calendar_id_over_current_calendar() {
    let mut s = Session::new(mailcraft_model::Mailbox::default());
    let cal_a = s.mailbox.alloc_id();
    s.mailbox.calendars.push(mailcraft_model::Calendar { id: cal_a, name: "Cal A".into(), visible: true, ..Default::default() });
    let cal_b = s.mailbox.alloc_id();
    s.mailbox.calendars.push(mailcraft_model::Calendar { id: cal_b, name: "Cal B".into(), visible: true, ..Default::default() });
    s.run("calendar.setCurrent", &json!({"id": cal_a})).unwrap();
    s.run("calendar.setDefault", &json!({"calendar": cal_b})).unwrap();

    let ev_default = s.run("calendar.new", &json!({"title": "Defaulted"})).unwrap()["id"].as_u64().unwrap();
    assert_eq!(s.mailbox.event(ev_default).unwrap().calendar, cal_b);

    let ev_explicit = s.run("calendar.new", &json!({"title": "Explicit", "calendar": cal_a})).unwrap()["id"].as_u64().unwrap();
    assert_eq!(s.mailbox.event(ev_explicit).unwrap().calendar, cal_a);
}

#[test]
fn people_keeps_contacts_requires_discovered_carddav_collection() {
    let mut s = Session::new(mailcraft_model::Mailbox::default());
    s.dav_enabled = true;
    let dav_id = s.run("account.davAdd", &json!({"name": "DAV", "calendarHomes": ["https://dav.example.org/cal/"]})).unwrap()["id"].as_u64().unwrap();
    assert!(!crate::cmd::people::keeps_contacts(&s.mailbox, dav_id));

    let book_listing = DavListing {
        addressbooks: vec![mailcraft_model::DavCalendar {
            href: "https://dav.example.org/card/book/".into(),
            name: "Book".into(),
            ..Default::default()
        }],
        complete: true,
        ..Default::default()
    };
    let download = DavDownload {
        account: dav_id,
        email: String::new(),
        server: server_of(&s, dav_id),
        listing: Some(book_listing),
        collections: vec![],
        ..Default::default()
    };
    s.run("sync.applyDav", &json!({"result": download})).unwrap();
    assert!(crate::cmd::people::keeps_contacts(&s.mailbox, dav_id));
}

#[test]
fn default_contact_folder_respects_explicit_local_zero() {
    let (mut s, id) = session();
    s.dav_writes = true;
    s.run(
        "account.davSet",
        &json!({"id": id, "calendarHomes": ["https://dav.example.org/cal/ada/"], "contactHomes": ["https://dav.example.org/card/"]}),
    )
    .unwrap();
    let book_listing = DavListing {
        addressbooks: vec![mailcraft_model::DavCalendar {
            href: "https://dav.example.org/card/book/".into(),
            name: "Book".into(),
            ..Default::default()
        }],
        complete: true,
        ..Default::default()
    };
    apply(&mut s, id, Some(book_listing), vec![]);
    let remote_folder = s.mailbox.contact_folders.iter().find(|f| f.account == id).unwrap().id;
    assert_eq!(crate::cmd::contacts_remote::default_contact_folder(&s), Ok(remote_folder));
    s.run("contacts.setDefault", &json!({"folder": 0})).unwrap();
    assert_eq!(crate::cmd::contacts_remote::default_contact_folder(&s), Ok(0));
}

#[test]
fn view_task_list_account_param_and_dav_off_and_from_message() {
    const LIST_A: &str = "https://dav.example.org/cal/a/tasks/";
    let (mut s, id) = session();
    s.dav_writes = true;
    let listing = DavListing {
        task_lists: vec![mailcraft_model::DavCalendar {
            href: LIST_A.into(),
            name: "Work".into(),
            components: vec!["VTODO".into()],
            ..Default::default()
        }],
        complete: true,
        ..Default::default()
    };
    apply(&mut s, id, Some(listing), vec![]);

    s.run("view.taskList", &json!({"value": LIST_A, "account": id})).unwrap();
    assert_eq!(s.view.task_list.as_deref(), Some(LIST_A));

    let folder_id = s.mailbox.folders.iter().find(|f| f.account == id).unwrap().id;
    let msg_id = s
        .mailbox
        .add_message(mailcraft_model::Message { account: id, folder: folder_id, subject: "Follow up".into(), ..Default::default() })
        .unwrap();
    let tid = s.run("tasks.fromMessage", &json!({"id": msg_id})).unwrap()["id"].as_u64().unwrap();
    assert_eq!(s.mailbox.task(tid).unwrap().list, LIST_A);
    assert_eq!(s.view.task_list.as_deref(), Some(LIST_A));

    s.run("account.davOff", &json!({"id": id})).unwrap();
    assert_eq!(s.view.task_list, None);
}

#[test]
fn dav_sync_tasks_synced_stable_create_conflict_and_snapshot() {
    const TASKS: &str = "https://dav.example.org/cal/ada/tasks/";
    let (mut s, id) = session();
    s.dav_writes = true;
    let listing = DavListing {
        task_lists: vec![mailcraft_model::DavCalendar {
            href: TASKS.into(),
            name: "Tasks".into(),
            components: vec!["VEVENT".into(), "VTODO".into()],
            ..Default::default()
        }],
        complete: true,
        ..Default::default()
    };
    apply(&mut s, id, Some(listing), vec![]);

    // Seed a sync_token while tasks_synced is still false: davRequest must clear it.
    s.mailbox.account_mut(id).unwrap().dav.as_mut().unwrap().collections[0].sync_token = "old-tok".into();
    let ask = s.run("sync.davRequest", &json!({"account": id})).unwrap();
    assert_eq!(ask["ask"]["collections"][0]["syncToken"], "");

    // Complete read marks tasks_synced = true.
    let read = DavRead {
        href: TASKS.into(),
        state: DavReadState::Read,
        complete: true,
        sync_token: "tok-2".into(),
        ctag: "ct-2".into(),
        ..Default::default()
    };
    apply(&mut s, id, None, vec![read]);
    let col = &s.mailbox.account(id).unwrap().dav.as_ref().unwrap().collections[0];
    assert!(col.tasks_synced);
    assert_eq!(col.sync_token, "tok-2");

    // Create task: href is deterministic across retries, and post-davChanges edit is preserved.
    let tid = s.run("tasks.new", &json!({"title": "V1", "account": id, "list": TASKS})).unwrap()["id"].as_u64().unwrap();
    let op1 = s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"]["ops"][0].clone();
    s.rev();
    let op2 = s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"]["ops"][0].clone();
    assert_eq!(op1["href"], op2["href"]);

    // Edit locally before applyDavUploaded arrives.
    s.run("tasks.edit", &json!({"id": tid, "title": "V2"})).unwrap();
    let uploaded = mailcraft_model::DavUploaded {
        account: id,
        email: "ada@example.org".into(),
        server: server_of(&s, id),
        generation: s.dav_generation.get(&id).copied().unwrap_or(0),
        items: vec![mailcraft_model::DavUploadedItem {
            id: tid,
            href: op1["href"].as_str().unwrap().into(),
            new_etag: "\"e1\"".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    s.run("sync.applyDavUploaded", &json!({"result": uploaded})).unwrap();
    // Next davChanges must still emit an Update for "V2".
    let next_ops = s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"]["ops"].as_array().unwrap().clone();
    assert_eq!(next_ops.len(), 1);
    assert_eq!(next_ops[0]["kind"], "update");
    assert!(next_ops[0]["raw"].as_str().unwrap().contains("SUMMARY:V2"));

    // Conflict resets collection sync_token and ctag.
    let conflict_uploaded = mailcraft_model::DavUploaded {
        account: id,
        email: "ada@example.org".into(),
        server: server_of(&s, id),
        generation: s.dav_generation.get(&id).copied().unwrap_or(0),
        items: vec![mailcraft_model::DavUploadedItem {
            id: tid,
            href: next_ops[0]["href"].as_str().unwrap().into(),
            conflict: true,
            ..Default::default()
        }],
        ..Default::default()
    };
    s.run("sync.applyDavUploaded", &json!({"result": conflict_uploaded})).unwrap();
    let col = &s.mailbox.account(id).unwrap().dav.as_ref().unwrap().collections[0];
    assert_eq!(col.sync_token, "");
    assert_eq!(col.ctag, "");

    // TaskGone without etag is not emitted; with etag it is emitted.
    s.mailbox.task_gone.push(mailcraft_model::TaskGone {
        account: id,
        id: format!("{TASKS}gone-no-etag.ics"),
        list: TASKS.into(),
        etag: String::new(),
    });
    assert!(s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"].is_null());
    s.mailbox.task_gone[0].etag = "\"e-gone\"".into();
    let del_ops = s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"]["ops"].as_array().unwrap().clone();
    assert_eq!(del_ops.len(), 1);
    assert_eq!(del_ops[0]["etag"], "\"e-gone\"");
}

#[test]
fn dav_account_off_and_set_preserve_other_accounts_task_list_with_same_href() {
    const SHARED_LIST: &str = "https://dav.example.org/cal/shared/tasks/";
    let (mut s, id1) = session();
    s.dav_writes = true;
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

    // tasks.new without explicit account resolves SHARED_LIST in id2, not id1.
    let tid = s.run("tasks.new", &json!({"title": "In bob"})).unwrap()["id"].as_u64().unwrap();
    assert_eq!(s.mailbox.task(tid).unwrap().origin.account, id2);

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
fn people_keeps_contacts_recognizes_imap_with_carddav() {
    const BOOK: &str = "https://dav.example.org/card/ada/contacts/";
    let (mut s, id) = session();
    s.run("account.davSet", &json!({"id": id, "contactHomes": ["https://dav.example.org/card/ada/"]})).unwrap();
    assert!(!crate::cmd::people::keeps_contacts(&s.mailbox, id));

    let listing = DavListing {
        addressbooks: vec![mailcraft_model::DavCalendar { href: BOOK.into(), name: "Contacts".into(), ..Default::default() }],
        complete: true,
        ..Default::default()
    };
    apply(&mut s, id, Some(listing), vec![]);
    assert!(crate::cmd::people::keeps_contacts(&s.mailbox, id));
}

#[test]
fn dav_create_deleted_locally_during_upload_schedules_remote_delete() {
    const TASKS: &str = "https://dav.example.org/cal/ada/tasks/";
    let (mut s, id) = session();
    s.dav_writes = true;
    let listing = DavListing {
        calendars: vec![mailcraft_model::DavCalendar { href: COLLECTION.into(), name: "Work".into(), ..Default::default() }],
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

    let cal_id = s.mailbox.calendars.iter().find(|c| c.origin.id == COLLECTION).unwrap().id;
    let eid = s
        .run("calendar.new", &json!({"calendar": cal_id, "title": "Temp", "start": "2026-11-10T10:00:00Z", "end": "2026-11-10T11:00:00Z"}))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let tid = s.run("tasks.new", &json!({"title": "TempTask", "account": id, "list": TASKS})).unwrap()["id"].as_u64().unwrap();

    let ops = s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"]["ops"].as_array().unwrap().clone();
    assert_eq!(ops.len(), 2);
    let ev_href = ops.iter().find(|o| o["id"] == eid).unwrap()["href"].as_str().unwrap().to_string();
    let task_href = ops.iter().find(|o| o["id"] == tid).unwrap()["href"].as_str().unwrap().to_string();

    // Delete both locally while the Create upload is in flight.
    s.run("calendar.delete", &json!({"id": eid})).unwrap();
    s.run("tasks.delete", &json!({"id": tid})).unwrap();
    assert!(s.mailbox.event_changes.is_empty());
    assert!(s.mailbox.task_gone.is_empty());

    // Never-sent unknown id must NOT schedule a remote delete.
    let uploaded = mailcraft_model::DavUploaded {
        account: id,
        email: "ada@example.org".into(),
        server: server_of(&s, id),
        generation: s.dav_generation.get(&id).copied().unwrap_or(0),
        items: vec![
            mailcraft_model::DavUploadedItem { id: eid, href: ev_href.clone(), new_etag: "\"e-ev\"".into(), ..Default::default() },
            mailcraft_model::DavUploadedItem { id: tid, href: task_href.clone(), new_etag: "\"e-tk\"".into(), ..Default::default() },
            mailcraft_model::DavUploadedItem {
                id: 999_999,
                href: format!("{COLLECTION}never.ics"),
                new_etag: "\"e-no\"".into(),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    s.run("sync.applyDavUploaded", &json!({"result": uploaded})).unwrap();

    assert_eq!(s.mailbox.event_changes.len(), 1);
    assert_eq!(s.mailbox.event_changes[0].kind, mailcraft_model::remote::EventChangeKind::Delete);
    assert_eq!(s.mailbox.event_changes[0].remote, ev_href);
    assert_eq!(s.mailbox.task_gone.len(), 1);
    assert_eq!(s.mailbox.task_gone[0].id, task_href);
    assert_eq!(s.mailbox.task_gone[0].etag, "\"e-tk\"");

    let del_ops = s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"]["ops"].as_array().unwrap().clone();
    assert_eq!(del_ops.len(), 2);
    assert!(del_ops.iter().all(|o| o["kind"] == "delete"));
}

#[test]
fn dav_update_replaced_by_delete_during_upload_keeps_delete_with_new_etag() {
    let (mut s, id) = session();
    s.dav_writes = true;
    apply(&mut s, id, Some(listing()), vec![read(vec![change("one.ics", "\"e1\"", &event("u1", 10, "One"))], true, true, "t1")]);

    let eid = s.mailbox.events.values().next().unwrap().id;
    s.run("calendar.edit", &json!({"id": eid, "title": "Edited"})).unwrap();
    let ops = s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"]["ops"].as_array().unwrap().clone();
    assert_eq!(ops.len(), 1);
    assert_eq!(ops[0]["kind"], "update");

    // Delete locally while the Update upload is in flight.
    s.run("calendar.delete", &json!({"id": eid})).unwrap();
    assert_eq!(s.mailbox.event_changes.len(), 1);
    assert_eq!(s.mailbox.event_changes[0].kind, mailcraft_model::remote::EventChangeKind::Delete);

    let uploaded = mailcraft_model::DavUploaded {
        account: id,
        email: "ada@example.org".into(),
        server: server_of(&s, id),
        generation: s.dav_generation.get(&id).copied().unwrap_or(0),
        items: vec![mailcraft_model::DavUploadedItem {
            id: eid,
            href: ops[0]["href"].as_str().unwrap().into(),
            new_etag: "\"e2\"".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    s.run("sync.applyDavUploaded", &json!({"result": uploaded})).unwrap();

    // Delete must remain queued with the new ETag so the next upload deletes it on the server.
    assert_eq!(s.mailbox.event_changes.len(), 1);
    assert_eq!(s.mailbox.event_changes[0].kind, mailcraft_model::remote::EventChangeKind::Delete);
    assert_eq!(s.mailbox.event_changes[0].base.as_ref().unwrap().origin.change_key, "\"e2\"");

    let next_ops = s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"]["ops"].as_array().unwrap().clone();
    assert_eq!(next_ops.len(), 1);
    assert_eq!(next_ops[0]["kind"], "delete");
    assert_eq!(next_ops[0]["etag"], "\"e2\"");
}

#[test]
fn task_reveal_switches_task_list_account_when_two_accounts_share_href() {
    const SHARED_LIST: &str = "https://dav.example.org/cal/shared/tasks/";
    let (mut s, id1) = session();
    s.dav_writes = true;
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

    // Creating a task in id1 on the same SHARED_LIST href must switch task_list_account to id1.
    let tid = s.run("tasks.new", &json!({"title": "In ada", "account": id1, "list": SHARED_LIST})).unwrap()["id"].as_u64().unwrap();
    assert_eq!(s.mailbox.task(tid).unwrap().origin.account, id1);
    assert_eq!(s.view.task_account, mailcraft_model::AccountChoice::Account(id1));
    assert_eq!(s.view.task_list.as_deref(), Some(SHARED_LIST));
    assert_eq!(s.view.task_list_account, Some(id1));
}

#[test]
fn task_reveal_updates_task_list_account_under_all_accounts_when_two_accounts_share_href() {
    const SHARED_LIST: &str = "https://dav.example.org/cal/shared/tasks/";
    let (mut s, id1) = session();
    s.dav_writes = true;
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
    s.view.task_account = mailcraft_model::AccountChoice::All;
    assert_eq!(s.view.task_account, mailcraft_model::AccountChoice::All);
    assert_eq!(s.view.task_list.as_deref(), Some(SHARED_LIST));
    assert_eq!(s.view.task_list_account, Some(id2));

    let tid = s.run("tasks.new", &json!({"title": "In ada", "account": id1, "list": SHARED_LIST})).unwrap()["id"].as_u64().unwrap();
    assert_eq!(s.mailbox.task(tid).unwrap().origin.account, id1);
    assert_eq!(s.view.task_account, mailcraft_model::AccountChoice::All);
    assert_eq!(s.view.task_list.as_deref(), Some(SHARED_LIST));
    assert_eq!(s.view.task_list_account, Some(id1));
}

#[test]
fn dav_failed_update_then_delete_without_etag_clears_delete_change() {
    let (mut s, id) = session();
    s.dav_writes = true;
    apply(&mut s, id, Some(listing()), vec![read(vec![change("one.ics", "\"e1\"", &event("u1", 10, "One"))], true, true, "t1")]);

    let eid = s.mailbox.events.values().next().unwrap().id;
    s.run("calendar.edit", &json!({"id": eid, "title": "Edited"})).unwrap();
    let ops = s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"]["ops"].as_array().unwrap().clone();
    assert_eq!(ops.len(), 1);
    assert_eq!(ops[0]["kind"], "update");
    let href = ops[0]["href"].as_str().unwrap().to_string();

    // Update fails on the server, leaving the Update snapshot in dav_sent.
    let failed_upload = mailcraft_model::DavUploaded {
        account: id,
        email: "ada@example.org".into(),
        server: server_of(&s, id),
        generation: s.dav_generation.get(&id).copied().unwrap_or(0),
        items: vec![mailcraft_model::DavUploadedItem { id: eid, href: href.clone(), problem: DavProblem::Busy, ..Default::default() }],
        ..Default::default()
    };
    let res = s.run("sync.applyDavUploaded", &json!({"result": failed_upload})).unwrap();
    assert_eq!(res["failed"], 1);

    // Delete locally and plan the DELETE; dav_sent must be updated to Delete.
    s.run("calendar.delete", &json!({"id": eid})).unwrap();
    let del_ops = s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"]["ops"].as_array().unwrap().clone();
    assert_eq!(del_ops.len(), 1);
    assert_eq!(del_ops[0]["kind"], "delete");

    // DELETE succeeds with no ETag: must clear the Delete change rather than treating it as a late Update.
    let del_uploaded = mailcraft_model::DavUploaded {
        account: id,
        email: "ada@example.org".into(),
        server: server_of(&s, id),
        generation: s.dav_generation.get(&id).copied().unwrap_or(0),
        items: vec![mailcraft_model::DavUploadedItem { id: eid, href, new_etag: String::new(), ..Default::default() }],
        ..Default::default()
    };
    let res = s.run("sync.applyDavUploaded", &json!({"result": del_uploaded})).unwrap();
    assert_eq!(res["applied"], 1);
    assert!(s.mailbox.event_changes.is_empty());
    assert!(s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"].is_null());
}

#[test]
fn dav_cleanup_delete_in_flight_plus_undo_keeps_create_queued() {
    let (mut s, id) = session();
    s.dav_writes = true;
    apply(&mut s, id, Some(listing()), vec![]);

    let cal_id = s.mailbox.calendars.iter().find(|c| c.origin.id == COLLECTION).unwrap().id;
    let eid = s
        .run("calendar.new", &json!({"calendar": cal_id, "title": "Temp", "start": "2026-11-10T10:00:00Z", "end": "2026-11-10T11:00:00Z"}))
        .unwrap()["id"]
        .as_u64()
        .unwrap();

    let ops = s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"]["ops"].as_array().unwrap().clone();
    assert_eq!(ops.len(), 1);
    let ev_href = ops[0]["href"].as_str().unwrap().to_string();

    // Delete locally while Create is in flight, then finish Create -> schedules cleanup Delete.
    s.run("calendar.delete", &json!({"id": eid})).unwrap();
    let create_uploaded = mailcraft_model::DavUploaded {
        account: id,
        email: "ada@example.org".into(),
        server: server_of(&s, id),
        generation: s.dav_generation.get(&id).copied().unwrap_or(0),
        items: vec![mailcraft_model::DavUploadedItem { id: eid, href: ev_href.clone(), new_etag: "\"e1\"".into(), ..Default::default() }],
        ..Default::default()
    };
    s.run("sync.applyDavUploaded", &json!({"result": create_uploaded})).unwrap();
    assert_eq!(s.mailbox.event_changes.len(), 1);
    assert_eq!(s.mailbox.event_changes[0].kind, mailcraft_model::remote::EventChangeKind::Delete);

    // Plan the cleanup DELETE.
    let del_ops = s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"]["ops"].as_array().unwrap().clone();
    assert_eq!(del_ops.len(), 1);
    assert_eq!(del_ops[0]["kind"], "delete");

    // Undo restores the event as Create while the cleanup DELETE is in flight.
    s.run("edit.undo", &json!({})).unwrap();
    assert!(s.mailbox.event(eid).is_some());
    assert_eq!(s.mailbox.event_changes.len(), 1);
    assert_eq!(s.mailbox.event_changes[0].kind, mailcraft_model::remote::EventChangeKind::Create);
    let origin_before = s.mailbox.event(eid).unwrap().origin.clone();

    // Cleanup DELETE finishes: must NOT ack/drop the restored Create, flip it to Update, or count it as applied.
    let del_uploaded = mailcraft_model::DavUploaded {
        account: id,
        email: "ada@example.org".into(),
        server: server_of(&s, id),
        generation: s.dav_generation.get(&id).copied().unwrap_or(0),
        items: vec![mailcraft_model::DavUploadedItem { id: eid, href: ev_href, new_etag: String::new(), ..Default::default() }],
        ..Default::default()
    };
    let res = s.run("sync.applyDavUploaded", &json!({"result": del_uploaded})).unwrap();
    assert_eq!(res["applied"], 0);
    assert_eq!(s.mailbox.event_changes.len(), 1);
    assert_eq!(s.mailbox.event_changes[0].kind, mailcraft_model::remote::EventChangeKind::Create);
    assert_eq!(s.mailbox.event(eid).unwrap().origin, origin_before);

    // Next sync.davChanges must schedule a Create PUT for the restored event.
    let next_ops = s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"]["ops"].as_array().unwrap().clone();
    assert_eq!(next_ops.len(), 1);
    assert_eq!(next_ops[0]["kind"], "create");
}

#[test]
fn dav_cleanup_delete_in_flight_plus_undo_with_gone_keeps_create_queued() {
    let (mut s, id) = session();
    s.dav_writes = true;
    apply(&mut s, id, Some(listing()), vec![]);

    let cal_id = s.mailbox.calendars.iter().find(|c| c.origin.id == COLLECTION).unwrap().id;
    let eid = s
        .run("calendar.new", &json!({"calendar": cal_id, "title": "Temp", "start": "2026-11-10T10:00:00Z", "end": "2026-11-10T11:00:00Z"}))
        .unwrap()["id"]
        .as_u64()
        .unwrap();

    let ops = s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"]["ops"].as_array().unwrap().clone();
    let ev_href = ops[0]["href"].as_str().unwrap().to_string();

    s.run("calendar.delete", &json!({"id": eid})).unwrap();
    let create_uploaded = mailcraft_model::DavUploaded {
        account: id,
        email: "ada@example.org".into(),
        server: server_of(&s, id),
        generation: s.dav_generation.get(&id).copied().unwrap_or(0),
        items: vec![mailcraft_model::DavUploadedItem { id: eid, href: ev_href.clone(), new_etag: "\"e1\"".into(), ..Default::default() }],
        ..Default::default()
    };
    s.run("sync.applyDavUploaded", &json!({"result": create_uploaded})).unwrap();

    let del_ops = s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"]["ops"].as_array().unwrap().clone();
    assert_eq!(del_ops[0]["kind"], "delete");

    s.run("edit.undo", &json!({})).unwrap();
    assert_eq!(s.mailbox.event_changes[0].kind, mailcraft_model::remote::EventChangeKind::Create);

    let del_gone = mailcraft_model::DavUploaded {
        account: id,
        email: "ada@example.org".into(),
        server: server_of(&s, id),
        generation: s.dav_generation.get(&id).copied().unwrap_or(0),
        items: vec![mailcraft_model::DavUploadedItem { id: eid, href: ev_href, gone: true, ..Default::default() }],
        ..Default::default()
    };
    let res = s.run("sync.applyDavUploaded", &json!({"result": del_gone})).unwrap();
    assert_eq!(res["gone"], 0);
    assert!(s.mailbox.event(eid).is_some());
    assert_eq!(s.mailbox.event_changes.len(), 1);
    assert_eq!(s.mailbox.event_changes[0].kind, mailcraft_model::remote::EventChangeKind::Create);
}

#[test]
fn dav_conflict_with_newer_local_edit_preserves_pending_changes() {
    const TASKS: &str = "https://dav.example.org/cal/ada/tasks/";
    let (mut s, id) = session();
    s.dav_writes = true;
    let list = DavListing {
        calendars: listing().calendars,
        task_lists: vec![mailcraft_model::DavCalendar {
            href: TASKS.into(),
            name: "Tasks".into(),
            components: vec!["VTODO".into()],
            ..Default::default()
        }],
        complete: true,
        ..Default::default()
    };
    apply(&mut s, id, Some(list), vec![read(vec![change("one.ics", "\"e1\"", &event("u1", 10, "One"))], true, true, "t1")]);

    let eid = s.mailbox.events.values().next().unwrap().id;
    let tid = s.run("tasks.new", &json!({"title": "T1", "account": id, "list": TASKS})).unwrap()["id"].as_u64().unwrap();
    let ops = s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"]["ops"].as_array().unwrap().clone();
    let task_href = ops[0]["href"].as_str().unwrap().to_string();
    let created = mailcraft_model::DavUploaded {
        account: id,
        email: "ada@example.org".into(),
        server: server_of(&s, id),
        generation: s.dav_generation.get(&id).copied().unwrap_or(0),
        items: vec![mailcraft_model::DavUploadedItem { id: tid, href: task_href.clone(), new_etag: "\"te1\"".into(), ..Default::default() }],
        ..Default::default()
    };
    s.run("sync.applyDavUploaded", &json!({"result": created})).unwrap();

    // Queue updates for both event and task, then edit both again after davChanges.
    s.run("calendar.edit", &json!({"id": eid, "title": "Ev1"})).unwrap();
    s.run("tasks.edit", &json!({"id": tid, "title": "T2"})).unwrap();
    let up_ops = s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"]["ops"].as_array().unwrap().clone();
    let ev_href = up_ops.iter().find(|o| o["id"] == eid).unwrap()["href"].as_str().unwrap().to_string();
    s.run("calendar.edit", &json!({"id": eid, "title": "Ev2"})).unwrap();
    s.run("tasks.edit", &json!({"id": tid, "title": "T3"})).unwrap();

    let conflict_uploaded = mailcraft_model::DavUploaded {
        account: id,
        email: "ada@example.org".into(),
        server: server_of(&s, id),
        generation: s.dav_generation.get(&id).copied().unwrap_or(0),
        items: vec![
            mailcraft_model::DavUploadedItem { id: eid, href: ev_href, conflict: true, ..Default::default() },
            mailcraft_model::DavUploadedItem { id: tid, href: task_href, conflict: true, ..Default::default() },
        ],
        ..Default::default()
    };
    let res = s.run("sync.applyDavUploaded", &json!({"result": conflict_uploaded})).unwrap();
    assert_eq!(res["conflicts"], 2);
    assert_eq!(s.mailbox.event_changes.len(), 1);
    assert_eq!(s.mailbox.event(eid).unwrap().title, "Ev2");
    let t = s.mailbox.task(tid).unwrap();
    assert_eq!(t.title, "T3");
    assert_ne!(t.synced.as_ref(), Some(&t.fields()));

    let next_ops = s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"]["ops"].as_array().unwrap().clone();
    assert_eq!(next_ops.len(), 2);
    assert!(next_ops.iter().any(|o| o["id"] == eid && o["raw"].as_str().unwrap().contains("SUMMARY:Ev2")));
    assert!(next_ops.iter().any(|o| o["id"] == tid && o["raw"].as_str().unwrap().contains("SUMMARY:T3")));
}

#[test]
fn dav_task_gone_after_update_keeps_task_gone_and_updates_etag() {
    const TASKS: &str = "https://dav.example.org/cal/ada/tasks/";
    let (mut s, id) = session();
    s.dav_writes = true;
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

    let tid = s.run("tasks.new", &json!({"title": "T1", "account": id, "list": TASKS})).unwrap()["id"].as_u64().unwrap();
    let create_ops = s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"]["ops"].as_array().unwrap().clone();
    let task_href = create_ops[0]["href"].as_str().unwrap().to_string();
    s.run(
        "sync.applyDavUploaded",
        &json!({"result": mailcraft_model::DavUploaded {
            account: id,
            email: "ada@example.org".into(),
            server: server_of(&s, id),
            generation: s.dav_generation.get(&id).copied().unwrap_or(0),
            items: vec![mailcraft_model::DavUploadedItem { id: tid, href: task_href.clone(), new_etag: "\"e1\"".into(), ..Default::default() }],
            ..Default::default()
        }}),
    )
    .unwrap();

    // Edit task, plan Update, then delete locally before applyDavUploaded arrives.
    s.run("tasks.edit", &json!({"id": tid, "title": "T2"})).unwrap();
    let up_ops = s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"]["ops"].as_array().unwrap().clone();
    assert_eq!(up_ops[0]["kind"], "update");
    s.run("tasks.delete", &json!({"id": tid})).unwrap();
    assert_eq!(s.mailbox.task_gone.len(), 1);

    let new_href = format!("{TASKS}moved.ics");
    s.run(
        "sync.applyDavUploaded",
        &json!({"result": mailcraft_model::DavUploaded {
            account: id,
            email: "ada@example.org".into(),
            server: server_of(&s, id),
            generation: s.dav_generation.get(&id).copied().unwrap_or(0),
            items: vec![mailcraft_model::DavUploadedItem {
                id: tid,
                href: task_href,
                new_href: new_href.clone(),
                new_etag: "\"e2\"".into(),
                ..Default::default()
            }],
            ..Default::default()
        }}),
    )
    .unwrap();
    assert_eq!(s.mailbox.task_gone.len(), 1);
    assert_eq!(s.mailbox.task_gone[0].id, new_href);
    assert_eq!(s.mailbox.task_gone[0].etag, "\"e2\"");

    // Next davChanges must emit DELETE with the updated href and etag.
    let del_ops = s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"]["ops"].as_array().unwrap().clone();
    assert_eq!(del_ops.len(), 1);
    assert_eq!(del_ops[0]["kind"], "delete");
    assert_eq!(del_ops[0]["href"], new_href);
    assert_eq!(del_ops[0]["etag"], "\"e2\"");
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
fn dav_gone_after_delete_with_undo_update_requeues_as_create() {
    const BOOK: &str = "https://dav.example.org/card/ada/personal/";
    let (mut s, id) = session();
    s.dav_writes = true;
    s.run("account.davSet", &json!({"id": id, "contactHomes": ["https://dav.example.org/card/ada/"]})).unwrap();
    let list = DavListing {
        calendars: listing().calendars,
        addressbooks: vec![mailcraft_model::DavCalendar { href: BOOK.into(), name: "Personal".into(), ..Default::default() }],
        complete: true,
        ..Default::default()
    };
    let ev_href = format!("{COLLECTION}ev1.ics");
    let ct_href = format!("{BOOK}ct1.vcf");
    apply(
        &mut s,
        id,
        Some(list),
        vec![
            read(vec![change("ev1.ics", "\"e1\"", &event("u-ev1", 10, "Ev1"))], true, true, "t1"),
            DavRead {
                href: BOOK.into(),
                state: DavReadState::Read,
                complete: true,
                sync_token: "ct1".into(),
                ctag: "cc1".into(),
                changes: vec![DavChange {
                    href: ct_href.clone(),
                    etag: "\"c1\"".into(),
                    raw: Some(vcard("u-ct1", "Alice", "alice@example.org")),
                    gone: false,
                }],
                members: Some(vec![ct_href.clone()]),
            },
        ],
    );

    let eid = s.mailbox.events.values().find(|e| e.origin.id == ev_href).unwrap().id;
    let cid = s.mailbox.contacts.values().find(|c| c.origin.id == ct_href).unwrap().id;

    // Edit event, then delete locally, plan DELETE upload, then Undo restores the Update.
    s.run("calendar.edit", &json!({"id": eid, "title": "Ev1 edited"})).unwrap();
    s.run("calendar.delete", &json!({"id": eid})).unwrap();
    let ev_ops = s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"]["ops"].as_array().unwrap().clone();
    assert_eq!(ev_ops.len(), 1);
    assert_eq!(ev_ops[0]["kind"], "delete");

    s.run("edit.undo", &json!({})).unwrap();
    let ev_ch = s.mailbox.event_changes.iter().find(|c| c.event == eid).expect("event_changes entry after undo");
    assert_eq!(ev_ch.kind, mailcraft_model::remote::EventChangeKind::Update);

    let ev_uploaded = mailcraft_model::DavUploaded {
        account: id,
        email: "ada@example.org".into(),
        server: server_of(&s, id),
        generation: s.dav_generation.get(&id).copied().unwrap_or(0),
        items: vec![mailcraft_model::DavUploadedItem { id: eid, href: ev_href.clone(), gone: true, ..Default::default() }],
        ..Default::default()
    };
    let res = s.run("sync.applyDavUploaded", &json!({"result": ev_uploaded})).unwrap();
    assert_eq!(res["gone"], 0);

    let ev = s.mailbox.event(eid).expect("event must be kept");
    assert!(ev.origin.id.is_empty());
    assert!(ev.origin.change_key.is_empty());
    let ev_ch = s.mailbox.event_changes.iter().find(|c| c.event == eid).unwrap();
    assert_eq!(ev_ch.kind, mailcraft_model::remote::EventChangeKind::Create);
    assert!(ev_ch.remote.is_empty());
    assert!(ev_ch.base.is_none());

    // Delete contact locally, plan DELETE upload, then Undo restores it and a local edit queues Change.
    s.run("people.delete", &json!({"id": cid})).unwrap();
    let ct_ops = s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"]["ops"].as_array().unwrap().clone();
    assert!(ct_ops.iter().any(|o| o["id"] == cid && o["kind"] == "delete"));

    s.run("edit.undo", &json!({})).unwrap();
    s.run("people.edit", &json!({"id": cid, "company": "Example Ltd"})).unwrap();
    let ct_ch = s.mailbox.contact_changes.iter().find(|c| c.contact == cid).expect("contact_changes entry after undo");
    assert_eq!(ct_ch.kind, mailcraft_model::contact_sync::ContactChangeKind::Change);

    let ct_uploaded = mailcraft_model::DavUploaded {
        account: id,
        email: "ada@example.org".into(),
        server: server_of(&s, id),
        generation: s.dav_generation.get(&id).copied().unwrap_or(0),
        items: vec![mailcraft_model::DavUploadedItem { id: cid, href: ct_href.clone(), gone: true, ..Default::default() }],
        ..Default::default()
    };
    let res = s.run("sync.applyDavUploaded", &json!({"result": ct_uploaded})).unwrap();
    assert_eq!(res["gone"], 0);

    let ct = s.mailbox.contact(cid).expect("contact must be kept");
    assert!(ct.origin.id.is_empty());
    assert!(ct.origin.change_key.is_empty());
    let ct_ch = s.mailbox.contact_changes.iter().find(|c| c.contact == cid).unwrap();
    assert_eq!(ct_ch.kind, mailcraft_model::contact_sync::ContactChangeKind::Create);
    assert!(ct_ch.remote.is_empty());
    assert!(ct_ch.base.is_none());
}

#[test]
fn dav_conflict_after_update_then_local_delete_preserves_pending_delete_and_clears_tokens() {
    const TASKS: &str = "https://dav.example.org/cal/ada/tasks/";
    let (mut s, id) = session();
    s.dav_writes = true;
    let list = DavListing {
        calendars: listing().calendars,
        task_lists: vec![mailcraft_model::DavCalendar {
            href: TASKS.into(),
            name: "Tasks".into(),
            components: vec!["VTODO".into()],
            ..Default::default()
        }],
        complete: true,
        ..Default::default()
    };
    apply(
        &mut s,
        id,
        Some(list),
        vec![
            read(vec![change("ev1.ics", "\"e1\"", &event("u1", 10, "One"))], true, true, "t1"),
            DavRead {
                href: TASKS.into(),
                state: DavReadState::Read,
                sync_token: "tt1".into(),
                ctag: "tc1".into(),
                complete: true,
                ..Default::default()
            },
        ],
    );
    let dav_before = s.mailbox.account(id).unwrap().dav.as_ref().unwrap();
    for col in &dav_before.collections {
        assert!(!col.sync_token.is_empty(), "expected non-empty sync_token before conflict for {}", col.href);
        assert!(!col.ctag.is_empty(), "expected non-empty ctag before conflict for {}", col.href);
    }

    let eid = s.mailbox.events.values().next().unwrap().id;
    let tid = s.run("tasks.new", &json!({"title": "T1", "account": id, "list": TASKS})).unwrap()["id"].as_u64().unwrap();
    let create_ops = s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"]["ops"].as_array().unwrap().clone();
    let task_href = create_ops[0]["href"].as_str().unwrap().to_string();
    s.run(
        "sync.applyDavUploaded",
        &json!({"result": mailcraft_model::DavUploaded {
            account: id,
            email: "ada@example.org".into(),
            server: server_of(&s, id),
            generation: s.dav_generation.get(&id).copied().unwrap_or(0),
            items: vec![mailcraft_model::DavUploadedItem { id: tid, href: task_href.clone(), new_etag: "\"te1\"".into(), ..Default::default() }],
            ..Default::default()
        }}),
    )
    .unwrap();

    // Queue Update for both event and task, plan upload, then delete both locally before 412 arrives.
    s.run("calendar.edit", &json!({"id": eid, "title": "Ev2"})).unwrap();
    s.run("tasks.edit", &json!({"id": tid, "title": "T2"})).unwrap();
    let up_ops = s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"]["ops"].as_array().unwrap().clone();
    let ev_href = up_ops.iter().find(|o| o["id"] == eid).unwrap()["href"].as_str().unwrap().to_string();

    s.run("calendar.delete", &json!({"id": eid})).unwrap();
    s.run("tasks.delete", &json!({"id": tid})).unwrap();

    let conflict_uploaded = mailcraft_model::DavUploaded {
        account: id,
        email: "ada@example.org".into(),
        server: server_of(&s, id),
        generation: s.dav_generation.get(&id).copied().unwrap_or(0),
        items: vec![
            mailcraft_model::DavUploadedItem { id: eid, href: ev_href.clone(), conflict: true, ..Default::default() },
            mailcraft_model::DavUploadedItem { id: tid, href: task_href.clone(), conflict: true, ..Default::default() },
        ],
        ..Default::default()
    };
    let res = s.run("sync.applyDavUploaded", &json!({"result": conflict_uploaded})).unwrap();
    assert_eq!(res["conflicts"], 2);

    assert_eq!(s.mailbox.event_changes.len(), 1);
    assert_eq!(s.mailbox.event_changes[0].kind, mailcraft_model::remote::EventChangeKind::Delete);
    assert!(s.mailbox.event_changes[0].base.as_ref().is_some_and(|b| b.origin.change_key.is_empty()));

    assert_eq!(s.mailbox.task_gone.len(), 1);
    assert!(s.mailbox.task_gone[0].etag.is_empty(), "stale etag cleared so next DELETE waits for fresh ETag");
    assert!(s.dav_seen.get(&id).is_none_or(|seen| !seen.contains_key(&task_href)));

    let dav = s.mailbox.account(id).unwrap().dav.as_ref().unwrap();
    for col in &dav.collections {
        assert!(col.sync_token.is_empty());
        assert!(col.ctag.is_empty());
    }
    // Both event and task DELETEs must wait until pull provides a fresh ETag (no If-Match bypass).
    assert!(s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"].is_null());
}

#[test]
fn dav_whole_books_allows_contact_homes_listed_when_listing_incomplete() {
    const BOOK: &str = "https://dav.example.org/card/ada/personal/";
    let (mut s, id) = session();
    s.run("account.davSet", &json!({"id": id, "contactHomes": ["https://dav.example.org/card/ada/"]})).unwrap();

    // First sync discovers the address book.
    let first_list = DavListing {
        calendars: listing().calendars,
        addressbooks: vec![mailcraft_model::DavCalendar { href: BOOK.into(), name: "Personal".into(), ..Default::default() }],
        complete: true,
        contact_homes_listed: true,
        ..Default::default()
    };
    apply(&mut s, id, Some(first_list), vec![]);
    assert!(s.mailbox.contact_folders.iter().any(|f| f.account == id && f.remote == BOOK));

    // Next sync: calendar homes failed (complete: false), but contact_homes_listed is true and addressbooks is empty.
    let partial_list =
        DavListing { calendars: listing().calendars, addressbooks: vec![], complete: false, contact_homes_listed: true, ..Default::default() };
    apply(&mut s, id, Some(partial_list), vec![]);
    assert!(
        !s.mailbox.contact_folders.iter().any(|f| f.account == id && f.remote == BOOK),
        "empty addressbooks with contact_homes_listed: true must remove gone addressbooks even when complete is false"
    );
}

#[test]
fn tasks_remote_excludes_dav_assigned_tasks_from_microsoft_creates() {
    const TASKS: &str = "https://dav.example.org/cal/ada/tasks/";
    let (mut s, id) = session();
    s.dav_writes = true;
    s.mailbox.account_mut(id).unwrap().oauth =
        Some(mailcraft_model::OAuth { provider: mailcraft_model::OAuthProvider::Microsoft, ..Default::default() });
    let ms_tid = s.run("tasks.new", &json!({"title": "MS task", "account": id})).unwrap()["id"].as_u64().unwrap();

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

    let dav_tid = s.run("tasks.new", &json!({"title": "DAV task", "account": id, "list": TASKS})).unwrap()["id"].as_u64().unwrap();
    assert_ne!(dav_tid, ms_tid);

    let upload = crate::cmd::tasks_remote::task_upload(&s.mailbox, id).unwrap();
    assert_eq!(upload.ops.len(), 1);
    assert_eq!(upload.ops[0].task, ms_tid);
}

#[test]
fn tasks_remote_excludes_dav_from_delete_known_and_same_todo() {
    const TASKS: &str = "https://dav.example.org/cal/ada/tasks/";
    let (mut s, id) = session();
    s.dav_writes = true;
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

    // 1. Clean DAV task (synced via CalDAV) + pending DAV task (local, assigned to TASKS) + DAV TaskGone + MS TaskGone.
    let dav_clean_id = s.mailbox.add_task(mailcraft_model::Task {
        title: "Clean DAV".into(),
        origin: mailcraft_model::Origin { account: id, id: format!("{TASKS}clean.ics"), change_key: "\"de1\"".into(), ..Default::default() },
        list: TASKS.into(),
        synced: Some(mailcraft_model::TaskFields { title: "Clean DAV".into(), ..Default::default() }),
        ..Default::default()
    });
    let dav_pending_id = s.run("tasks.new", &json!({"title": "Twin Title", "account": id, "list": TASKS})).unwrap()["id"].as_u64().unwrap();
    s.mailbox.task_gone.push(mailcraft_model::TaskGone {
        account: id,
        id: format!("{TASKS}gone-dav.ics"),
        list: TASKS.into(),
        etag: "\"de2\"".into(),
    });
    s.mailbox.task_gone.push(mailcraft_model::TaskGone { account: id, id: "ms-gone-1".into(), list: "L1".into(), ..Default::default() });

    // Delete: Microsoft task_upload must only emit ms-gone-1, never the DAV tombstone.
    let upload = crate::cmd::tasks_remote::task_upload(&s.mailbox, id).unwrap();
    assert_eq!(upload.ops.len(), 1);
    assert_eq!(upload.ops[0].kind, mailcraft_model::remote_tasks::TaskOpKind::Delete);
    assert_eq!(upload.ops[0].id, "ms-gone-1");

    // known & same_todo: a complete Microsoft download without Clean DAV and with "Twin Title"
    // must NOT delete/clear Clean DAV and must NOT adopt the pending DAV task.
    let download = mailcraft_model::remote_tasks::TasksDownload {
        account: id,
        email: "ada@example.org".into(),
        complete: true,
        lists: vec![mailcraft_model::remote_tasks::RemoteTaskList { id: "L1".into(), complete: true, ..Default::default() }],
        tasks: vec![mailcraft_model::remote_tasks::RemoteTask {
            id: "ms-twin-1".into(),
            list: "L1".into(),
            change_key: "ck-1".into(),
            title: "Twin Title".into(),
            ..Default::default()
        }],
    };
    let merged = crate::cmd::tasks_remote::merge_tasks(&mut s.mailbox, &download).unwrap();
    assert_eq!(merged.removed, 0);
    assert_eq!(merged.added, 1);

    let dav_clean = s.mailbox.task(dav_clean_id).expect("clean DAV task must remain");
    assert_eq!(dav_clean.origin.id, format!("{TASKS}clean.ics"));
    assert_eq!(dav_clean.list, TASKS);
    assert!(dav_clean.synced.is_some());

    let dav_pending = s.mailbox.task(dav_pending_id).expect("pending DAV task must remain");
    assert!(dav_pending.origin.id.is_empty(), "pending DAV task must not be adopted by Microsoft twin-matching");
    assert_eq!(dav_pending.list, TASKS);
}

#[test]
fn dav_sync_excludes_default_vtodo_fallback_for_microsoft_account() {
    const TASKS: &str = "https://dav.example.org/cal/ada/tasks/";
    let (mut s, id) = session();
    s.dav_writes = true;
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

    let ms_tid = s.mailbox.add_task(mailcraft_model::Task {
        title: "MS empty list".into(),
        origin: mailcraft_model::Origin { account: id, ..Default::default() },
        ..Default::default()
    });
    assert!(s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"].is_null());

    let dav_tid = s.run("tasks.new", &json!({"title": "Explicit DAV", "account": id, "list": TASKS})).unwrap()["id"].as_u64().unwrap();
    let ops = s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"]["ops"].as_array().unwrap().clone();
    assert_eq!(ops.len(), 1);
    assert_eq!(ops[0]["id"], dav_tid);
    assert_ne!(ops[0]["id"], ms_tid);

    // Purely DAV account still falls back to default_vtodo when task.list is empty.
    let (mut dav_s, dav_id) = session();
    dav_s.dav_writes = true;
    let dav_list = DavListing {
        task_lists: vec![mailcraft_model::DavCalendar {
            href: TASKS.into(),
            name: "Tasks".into(),
            components: vec!["VTODO".into()],
            ..Default::default()
        }],
        complete: true,
        ..Default::default()
    };
    apply(&mut dav_s, dav_id, Some(dav_list), vec![]);
    let fallback_tid = dav_s.run("tasks.new", &json!({"title": "DAV fallback", "account": dav_id})).unwrap()["id"].as_u64().unwrap();
    let dav_ops = dav_s.run("sync.davChanges", &json!({"account": dav_id})).unwrap()["upload"]["ops"].as_array().unwrap().clone();
    assert_eq!(dav_ops.len(), 1);
    assert_eq!(dav_ops[0]["id"], fallback_tid);
    assert_eq!(dav_ops[0]["collectionHref"], TASKS);
}

#[test]
fn dav_gone_restored_update_to_create_increments_applied_and_keeps_gone_zero() {
    let (mut s, id) = session();
    s.dav_writes = true;
    apply(&mut s, id, Some(listing()), vec![read(vec![change("one.ics", "\"e1\"", &event("u1", 10, "One"))], true, true, "t1")]);

    let eid = s.mailbox.events.values().next().unwrap().id;
    let ev_href = s.mailbox.event(eid).unwrap().origin.id.clone();
    s.run("calendar.delete", &json!({"id": eid})).unwrap();
    let del_ops = s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"]["ops"].as_array().unwrap().clone();
    assert_eq!(del_ops[0]["kind"], "delete");

    s.run("edit.undo", &json!({})).unwrap();
    s.run("calendar.edit", &json!({"id": eid, "title": "Restored & Edited"})).unwrap();
    s.dirty = false;

    let uploaded = mailcraft_model::DavUploaded {
        account: id,
        email: "ada@example.org".into(),
        server: server_of(&s, id),
        generation: s.dav_generation.get(&id).copied().unwrap_or(0),
        items: vec![mailcraft_model::DavUploadedItem { id: eid, href: ev_href, gone: true, ..Default::default() }],
        ..Default::default()
    };
    let res = s.run("sync.applyDavUploaded", &json!({"result": uploaded})).unwrap();
    assert_eq!(res["gone"], 0);
    assert_eq!(res["applied"], 1);
    assert!(s.dirty);
    assert_eq!(s.mailbox.event_changes[0].kind, mailcraft_model::remote::EventChangeKind::Create);
}

#[test]
fn dav_conflict_on_pending_delete_refreshes_etag_on_pull_without_if_match_bypass() {
    const BOOK: &str = "https://dav.example.org/card/ada/personal/";
    const TASKS: &str = "https://dav.example.org/cal/ada/tasks/";
    let (mut s, id) = session();
    s.dav_writes = true;
    s.run("account.davSet", &json!({"id": id, "contactHomes": ["https://dav.example.org/card/ada/"]})).unwrap();
    let list = DavListing {
        calendars: listing().calendars,
        addressbooks: vec![mailcraft_model::DavCalendar { href: BOOK.into(), name: "Personal".into(), ..Default::default() }],
        task_lists: vec![mailcraft_model::DavCalendar {
            href: TASKS.into(),
            name: "Tasks".into(),
            components: vec!["VTODO".into()],
            ..Default::default()
        }],
        complete: true,
        contact_homes_listed: true,
        ..Default::default()
    };
    let vcard = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:c1\r\nFN:Ada\r\nEND:VCARD\r\n";
    let vtodo = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTODO\r\nUID:t1\r\nSUMMARY:Task 1\r\nEND:VTODO\r\nEND:VCALENDAR\r\n";
    apply(
        &mut s,
        id,
        Some(list),
        vec![
            read(vec![change("ev1.ics", "\"e1\"", &event("u1", 10, "One"))], true, true, "t1"),
            DavRead {
                href: BOOK.into(),
                state: DavReadState::Read,
                changes: vec![DavChange { href: format!("{BOOK}c1.vcf"), etag: "\"ce1\"".into(), raw: Some(vcard.into()), ..Default::default() }],
                complete: true,
                sync_token: "ct1".into(),
                ..Default::default()
            },
            DavRead {
                href: TASKS.into(),
                state: DavReadState::Read,
                changes: vec![DavChange { href: format!("{TASKS}t1.ics"), etag: "\"te1\"".into(), raw: Some(vtodo.into()), ..Default::default() }],
                complete: true,
                sync_token: "tt1".into(),
                ..Default::default()
            },
        ],
    );

    let eid = s.mailbox.events.values().next().unwrap().id;
    let cid = s.mailbox.contacts.values().next().unwrap().id;
    let tid = s.mailbox.tasks.values().next().unwrap().id;
    let ev_href = s.mailbox.event(eid).unwrap().origin.id.clone();
    let ct_href = s.mailbox.contact(cid).unwrap().origin.id.clone();
    let task_href = s.mailbox.task(tid).unwrap().origin.id.clone();

    s.run("calendar.delete", &json!({"id": eid})).unwrap();
    s.run("people.delete", &json!({"id": cid})).unwrap();
    s.run("tasks.delete", &json!({"id": tid})).unwrap();

    // Plan the DELETEs, then simulate 412 conflict for all three.
    let del_ops = s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"]["ops"].as_array().unwrap().clone();
    assert_eq!(del_ops.len(), 3);

    let conflict_uploaded = mailcraft_model::DavUploaded {
        account: id,
        email: "ada@example.org".into(),
        server: server_of(&s, id),
        generation: s.dav_generation.get(&id).copied().unwrap_or(0),
        items: vec![
            mailcraft_model::DavUploadedItem { id: eid, href: ev_href.clone(), conflict: true, ..Default::default() },
            mailcraft_model::DavUploadedItem { id: cid, href: ct_href.clone(), conflict: true, ..Default::default() },
            mailcraft_model::DavUploadedItem { id: tid, href: task_href.clone(), conflict: true, ..Default::default() },
        ],
        ..Default::default()
    };
    let res = s.run("sync.applyDavUploaded", &json!({"result": conflict_uploaded})).unwrap();
    assert_eq!(res["conflicts"], 3);

    // Pending deletes must be preserved with cleared ETags and no If-Match bypass.
    assert_eq!(s.mailbox.event_changes.len(), 1);
    assert_eq!(s.mailbox.contact_changes.len(), 1);
    assert_eq!(s.mailbox.task_gone.len(), 1);
    assert!(s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"].is_null());

    // Pull refreshed ETags for all three resources.
    apply(
        &mut s,
        id,
        None,
        vec![
            read(vec![change("ev1.ics", "\"e2\"", &event("u1", 10, "One"))], true, true, "t2"),
            DavRead {
                href: BOOK.into(),
                state: DavReadState::Read,
                changes: vec![DavChange { href: ct_href.clone(), etag: "\"ce2\"".into(), raw: Some(vcard.into()), ..Default::default() }],
                complete: true,
                sync_token: "ct2".into(),
                ..Default::default()
            },
            DavRead {
                href: TASKS.into(),
                state: DavReadState::Read,
                changes: vec![DavChange { href: task_href.clone(), etag: "\"te2\"".into(), raw: Some(vtodo.into()), ..Default::default() }],
                complete: true,
                sync_token: "tt2".into(),
                ..Default::default()
            },
        ],
    );

    // Next upload must retry DELETEs with the refreshed ETags.
    let retry_ops = s.run("sync.davChanges", &json!({"account": id})).unwrap()["upload"]["ops"].as_array().unwrap().clone();
    assert_eq!(retry_ops.len(), 3);
    assert_eq!(retry_ops.iter().find(|o| o["href"] == ev_href).unwrap()["etag"], "\"e2\"");
    assert_eq!(retry_ops.iter().find(|o| o["href"] == ct_href).unwrap()["etag"], "\"ce2\"");
    assert_eq!(retry_ops.iter().find(|o| o["href"] == task_href).unwrap()["etag"], "\"te2\"");

    // Authoritative pull confirming absence acknowledges the pending deletes.
    apply(
        &mut s,
        id,
        None,
        vec![
            read(vec![DavChange { href: ev_href, gone: true, ..Default::default() }], true, true, "t3"),
            DavRead {
                href: BOOK.into(),
                state: DavReadState::Read,
                changes: vec![DavChange { href: ct_href, gone: true, ..Default::default() }],
                complete: true,
                sync_token: "ct3".into(),
                ..Default::default()
            },
            DavRead {
                href: TASKS.into(),
                state: DavReadState::Read,
                changes: vec![DavChange { href: task_href, gone: true, ..Default::default() }],
                complete: true,
                sync_token: "tt3".into(),
                ..Default::default()
            },
        ],
    );
    assert!(s.mailbox.event_changes.is_empty());
    assert!(s.mailbox.contact_changes.is_empty());
    assert!(s.mailbox.task_gone.is_empty());
}
