// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Changes to a calendar server's events that waited when a version with a newer reader of calendar
//! documents first started ([`mailcraft_ical::READER`], #3725): each goes as it would have, and its event
//! is read again once it is settled.

use mailcraft_model::{DavAsk, DavChange, DavDeleted, DavDownload, DavGone, DavListing, DavProblem, DavPutOver, DavUpdated, Event, Id, Response};
use serde_json::{Value, json};

use super::dav_sync_tests::{COLLECTION, Kept, change, kept, listing, read, server_of, session};
use crate::Session;

/// Bo's meeting at ten, and what Ada said to it.
fn meeting(partstat: &str) -> String {
    let people = format!(
        "ORGANIZER:mailto:bo@example.org\r\nATTENDEE;PARTSTAT={partstat}:mailto:ada@example.org\r\nATTENDEE;PARTSTAT=ACCEPTED:mailto:bo@example.org\r\n"
    );
    event("a", "Review").replace("END:VEVENT", &format!("{people}END:VEVENT"))
}

/// An event at ten.
fn event(uid: &str, title: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:{uid}\r\nDTSTART:20261122T100000Z\r\nDTEND:20261122T110000Z\r\nSUMMARY:{title}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
    )
}

/// The server, with `raw` at `a.ics` under `etag` and an event nobody changes beside it.
fn server(etag: &str, raw: &str) -> Vec<DavChange> {
    vec![change("a.ics", etag, raw), change("b.ics", "\"1\"", &event("b", "Other"))]
}

fn take(s: &mut Session, id: Id, download: DavDownload) -> Value {
    let generation = s.dav_generation.get(&id).copied().unwrap_or(0);
    let download = DavDownload { account: id, email: "ada@example.org".into(), server: server_of(s, id), generation, ..download };
    s.run("sync.applyDav", &json!({"result": download})).unwrap()
}

fn ask(s: &mut Session, id: Id) -> DavAsk {
    serde_json::from_value(s.run("sync.davRequest", &json!({"account": id})).unwrap()["ask"].clone()).unwrap()
}

/// A run against a server that made `outcome` of what it was asked and has `there` after it. As servers do,
/// it brings nothing when it is asked what changed since how it is, and else what isn't known here.
fn run(s: &mut Session, id: Id, there: &[DavChange], outcome: DavDownload) -> (DavAsk, Value) {
    let asked = ask(s, id);
    let token = there.iter().map(|c| c.etag.as_str()).collect::<Vec<_>>().join(" ");
    let collection = &asked.collections[0];
    let mut whole = read(Vec::new(), false, true, &token);
    if collection.sync_token != token {
        let known = |c: &&DavChange| collection.known.iter().any(|k| k.href == c.href && k.etag == c.etag);
        whole.changes = there.iter().filter(|c| !known(c)).cloned().collect();
        whole.members = Some(there.iter().map(|c| c.href.clone()).collect());
    }
    let said = take(s, id, DavDownload { collections: vec![whole], ..outcome });
    (asked, said)
}

fn unreachable(s: &mut Session, id: Id) -> Value {
    take(s, id, DavDownload { problem: DavProblem::Unreachable, ..Default::default() })
}

fn put_over(outcome: DavPutOver) -> DavUpdated {
    DavUpdated { href: format!("{COLLECTION}a.ics"), outcome }
}

fn updated(outcome: DavPutOver) -> DavDownload {
    DavDownload { updated: vec![put_over(outcome)], ..Default::default() }
}

fn answered(outcome: DavPutOver) -> DavDownload {
    DavDownload { answered: vec![put_over(outcome)], ..Default::default() }
}

fn deleted(outcome: DavGone) -> DavDownload {
    DavDownload { deleted: vec![DavDeleted { href: format!("{COLLECTION}a.ics"), outcome }], ..Default::default() }
}

fn titled(s: &Session, title: &str) -> Option<Event> {
    s.mailbox.events.values().find(|e| e.title == title).map(|e| Event::clone(e))
}

