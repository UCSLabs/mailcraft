// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Google Calendar over CalDAV: turned on for an account that signs in with Google, asked for
//! under Google's rules, and its calendars (kept by Google outside the home) taken in.

use mailcraft_model::{DavAsk, DavCalendar, DavChange, DavDownload, DavListing, DavRead, DavReadState, Id, OAuth, OAuthProvider};
use serde_json::{Value, json};

use crate::Session;

const HOME: &str = "https://apidata.googleusercontent.com/caldav/v2/ada%40example.org/";
const DEKRA: &str = "https://apidata.googleusercontent.com/caldav/v2/c_dekra%40group.calendar.google.com/events/";

fn session(provider: Option<OAuthProvider>) -> (Session, Id) {
    let mut s = Session::empty();
    s.dav_enabled = true;
    s.clock.offset = Some(0);
    let id = s
        .run("account.add", &json!({"email": "ada@example.org", "incoming": {"host": "imap.gmail.com"}, "outgoing": {"host": "smtp.gmail.com"}}))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    if let Some(provider) = provider {
        s.mailbox.account_mut(id).unwrap().oauth = Some(OAuth { provider, ..Default::default() });
    }
    (s, id)
}

fn ask(s: &mut Session) -> DavAsk {
    serde_json::from_value(s.run("sync.davRequest", &json!({})).unwrap()["ask"].clone()).unwrap()
}

fn event(uid: &str, title: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:{uid}\r\nDTSTART:20261201T100000Z\r\nDTEND:20261201T110000Z\r\nSUMMARY:{title}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
    )
}

fn download(s: &Session, id: Id, collection: &str) -> DavDownload {
    let a = s.mailbox.account(id).unwrap();
    DavDownload {
        account: id,
        email: a.email.clone(),
        server: a.dav.as_ref().unwrap().identity(&a.email),
        generation: s.dav_generation.get(&id).copied().unwrap_or(0),
        listing: Some(DavListing {
            calendars: vec![DavCalendar { href: collection.into(), name: "Dekra".into(), read_only: false, ..Default::default() }],
            complete: true,
            capped: false,
        }),
        collections: vec![DavRead {
            href: collection.into(),
            state: DavReadState::Read,
            complete: true,
            sync_token: "token-1".into(),
            changes: vec![DavChange { href: format!("{collection}a1.ics"), etag: "\"1\"".into(), raw: Some(event("a1", "Audit")), gone: false }],
            members: Some(vec![format!("{collection}a1.ics")]),
            ..Default::default()
        }],
        ..Default::default()
    }
}

#[test]
fn an_account_that_signs_in_with_google_turns_its_calendar_on_and_off() {
    let (mut s, id) = session(Some(OAuthProvider::Google));
    let on = s.run("account.googleCalendar", &json!({"id": id, "on": true})).unwrap();
    assert_eq!(on["on"], true);
    let server = s.mailbox.account(id).unwrap().dav.clone().unwrap();
    assert!(server.google);
    assert_eq!(server.calendar_homes, vec![HOME.to_string()]);
    assert!(s.mailbox.account(id).unwrap().google_calendar());
    // Again: nothing changes.
    assert_eq!(s.run("account.googleCalendar", &json!({"id": id, "on": true})).unwrap()["changedServer"], false);
    let off = s.run("account.googleCalendar", &json!({"id": id, "on": false})).unwrap();
    assert_eq!(off["changedServer"], true);
    assert!(s.mailbox.account(id).unwrap().dav.is_none());
}

#[test]
fn only_an_account_that_signs_in_with_google_has_google_calendar() {
    for provider in [None, Some(OAuthProvider::Microsoft)] {
        let (mut s, id) = session(provider);
        assert!(s.run("account.googleCalendar", &json!({"id": id, "on": true})).is_err(), "{provider:?}");
        assert!(s.mailbox.account(id).unwrap().dav.is_none());
    }
    let (mut s, id) = session(Some(OAuthProvider::Google));
    for junk in [json!({"id": id}), json!({"id": id, "on": "yes"}), json!({"on": true}), json!({"id": 999, "on": true})] {
        assert!(s.run("account.googleCalendar", &junk).is_err(), "{junk}");
    }
}

#[test]
fn typed_settings_can_never_reach_google() {
    let (mut s, id) = session(Some(OAuthProvider::Google));
    // Google's address typed by hand is refused, as it always was.
    assert!(s.run("account.davSet", &json!({"id": id, "calendarHomes": [HOME]})).is_err());
    // And typing over Google Calendar's settings makes them typed ones: Google's address goes with it.
    s.run("account.googleCalendar", &json!({"id": id, "on": true})).unwrap();
    assert!(s.run("account.davSet", &json!({"id": id, "username": "someone"})).is_err());
    assert!(s.mailbox.account(id).unwrap().dav.as_ref().unwrap().google);
}

#[test]
fn the_ask_says_it_is_google_calendars() {
    let (mut s, id) = session(Some(OAuthProvider::Google));
    s.run("account.googleCalendar", &json!({"id": id, "on": true})).unwrap();
    let ask = ask(&mut s);
    assert_eq!(ask.account, id);
    assert!(ask.google);
    assert_eq!(ask.homes, vec![HOME.to_string()]);
    assert!(ask.trusted.is_empty());
}

