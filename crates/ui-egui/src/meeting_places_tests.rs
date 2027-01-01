// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The Where line: what it reads, writes and offers.

use egui_kittest::kittest::Queryable as _;
use mailcraft_model::Id;
use mailcraft_time::Date;

use super::*;
use crate::MailApp;
use crate::forms::EventForm;

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;

fn session() -> Session {
    let mut s = Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0);
    s.prefs.twelve_hour = false;
    s.run(
        "calendar.places",
        &json!({"places": [
            {"name": "Oak", "address": "oak@example.org", "about": "8 seats"},
            {"name": "Elm", "address": "elm@example.org"},
            {"name": "Shared Zoom", "address": "zoom@example.org", "online": true},
            {"name": "Discord", "detail": "list", "choices": ["General", "Design"]},
            {"name": "Phone", "detail": "text"},
        ]}),
    )
    .unwrap();
    s
}

fn day() -> Date {
    Date::new(2026, 10, 14).unwrap()
}

fn around(from: u32, to: u32) -> Around {
    Around { span: Some((from, to)), day: day(), teams: false, teams_made: false, teams_offered: false }
}

fn local(s: &Session) -> Id {
    s.mailbox.calendars.iter().find(|c| c.origin.is_local()).unwrap().id
}

fn busy(list: &[(u32, u32, ShowAs)]) -> Day {
    Day { busy: list.to_vec(), unknown: String::new() }
}

/// A saved meeting in Elm and on Discord, with one person.
fn saved(s: &mut Session) -> Id {
    let params = json!({"title": "Review", "start": "2026-10-14T13:00", "end": "2026-10-14T14:00", "calendar": local(s),
        "location": "Elm; Discord: Design; by the stairs", "attendees": "cy@example.org", "rooms": "elm@example.org"});
    s.run("calendar.newMeeting", &params).unwrap()["id"].as_u64().unwrap()
}

#[test]
fn a_meeting_opens_with_its_places_and_saves_as_it_was() {
    let mut s = session();
    let id = saved(&mut s);
    let form = EventForm::edit(&s, &json!({"id": id})).unwrap();
    assert_eq!(form.command(), ("calendar.edit", json!({"id": id})), "opening it changes nothing");
    let e = s.mailbox.event(id).unwrap();
    let (places, text) = Where::of(&s, &e.location, &e.attendees, false);
    let names: Vec<_> = places.picked.iter().map(|p| (p.name.as_str(), p.detail.as_str(), p.booked.is_some())).collect();
    assert_eq!(names, [("Elm", "", true), ("Discord", "Design", false)]);
    assert_eq!(text, "by the stairs");
    assert_eq!(places.line(&text, false), "Elm; Discord: Design; by the stairs");
    assert_eq!(places.rooms(), "Elm <elm@example.org>");
}

#[test]
fn a_line_that_names_no_place_stays_as_it_was_written() {
    let s = session();
    for line in ["Room 4;  second floor ;", "https://example.org/a;b", "Microsoft Teams"] {
        let (places, text) = Where::of(&s, line, &[], false);
        assert_eq!((places.picked.len(), text.as_str(), places.line(&text, false).as_str()), (0, line, line));
    }
    let (places, text) = Where::of(&s, "Teams; Room 4", &[], true);
    assert_eq!((text.as_str(), places.line(&text, true).as_str()), ("Teams; Room 4", "Teams; Room 4"));
    // A Teams meeting says so by its own mark, and with another place in the line.
    let (mut places, text) = Where::of(&s, "Microsoft Teams Meeting", &[], true);
    assert_eq!((text.as_str(), places.line(&text, true).as_str()), ("", ""));
    places.book(&s.prefs.places[1]);
    assert_eq!(places.line("", true), "Elm; Teams");
    // A room the line doesn't name is on it all the same.
    let room = Attendee { address: Address::new("Pine", "pine@example.org"), kind: GuestKind::Room, ..Default::default() };
    let (places, text) = Where::of(&s, "Upstairs", &[room], false);
    assert_eq!((places.picked[0].name.as_str(), text.as_str()), ("Pine", "Upstairs"));
}

#[test]
fn a_place_is_taken_by_others_and_never_by_the_meeting_itself() {
    let mut s = session();
    let id = saved(&mut s);
    let e = s.mailbox.event(id).unwrap();
    let (mut places, _) = Where::of(&s, &e.location, &e.attendees, false);
    places.note_own(&around(780, 840));
    let taken = |places: &Where, from, to| places.taken("ELM@example.org", &around(from, to));
    assert_eq!(taken(&places, 780, 840), None, "nothing is known yet");
    places.note_days(vec![("elm@example.org".into(), busy(&[(780, 840, ShowAs::Busy)]))], String::new());
    assert_eq!(taken(&places, 780, 840), Some(None));
    assert_eq!(taken(&places, 810, 870), Some(None), "moved by half an hour, it is its own time still");
    // Somebody else's meeting runs into it.
    places.note_days(vec![("elm@example.org".into(), busy(&[(780, 900, ShowAs::Busy)]))], String::new());
    assert_eq!(taken(&places, 780, 840), Some(None));
    assert_eq!(taken(&places, 810, 870), Some(Some((840, 900))));
    // Another room, or what leaves one free.
    places.note_days(
        vec![
            ("oak@example.org".into(), busy(&[(600, 660, ShowAs::Free), (780, 840, ShowAs::Tentative)])),
            ("zoom@example.org".into(), Day { busy: Vec::new(), unknown: "No such mailbox".into() }),
        ],
        String::new(),
    );
    assert_eq!(places.taken("oak@example.org", &around(600, 660)), Some(None));
    assert_eq!(places.taken("oak@example.org", &around(780, 780)), Some(Some((780, 840))));
    assert_eq!(places.taken("zoom@example.org", &around(780, 840)), None);
}