/// The mailbox as an earlier version left it, whose reader had both events an hour later than this one
/// does; `change` is made to the first, from `raw`, and waits.
fn left_by_an_earlier_version(raw: &str, change: &str, params: Value) -> (Session, Id, Id, Kept) {
    let (mut s, id) = session();
    // Sunday 2026-11-01, noon.
    s.clock.now = Some(1_793_534_400);
    let folder = kept(&mut s);
    let mut listing = listing();
    listing.calendars[0].schedules = Some(true);
    take(&mut s, id, DavDownload { listing: Some(listing), ..Default::default() });
    run(&mut s, id, &server("\"7\"", raw), DavDownload::default());
    for title in ["Review", "Other"] {
        let event = titled(&s, title).unwrap().id;
        let event = s.mailbox.event_mut(event).unwrap();
        (event.start.hour, event.end.hour) = (11, 12);
    }
    let event = titled(&s, "Review").unwrap().id;
    does(&mut s, event, change, params);
    s.mailbox.account_mut(id).unwrap().dav.as_mut().unwrap().reader = mailcraft_ical::READER - 1;
    (s, id, event, folder)
}

fn does(s: &mut Session, event: Id, command: &str, mut params: Value) -> Value {
    params["id"] = json!(event);
    s.run(command, &params).unwrap_or_else(|e| panic!("{command} {params}: {e}"))
}

fn nothing_given_up(said: &Value, how: &str) {
    for list in ["unsent", "unanswered", "kept", "refused"] {
        assert_eq!(said[list], json!([]), "{how}: {said}");
    }
}

fn to_read_again(s: &Session, id: Id) -> usize {
    s.mailbox.account(id).unwrap().dav.as_ref().unwrap().old_readings.len()
}

/// After the change is settled and the server has `there`: a few runs later both events are as this version
/// reads them, nothing waits, and nothing is asked for over and over.
fn read_by_this_version(s: &mut Session, id: Id, there: &[DavChange], hours: &[(&str, u8)]) {
    for _ in 0..3 {
        nothing_given_up(&run(s, id, there, DavDownload::default()).1, "afterwards");
    }
    for (title, hour) in hours {
        assert_eq!(titled(s, title).unwrap().start.hour, *hour, "{title}");
    }
    assert_eq!((s.mailbox.event_changes.len(), to_read_again(s, id)), (0, 0));
    let asked = ask(s, id);
    assert!(!asked.collections[0].sync_token.is_empty() && asked.collections[0].known.len() == there.len());
}

#[test]
fn an_answer_that_waited_for_a_newer_reader_goes() {
    for lost in [false, true] {
        let how = format!("went before, its answer lost: {lost}");
        let (before, after) = (server("\"7\"", &meeting("NEEDS-ACTION")), server("\"8\"", &meeting("ACCEPTED")));
        let accept = json!({"response": "accept", "send": true});
        let (mut s, id, event, _kept) = left_by_an_earlier_version(&meeting("NEEDS-ACTION"), "calendar.respond", accept);
        if lost {
            assert_eq!(ask(&mut s, id).answers.len(), 1);
        }
        nothing_given_up(&unreachable(&mut s, id), &how);
        if lost {
            // (Whether it arrived is looked for: it didn't, and it goes again after a while.)
            nothing_given_up(&run(&mut s, id, &before, DavDownload::default()).1, &how);
            s.clock.now = s.clock.now.map(|now| now + 3_600);
        }
        assert_eq!(s.mailbox.event(event).unwrap().attendees[0].response, Response::Accepted, "{how}");
        let (asked, said) = run(&mut s, id, &after, answered(DavPutOver::Done));
        assert_eq!(asked.answers.iter().map(|a| a.etag.as_str()).collect::<Vec<_>>(), ["\"7\""], "{how}");
        nothing_given_up(&said, &how);
        assert_eq!(said["sent"], json!(1), "{how}");
        read_by_this_version(&mut s, id, &after, &[("Review", 10), ("Other", 10)]);
        assert_eq!(s.mailbox.event(event).unwrap().attendees[0].response, Response::Accepted, "{how}");
    }
}

