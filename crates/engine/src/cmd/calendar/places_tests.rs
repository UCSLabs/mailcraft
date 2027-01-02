// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
use mailcraft_model::places::MAX_PLACES;
use mailcraft_model::{GuestKind, Response};
use serde_json::{Value, json};

use crate::Session;

fn session() -> Session {
    let mut s = Session::at(crate::sample::mailbox(1_791_993_600, 0), 1_791_993_600, 0);
    s.run(
        "calendar.places",
        &json!({"places": [
            {"name": "Elm", "address": "elm@example.org", "about": "4 seats"},
            {"name": "Zoom", "address": "zoom@example.org", "online": true},
            {"name": "Discord", "detail": "list", "choices": ["Design", "General"]},
        ]}),
    )
    .unwrap();
    s
}

/// The guests of an event: address, kind, answer.
fn guests(s: &Session, id: u64) -> Vec<(String, GuestKind, Response)> {
    s.mailbox.event(id).unwrap().attendees.iter().map(|a| (a.address.email.clone(), a.kind, a.response)).collect()
}

fn local(s: &mut Session, params: Value) -> u64 {
    let calendar = s.mailbox.calendars.iter().find(|c| c.origin.is_local()).unwrap().id;
    let mut params = params;
    params["calendar"] = json!(calendar);
    s.run("calendar.newMeeting", &params).unwrap()["id"].as_u64().unwrap()
}