#[test]
fn google_settings_on_an_account_that_doesnt_sign_in_with_google_are_never_asked_about() {
    let (mut s, id) = session(Some(OAuthProvider::Google));
    s.run("account.googleCalendar", &json!({"id": id, "on": true})).unwrap();
    // (As a hostile mailbox file could have it: Google's settings, and a password sign-in.)
    s.mailbox.account_mut(id).unwrap().oauth = None;
    assert!(s.run("sync.davRequest", &json!({})).is_err());
    let d = download(&s, id, DEKRA);
    assert!(s.run("sync.applyDav", &json!({"result": d})).is_err());
    assert!(s.mailbox.events.is_empty());
}

#[test]
fn googles_calendars_outside_the_home_are_taken_in() {
    let (mut s, id) = session(Some(OAuthProvider::Google));
    s.run("account.googleCalendar", &json!({"id": id, "on": true})).unwrap();
    let d = download(&s, id, DEKRA);
    let took: Value = s.run("sync.applyDav", &json!({"result": d.clone()})).unwrap();
    assert_eq!(took["calendars"], 1, "{took}");
    let calendar = s.mailbox.calendars.iter().find(|c| c.origin.id == DEKRA).unwrap();
    assert_eq!(calendar.name, "Dekra");
    // (The listing made the calendar; the read that came with it is taken in at the next run.)
    let d = download(&s, id, DEKRA);
    s.run("sync.applyDav", &json!({"result": d})).unwrap();
    let titles: Vec<&str> = s.mailbox.events.values().filter(|e| e.origin.account == id).map(|e| e.title.as_str()).collect();
    assert_eq!(titles, vec!["Audit"]);
    let state = s.mailbox.account(id).unwrap().dav.as_ref().unwrap().collections.iter().find(|c| c.href == DEKRA).cloned().unwrap();
    assert_eq!(state.sync_token, "token-1");
}

#[test]
fn a_collection_off_googles_service_is_never_taken_in_under_googles_settings() {
    let (mut s, id) = session(Some(OAuthProvider::Google));
    s.run("account.googleCalendar", &json!({"id": id, "on": true})).unwrap();
    for elsewhere in ["https://dav.example.org/cal/ada/work/", "https://www.googleapis.com/caldav/v2/x/events/"] {
        let d = download(&s, id, elsewhere);
        s.run("sync.applyDav", &json!({"result": d.clone()})).unwrap();
        s.run("sync.applyDav", &json!({"result": d})).unwrap();
        assert!(s.mailbox.calendars.iter().all(|c| c.origin.id != elsewhere), "{elsewhere}");
    }
    assert!(s.mailbox.events.is_empty());
}

/// Google Calendar on, with its one calendar and event read in.
fn read_in(s: &mut Session, id: Id) {
    s.run("account.googleCalendar", &json!({"id": id, "on": true})).unwrap();
    for _ in 0..2 {
        let d = download(s, id, DEKRA);
        s.run("sync.applyDav", &json!({"result": d})).unwrap();
    }
    assert!(s.mailbox.events.values().any(|e| e.origin.account == id));
}

#[test]
fn turning_google_calendar_off_says_which_changes_were_lost() {
    use mailcraft_model::remote::{EventChange, EventChangeKind};
    let (mut s, id) = session(Some(OAuthProvider::Google));
    read_in(&mut s, id);
    let event = s.mailbox.events.values().find(|e| e.origin.account == id).unwrap().id;
    let remote = format!("{DEKRA}a1.ics");
    s.mailbox.event_changes.push(EventChange { account: id, kind: EventChangeKind::Update, event, remote, ..Default::default() });
    let off = s.run("account.googleCalendar", &json!({"id": id, "on": false})).unwrap();
    assert_eq!(off["lost"], json!(["Audit"]), "{off}");
    assert!(off["messages"].is_array());
    assert!(s.mailbox.event_changes.iter().all(|c| c.account != id));
}

#[test]
fn a_new_address_reads_its_own_google_calendar_in_place_of_the_old_ones() {
    let (mut s, id) = session(Some(OAuthProvider::Google));
    read_in(&mut s, id);
    // (Undo may bring back a calendar whose state the settings no longer list: it goes too.)
    s.mailbox.account_mut(id).unwrap().dav.as_mut().unwrap().collections.clear();
    s.mailbox.account_mut(id).unwrap().email = "ada@example.net".into();
    let on = s.run("account.googleCalendar", &json!({"id": id, "on": true})).unwrap();
    assert_eq!(on["changedServer"], true, "{on}");
    let server = s.mailbox.account(id).unwrap().dav.clone().unwrap();
    assert_eq!(server.calendar_homes, vec!["https://apidata.googleusercontent.com/caldav/v2/ada%40example.net/".to_string()]);
    assert!(!s.mailbox.calendars.iter().any(|c| c.origin.account == id && c.origin.id == DEKRA), "the old address's calendar went");
    assert!(!s.mailbox.events.values().any(|e| e.origin.account == id));
    // And at the same address again, nothing changes.
    assert_eq!(s.run("account.googleCalendar", &json!({"id": id, "on": true})).unwrap()["changedServer"], false);
}