#[test]
fn what_is_typed_finds_places_and_each_is_offered_once() {
    let s = session();
    let mut places = Where::default();
    let names = |places: &Where, typed: &str| places.offered(&s, typed).iter().map(|p| p.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&places, ""), ["Oak", "Elm", "Shared Zoom", "Discord", "Phone"]);
    assert_eq!(names(&places, "8 SEATS"), ["Oak"]);
    places.book(&s.prefs.places[0]);
    places.book(&s.prefs.places[3]);
    assert_eq!(names(&places, ""), ["Elm", "Shared Zoom", "Phone"]);
    assert_eq!(places.picked[1].detail, "General", "the first of a list, until another is chosen");
    assert_eq!(places.wanted(&s), ["oak@example.org"]);
    places.open = true;
    assert_eq!(places.wanted(&s), ["elm@example.org", "oak@example.org", "zoom@example.org"]);
}

#[test]
fn the_list_is_written_as_the_command_takes_it() {
    let mut s = session();
    let mut editor = Editor::open(&s);
    let before = s.prefs.places.clone();
    s.run("calendar.places", &editor.params().unwrap()).unwrap();
    assert_eq!(s.prefs.places, before);
    editor.lines[3].choices = " General ,, Workshop".into();
    editor.lines.push(Line { what: What::Room, place: Place::default(), choices: String::new() });
    s.run("calendar.places", &editor.params().unwrap()).unwrap();
    assert_eq!(s.prefs.places[3].choices, ["General", "Workshop"]);
    assert_eq!(s.prefs.places.len(), 5, "an empty line is no place");
    editor.lines[5].place.name = "Ash".into();
    assert_eq!(editor.params(), None, "a room without an address can't be booked");
}

fn window(s: Session) -> egui_kittest::Harness<'static, MailApp> {
    let mut app = MailApp::new(s, crate::Services::default());
    app.autosave = false;
    let mut h = egui_kittest::Harness::builder()
        .with_accessibility_check(false)
        .allow_missing_glyphs()
        .with_size(egui::vec2(1280.0, 800.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, app: &mut MailApp| {
                let ctx = ui.ctx().clone();
                app.logic(&ctx);
                app.ui(ui);
            },
            app,
        );
    h.run_steps(8);
    let _ = h.state_mut().execute("ui.dismissReminder", json!({"all": true}));
    h
}

fn click(h: &mut egui_kittest::Harness<'static, MailApp>, label: &str) {
    let at = h.query_all_by_label(label).last().unwrap_or_else(|| panic!("no {label}")).rect().center();
    h.event(egui::Event::PointerMoved(at));
    h.step();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    h.run_steps(3);
}

fn key(h: &mut egui_kittest::Harness<'static, MailApp>, key: Key) {
    h.key_press(key);
    h.run_steps(3);
}

/// What the open form would run.
fn form(h: &egui_kittest::Harness<'static, MailApp>) -> (&'static str, Value) {
    h.state().windows.event_form().expect("a form").command()
}

#[test]
fn places_are_picked_with_the_mouse_and_the_keyboard() {
    let s = session();
    let calendar = local(&s);
    let mut h = window(s);
    h.state_mut().execute("ui.openWindow", json!({"new": "appointment", "calendar": calendar, "title": "Review"})).unwrap();
    h.run_steps(5);
    assert_eq!(form(&h).0, "calendar.new");
    click(&mut h, "Places");
    assert!(h.query_by_label("Bookable").is_some() && h.query_by_label("Always available").is_some());
    click(&mut h, "Elm");
    let (command, params) = form(&h);
    assert_eq!((command, &params["location"], &params["rooms"]), ("calendar.newMeeting", &json!("Elm"), &json!("Elm <elm@example.org>")));
    assert!(h.query_by_label("Bookable").is_none(), "the list closes");
    // The keyboard: the third that is left, with Enter, which saves nothing.
    click(&mut h, "Places");
    for _ in 0..3 {
        key(&mut h, Key::ArrowDown);
    }
    key(&mut h, Key::Enter);
    assert_eq!(form(&h).1["location"], "Elm; Discord: General");
    // Escape closes the list and not the window.
    click(&mut h, "Places");
    assert!(h.query_by_label("Bookable").is_some());
    key(&mut h, Key::Escape);
    assert!(h.query_by_label("Bookable").is_none());
    assert_eq!(form(&h).1["location"], "Elm; Discord: General");
    // And the cross takes one off: with no room, nobody is invited.
    click(&mut h, "Remove Elm");
    assert_eq!((&form(&h).1["location"], &form(&h).1["rooms"]), (&json!("Discord: General"), &Value::Null));
}

#[test]
fn the_list_is_edited_over_the_form() {
    let mut s = session();
    s.prefs.places.clear();
    let mut h = window(s);
    h.state_mut().execute("ui.openWindow", json!({"new": "appointment", "title": "Review"})).unwrap();
    h.run_steps(5);
    click(&mut h, "Places");
    click(&mut h, "Edit Places…");
    assert!(h.query_by_label("Add Place").is_some());
    key(&mut h, Key::Escape);
    assert!(h.query_by_label("Add Place").is_none());
    assert_eq!(form(&h).0, "calendar.new", "the form is still there");
}