#[test]
fn the_list_is_read_back_and_refuses_what_it_cant_keep() {
    let mut s = session();
    let names = |v: &Value| v["places"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(names(&s.run("calendar.places", &json!({})).unwrap()), ["Elm", "Zoom", "Discord"]);
    for wrong in [
        json!("Elm"),
        json!(["Elm"]),
        json!([{"name": " "}]),
        json!([{"name": ";"}]),
        json!([{"name": "Oak"}, {"name": "OAK", "address": "oak@example.org"}]),
        json!([{"name": "Oak", "address": "not an address"}]),
        json!([{"name": "Oak", "detail": "hologram"}]),
    ] {
        assert!(s.run("calendar.places", &json!({"places": wrong})).is_err(), "{wrong}");
        assert_eq!(s.prefs.places.len(), 3);
    }
}

#[test]
fn a_list_that_is_too_long_is_refused_and_the_one_there_is_stays() {
    let mut s = session();
    let list = |n: usize| json!({"places": (0..n).map(|i| json!({"name": format!("p{i}")})).collect::<Vec<_>>()});
    let said = s.run("calendar.places", &list(MAX_PLACES + 1)).unwrap_err().to_string();
    assert!(said.contains("200"), "{said}");
    assert_eq!(s.prefs.places.len(), 3);
    s.run("calendar.places", &list(MAX_PLACES)).unwrap();
    assert_eq!(s.prefs.places.len(), MAX_PLACES);
}

#[test]
fn a_room_alone_makes_a_meeting_and_is_a_guest_of_its_own_kind() {
    let mut s = session();
    let id =
        local(&mut s, json!({"title": "Review", "location": "Elm; Zoom; Oak", "rooms": "Elm <ELM@example.org>; zoom@example.org; oak@example.org"}));
    assert_eq!(
        guests(&s, id),
        [
            ("ELM@example.org".into(), GuestKind::Room, Response::None),
            ("zoom@example.org".into(), GuestKind::Resource, Response::None),
            ("oak@example.org".into(), GuestKind::Room, Response::None),
        ]
    );
    assert_eq!(s.run("calendar.get", &json!({"id": id})).unwrap()["attendees"][1]["kind"], "resource");
    assert!(s.run("calendar.edit", &json!({"id": id, "rooms": "nobody"})).is_err());
}

#[test]
fn more_than_can_be_booked_is_refused_and_not_cut_short() {
    let mut s = session();
    let rooms = |n: usize| (0..n).map(|i| format!("r{i}@example.org")).collect::<Vec<_>>().join("; ");
    // (One named twice counts once.)
    let id = local(&mut s, json!({"title": "Review", "rooms": format!("{}; R0@example.org", rooms(50))}));
    assert_eq!(guests(&s, id).len(), 50);
    let said = s.run("calendar.edit", &json!({"id": id, "location": "All over", "rooms": rooms(51)})).unwrap_err().to_string();
    assert!(said.contains("50"), "{said}");
    assert_eq!((guests(&s, id).len(), s.mailbox.event(id).unwrap().location.as_str()), (50, ""));
}

/// A server is sent so many guests and no more: a room past them would show here and be booked nowhere.
#[test]
fn a_room_past_the_most_guests_is_refused_and_changes_nothing() {
    let mut s = session();
    let people = |n: usize| (0..n).map(|i| format!("p{i}@example.org")).collect::<Vec<_>>().join("; ");
    let id = local(&mut s, json!({"title": "Review", "attendees": people(500)}));
    let room = json!({"id": id, "location": "Elm", "rooms": "elm@example.org"});
    let said = s.run("calendar.edit", &room).unwrap_err().to_string();
    assert!(said.contains("500"), "{said}");
    assert_eq!((guests(&s, id).len(), s.mailbox.event(id).unwrap().location.as_str()), (500, ""));
    s.run("calendar.edit", &json!({"id": id, "attendees": people(499), "rooms": "elm@example.org"})).unwrap();
    assert_eq!((guests(&s, id).len(), guests(&s, id)[499].1), (500, GuestKind::Room));
}

#[test]
fn people_and_rooms_are_changed_apart() {
    let mut s = session();
    let id = local(&mut s, json!({"title": "Review", "attendees": "cy@example.org", "rooms": "elm@example.org"}));
    s.mailbox.event_mut(id).unwrap().attendees[1].response = Response::Accepted;
    // Other people: the room stays booked, with its answer.
    s.run("calendar.edit", &json!({"id": id, "attendees": "bo@example.org; elm@example.org"})).unwrap();
    let elm = ("elm@example.org".to_string(), GuestKind::Room, Response::Accepted);
    assert_eq!(guests(&s, id), [("bo@example.org".into(), GuestKind::Person, Response::None), elm.clone()]);
    // Another room: the people stay.
    s.run("calendar.edit", &json!({"id": id, "rooms": "elm@example.org; oak@example.org"})).unwrap();
    assert_eq!(guests(&s, id).len(), 3);
    assert_eq!(guests(&s, id)[1], elm);
    s.run("calendar.edit", &json!({"id": id, "rooms": ""})).unwrap();
    assert_eq!(guests(&s, id), [("bo@example.org".into(), GuestKind::Person, Response::None)]);
    // Nobody invited any more: nothing is booked either, unless it is said.
    s.run("calendar.edit", &json!({"id": id, "rooms": "elm@example.org"})).unwrap();
    s.run("calendar.edit", &json!({"id": id, "attendees": "", "optional": ""})).unwrap();
    assert!(guests(&s, id).is_empty());
}

#[test]
fn a_room_is_told_apart_in_tracking_and_gets_no_mail_of_its_own() {
    let mut s = session();
    let id = local(&mut s, json!({"title": "Review", "attendees": "cy@example.org", "rooms": "elm@example.org"}));
    let told = s.run("calendar.tracking", &json!({"id": id})).unwrap();
    assert_eq!((&told["attendees"][0]["kind"], &told["attendees"][1]["kind"]), (&json!("person"), &json!("room")));
    assert_eq!(s.run("calendar.contactAttendees", &json!({"id": id})).unwrap()["to"], 1);
}

#[test]
fn a_room_stays_booked_unless_it_or_the_last_person_is_taken_out() {
    let mut s = session();
    let id = local(&mut s, json!({"title": "Focus", "location": "Elm", "rooms": "elm@example.org"}));
    let booked = |s: &Session| s.mailbox.event(id).unwrap().attendees.iter().filter(|a| !a.kind.is_person()).count();
    // Nobody was invited, and nobody is taken out.
    s.run("calendar.edit", &json!({"id": id, "optional": ""})).unwrap();
    s.run("calendar.edit", &json!({"id": id, "attendees": "", "optional": ""})).unwrap();
    assert_eq!(booked(&s), 1);
    // What isn't text says nothing of which rooms.
    for rooms in [json!(null), json!([]), json!(["elm@example.org"]), json!(1), json!(false)] {
        assert!(s.run("calendar.edit", &json!({"id": id, "rooms": rooms})).is_err(), "{rooms}");
        assert_eq!(booked(&s), 1, "{rooms}");
    }
    s.run("calendar.edit", &json!({"id": id, "attendees": "cy@example.org"})).unwrap();
    assert_eq!(booked(&s), 1);
    s.run("calendar.edit", &json!({"id": id, "attendees": ""})).unwrap();
    assert_eq!(booked(&s), 0);
}