#[test]
fn a_deletion_that_waited_for_a_newer_reader_goes() {
    let before = server("\"7\"", &event("a", "Review"));
    let (mut s, id, _, _kept) = left_by_an_earlier_version(&event("a", "Review"), "calendar.delete", json!({}));
    nothing_given_up(&unreachable(&mut s, id), "offline");
    // The server has it as it was, and can't delete it just now.
    let (asked, said) = run(&mut s, id, &before, deleted(DavGone::NotNow));
    nothing_given_up(&said, "not now");
    assert_eq!(asked.deletes.iter().map(|d| d.etag.as_str()).collect::<Vec<_>>(), ["\"7\""]);
    assert!(titled(&s, "Review").is_none(), "it doesn't come back");
    let (asked, said) = run(&mut s, id, &before[1..], deleted(DavGone::Deleted));
    nothing_given_up(&said, "deleted");
    assert_eq!(asked.deletes.len(), 1);
    read_by_this_version(&mut s, id, &before[1..], &[("Other", 10)]);
    assert!(titled(&s, "Review").is_none());
}

#[test]
fn an_event_moved_before_a_newer_reader_came_goes_up_as_it_was_moved() {
    let before = server("\"7\"", &event("a", "Review"));
    let to = json!({"start": "2026-11-22T15:00", "end": "2026-11-22T16:00"});
    let (mut s, id, e, _kept) = left_by_an_earlier_version(&event("a", "Review"), "calendar.edit", to);
    nothing_given_up(&unreachable(&mut s, id), "offline");
    let (asked, said) = run(&mut s, id, &before, updated(DavPutOver::NotNow));
    nothing_given_up(&said, "not now");
    assert_eq!(asked.updates.iter().map(|u| u.etag.as_str()).collect::<Vec<_>>(), ["\"7\""]);
    let body = asked.updates[0].body.clone();
    assert!(body.contains("DTSTART:20261122T150000Z") && body.contains("DTEND:20261122T160000Z"), "{body}");
    assert_eq!(s.mailbox.event(e).unwrap().start.hour, 15);
    let after = server("\"8\"", &body);
    nothing_given_up(&run(&mut s, id, &after, updated(DavPutOver::Done)).1, "done");
    read_by_this_version(&mut s, id, &after, &[("Review", 15), ("Other", 10)]);
    assert_eq!(s.mailbox.events.values().filter(|e| e.title == "Review").count(), 1, "no copy of it");
}

/// The update came while the server was out of reach, and the change is made after the first run that failed:
/// it goes up over the version it was made on all the same.
#[test]
fn a_change_made_after_a_run_that_failed_goes_up() {
    for (command, params) in [("calendar.edit", json!({"start": "2026-11-23T14:00", "end": "2026-11-23T15:00"})), ("calendar.delete", json!({}))] {
        let (mut s, id, e, _kept) = left_by_an_earlier_version(&event("a", "Review"), "calendar.edit", json!({"location": "Room 5"}));
        does(&mut s, e, "calendar.edit", json!({"location": ""}));
        assert!(s.mailbox.event_changes.is_empty());
        unreachable(&mut s, id);
        // (As a run is that couldn't list the calendars, nor send what waited.)
        for outcome in [DavDownload::default(), updated(DavPutOver::NotNow), deleted(DavGone::NotNow), answered(DavPutOver::NotNow)] {
            take(&mut s, id, DavDownload { problem: DavProblem::Unreachable, listing: Some(DavListing::default()), ..outcome });
        }
        does(&mut s, e, command, params);
        nothing_given_up(&unreachable(&mut s, id), command);
        let asked = ask(&mut s, id);
        let there = if command == "calendar.edit" {
            assert_eq!(asked.updates[0].etag, "\"7\"", "over the version it was made on");
            server("\"8\"", &asked.updates[0].body)
        } else {
            assert_eq!(asked.deletes[0].etag, "\"7\"", "of the version it was made on");
            vec![change("b.ics", "\"1\"", &event("b", "Other"))]
        };
        let outcome = if command == "calendar.edit" { updated(DavPutOver::Done) } else { deleted(DavGone::Deleted) };
        nothing_given_up(&run(&mut s, id, &there, outcome).1, command);
        let hours: &[(&str, u8)] = if command == "calendar.edit" { &[("Review", 14), ("Other", 10)] } else { &[("Other", 10)] };
        read_by_this_version(&mut s, id, &there, hours);
        assert_eq!(titled(&s, "Review").is_some(), command == "calendar.edit", "{command}");
    }
}

/// What only its change held back is read again when the owner takes that back; and one made in its place
/// before that goes too.
#[test]
fn an_event_is_read_again_once_its_change_is_settled_or_taken_back() {
    let there = server("\"7\"", &event("a", "Review"));
    for again in [None, Some("calendar.edit"), Some("calendar.delete")] {
        let (mut s, id, e, _kept) = left_by_an_earlier_version(&event("a", "Review"), "calendar.edit", json!({"location": "Room 5"}));
        unreachable(&mut s, id);
        // (A read that was asked for before the change, which never went.)
        nothing_given_up(&take(&mut s, id, DavDownload { collections: vec![read(there.clone(), true, true, "t")], ..Default::default() }), "read");
        let hour = |s: &Session, title: &str| titled(s, title).unwrap().start.hour;
        assert_eq!((hour(&s, "Review"), hour(&s, "Other"), to_read_again(&s, id)), (11, 10, 1), "{again:?}: the other one alone");
        does(&mut s, e, "calendar.edit", json!({"location": ""}));
        assert!(s.mailbox.event_changes.is_empty());
        match again {
            None => {
                take(&mut s, id, DavDownload::default());
                let asked = ask(&mut s, id);
                let known: Vec<&str> = asked.collections[0].known.iter().map(|k| k.href.trim_start_matches(COLLECTION)).collect();
                assert_eq!((known, asked.collections[0].sync_token.as_str()), (vec!["b.ics"], ""), "this one alone is asked for");
                read_by_this_version(&mut s, id, &there, &[("Review", 10), ("Other", 10)]);
            }
            Some("calendar.edit") => {
                does(&mut s, e, "calendar.edit", json!({"title": "Mine"}));
                let (_, said) = run(&mut s, id, &there, updated(DavPutOver::NotNow));
                nothing_given_up(&said, "a new change");
                let body = ask(&mut s, id).updates[0].body.clone();
                assert!(body.contains("SUMMARY:Mine") && body.contains("DTSTART:20261122T100000Z"), "{body}");
                let after = server("\"8\"", &body);
                run(&mut s, id, &after, updated(DavPutOver::Done));
                read_by_this_version(&mut s, id, &after, &[("Mine", 10), ("Other", 10)]);
            }
            Some(delete) => {
                does(&mut s, e, delete, json!({}));
                nothing_given_up(&unreachable(&mut s, id), "a deletion");
                assert_eq!(to_read_again(&s, id), 1);
                // Undone before it went, it waits for nothing.
                s.run("edit.undo", &json!({})).unwrap();
                read_by_this_version(&mut s, id, &there, &[("Review", 10), ("Other", 10)]);
            }
        }
    }
}

/// What was changed on the server too is a conflict as ever: the server's stays, and the owner is told.
#[test]
fn a_change_on_the_server_is_still_noticed_by_a_newer_reader() {
    let there = server("\"9\"", &event("a", "Theirs"));
    for (command, params) in [("calendar.edit", json!({"title": "Mine"})), ("calendar.delete", json!({}))] {
        let (mut s, id, _, _kept) = left_by_an_earlier_version(&event("a", "Review"), command, params);
        unreachable(&mut s, id);
        let outcome = if command == "calendar.edit" { updated(DavPutOver::Conflict) } else { deleted(DavGone::Changed) };
        let mut given_up = run(&mut s, id, &there, outcome).1["kept"].as_array().unwrap().clone();
        for _ in 0..3 {
            given_up.extend(run(&mut s, id, &there, DavDownload::default()).1["kept"].as_array().unwrap().clone());
        }
        assert_eq!(given_up, [json!("Review")], "{command}: said once");
        let theirs = titled(&s, "Theirs").unwrap();
        assert_eq!((theirs.origin.change_key.as_str(), theirs.start.hour), ("\"9\"", 10), "{command}");
        assert_eq!(titled(&s, "Mine").is_some(), command == "calendar.edit", "the owner's is a copy on this computer");
        assert_eq!((s.mailbox.event_changes.len(), to_read_again(&s, id)), (0, 0), "{command}");
    }
}
