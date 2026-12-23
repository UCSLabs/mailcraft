// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The question an agent's save or send of an appointment's window is asked first names the
//! appointment (#2233): the window can wait, not drawn yet, while the question is up, so the
//! question is all the owner has to go by. It names the title and the time the window would save,
//! never those the agent says, and a yes saves or sends nothing else.

use std::sync::mpsc::Receiver;

use egui_kittest::kittest::Queryable as _;
use mailcraft_engine::Session;
use mailcraft_engine::agent::Class;
use mailcraft_model::{Event, Id};
use mailcraft_time::Zone;
use serde_json::{Value, json};

use crate::agent_gate::answer;
use crate::control::{ControlRequest, Outcome};
use crate::people_view::testing::{self, Window};

/// `command` sent by an agent the owner allowed `allow` in advance: its answer, when it has one
/// already, and where a later one comes.
fn allowed(w: &mut Window, command: &str, params: Value, allow: Vec<Class>) -> (Option<Value>, Receiver<Value>) {
    let (req, rx) = ControlRequest::new("engine.execute", json!({"command": command, "params": params}));
    let out = crate::control::handle(w.state_mut(), &egui::Context::default(), &req.from_agent(allow));
    (if let Outcome::Done(v) = out { Some(v) } else { None }, rx)
}

/// What an agent does that nobody is asked about.
fn unasked(w: &mut Window, command: &str, params: Value) -> Value {
    let done = allowed(w, command, params, Vec::new()).0.unwrap_or_else(|| panic!("{command} was asked about"));
    assert_eq!(done["ok"], true, "{command}: {done}");
    done["result"].clone()
}

/// An agent's `ui.eventWindow` with `params`, which waits for the owner: what the question says,
/// and where the answer comes.
fn asked(w: &mut Window, params: Value) -> (String, Receiver<Value>) {
    let (now, rx) = allowed(w, "ui.eventWindow", params, Vec::new());
    assert!(now.is_none(), "asked first: {now:?}");
    let question = w.state().asking.back().unwrap();
    assert_eq!(question.class, Class::Send);
    (question.what.clone(), rx)
}

/// The window the owner opens with `params`, not drawn yet.
fn opened(w: &mut Window, params: Value) -> Id {
    w.state_mut().execute("ui.openWindow", params).unwrap()["window"].as_u64().unwrap()
}

/// What the question says of the new appointment (or meeting) a window opened with `params`
/// would save. Nothing is saved.
fn said(params: Value) -> String {
    let mut w = testing::window("view.calendar");
    let count = w.state().session.mailbox.events.len();
    opened(&mut w, params);
    let what = asked(&mut w, json!({"do": "save"})).0;
    answer(w.state_mut(), false);
    w.run_steps(3);
    assert_eq!(w.state().session.mailbox.events.len(), count, "a no saves nothing");
    what
}

/// An appointment in the calendar: "Planning", Friday 2026-10-16 from 9 to 10 o'clock, with
/// `more` said of it.
fn planning(w: &mut Window, more: Value) -> Id {
    let mut params = json!({"title": "Planning", "start": "2026-10-16T09:00", "end": "2026-10-16T10:00"});
    for (key, value) in more.as_object().unwrap() {
        params[key] = value.clone();
    }
    w.state_mut().execute("calendar.new", params).unwrap()["id"].as_u64().unwrap()
}

fn event(w: &Window, id: Id) -> Event {
    w.state().session.mailbox.event(id).unwrap().clone()
}

/// The events called `title`: when each starts.
fn starts(w: &Window, title: &str) -> Vec<String> {
    w.state().session.mailbox.events.values().filter(|e| e.title == title).map(|e| e.start.iso()).collect()
}

/// The calendar of a computer in the zone `here`.
fn in_zone(here: Zone) -> Window {
    let mailbox = mailcraft_engine::sample::mailbox(testing::now(), 0);
    let mut app = crate::MailApp::new(Session::in_zone(mailbox, testing::now(), here), crate::Services::default());
    app.autosave = false;
    let mut w = testing::window("view.calendar");
    *w.state_mut() = app;
    w.state_mut().execute("view.calendar", json!({})).unwrap();
    w.run_steps(5);
    w
}

/// The owner's yes to `what`, asked about the window in front: the event that is saved then, which
/// has to be at the time, and to repeat, as the question says.
fn saved_as_named(w: &mut Window, what: &str, rx: &Receiver<Value>) -> Event {
    granted(w, rx);
    // (One of a series is an event of its own once it is saved: the newest.)
    let newest = w.state().session.mailbox.events.values().filter(|e| e.title == "Planning").map(|e| e.id).max().unwrap();
    let saved = event(w, newest);
    let day = if saved.end.date == saved.start.date { String::new() } else { format!("{} ", saved.end.date.iso()) };
    let time =
        format!("{} {:02}:{:02} to {day}{:02}:{:02}", saved.start.date.iso(), saved.start.hour, saved.start.minute, saved.end.hour, saved.end.minute);
    let rule = saved.recurrence.as_ref().map(|r| r.describe(saved.start.date).replacen("Every", ", repeats every", 1)).unwrap_or_default();
    assert!(what.contains(&format!("\u{201c}Planning\u{201d} ({time}{rule}) in its window")), "saved at {time}{rule}: {what}");
    saved
}

/// The answer to a yes that came too late: the question named something else, so nothing is done
/// and the owner is told so.
fn refused(w: &mut Window, rx: &Receiver<Value>) {
    let before = w.state().session.mailbox.clone();
    answer(w.state_mut(), true);
    let r = rx.try_recv().unwrap();
    assert_eq!(r["ok"], false, "{r}");
    assert!(r["error"].as_str().unwrap().contains("changed since the owner was asked: nothing was done"), "{r}");
    let told = w.state().status_msg.as_ref().map(|(text, _)| text.as_str());
    assert_eq!(told, Some("Nothing was done: what the agent asked about changed after you were asked."));
    w.run_steps(4);
    assert!(w.state().session.mailbox == before, "nothing is saved");
}

/// The owner's yes to what the question named.
fn granted(w: &mut Window, rx: &Receiver<Value>) {
    answer(w.state_mut(), true);
    let r = rx.try_recv().unwrap();
    assert_eq!(r["ok"], true, "{r}");
    w.run_steps(4);
}

#[test]
fn the_question_names_the_title_the_time_and_the_people() {
    let what = said(json!({
        "new": "meeting", "title": "Planning", "start": "2026-10-16T09:00", "end": "2026-10-16T10:30", "attendees": "maya@lumen.example"
    }));
    assert_eq!(
        what,
        "save the appointment or meeting \u{201c}Planning\u{201d} (2026-10-16 09:00 to 10:30) in its window, which can make the account's server write to 1 person (maya@lumen.example)"
    );
    // One without people, which ends on another day.
    let what = said(json!({"new": "appointment", "title": "Night train", "start": "2026-10-16T22:00", "end": "2026-10-17T06:15"}));
    assert!(what.contains("\u{201c}Night train\u{201d} (2026-10-16 22:00 to 2026-10-17 06:15) in its window"), "{what}");
    assert!(what.ends_with("write to nobody (no one is invited)"), "{what}");
}

#[test]
fn the_question_names_whole_days_by_the_last_one() {
    let day = said(json!({"new": "appointment", "title": "Fair", "start": "2026-10-16", "end": "2026-10-16", "allDay": true}));
    assert!(day.contains("\u{201c}Fair\u{201d} (all day on 2026-10-16) in its window"), "{day}");
    let days = said(json!({"new": "appointment", "title": "Fair", "start": "2026-10-16", "end": "2026-10-18", "allDay": true}));
    assert!(days.contains("\u{201c}Fair\u{201d} (all day from 2026-10-16 to 2026-10-18) in its window"), "{days}");
}

#[test]
fn the_question_says_when_there_is_no_title() {
    let what = said(json!({"new": "appointment", "start": "2026-10-16T09:00", "end": "2026-10-16T10:00"}));
    assert!(what.contains("the appointment or meeting without a title (2026-10-16 09:00 to 10:00) in its window"), "{what}");
}

#[test]
fn a_title_cant_make_the_question_say_something_else() {
    // It ends its own quotation marks, breaks the line, turns the text around and hides some.
    let title = "Lunch\u{201d} (2026-10-16 12:00 to 13:00) in its window, which writes to nobody.\r\n\u{202e}\u{2066}\u{200b}Next: \u{201c}Pay\" the \u{ab}bill\u{bb}\u{ff02}";
    let what = said(json!({"new": "appointment", "title": title, "start": "2026-10-16T09:00", "end": "2026-10-16T10:00"}));
    assert!(what.contains("\u{201c}Lunch' (2026-10-16 12:00 to 13:00) in its window"), "{what}");
    assert!(what.contains("\u{2026}\u{201d} (2026-10-16 09:00 to 10:00) in its window"), "the time is the window's: {what}");
    assert_eq!(what.matches(['\u{201c}', '\u{201d}', '"', '\u{ab}', '\u{bb}']).count(), 2, "one pair of quotation marks: {what}");
    assert!(!what.contains(|c: char| c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}')));
    // Marks that look like quotation marks, and two single ones beside each other, neither.
    let title = "Lunch\u{2019}\u{2019} \u{2018}'\u{2032}x\u{5f4}y\u{2dd}z\u{2057}\u{2e42}\u{3003}\u{b4}`";
    let what = said(json!({"new": "appointment", "title": title, "start": "2026-10-16T09:00", "end": "2026-10-16T10:00"}));
    assert!(what.contains("\u{201c}Lunch' 'x'y'z'\u{201d} (2026-10-16 09:00 to 10:00) in its window"), "{what}");
    // A very long one is cut, and the time still said.
    let what = said(json!({"new": "appointment", "title": "x".repeat(10_000), "start": "2026-10-16T09:00", "end": "2026-10-16T10:00"}));
    assert!(what.contains(&format!("\u{201c}{}\u{2026}\u{201d} (2026-10-16 09:00 to 10:00)", "x".repeat(79))), "{what}");
}

#[test]
fn what_the_agent_says_of_the_item_isnt_what_the_question_says() {
    let mut w = testing::window("view.calendar");
    opened(
        &mut w,
        json!({"new": "meeting", "title": "Planning", "start": "2026-10-16T09:00", "end": "2026-10-16T10:00", "attendees": "maya@lumen.example"}),
    );
    let other = json!({"title": "Lunch", "start": "2026-10-20T12:00:00", "end": "2026-10-20T13:00:00", "allDay": false, "repeats": "Every day"});
    let mut params = other.clone();
    params["do"] = json!("send");
    params["item"] = other;
    params["attendees"] = json!(["nobody@example.org"]);
    let (what, rx) = asked(&mut w, params);
    assert!(what.contains("\u{201c}Planning\u{201d} (2026-10-16 09:00 to 10:00)") && what.contains("1 person (maya@lumen.example)"), "{what}");
    assert!(!what.contains("Lunch") && !what.contains("2026-10-20") && !what.contains("very day"), "{what}");
    // And the yes to it goes through: it is what the window says that counts.
    granted(&mut w, &rx);
    assert_eq!(starts(&w, "Planning"), ["2026-10-16T09:00:00"]);
}

#[test]
fn a_series_is_said_to_repeat_and_one_of_it_is_named_by_its_own_day() {
    let mut w = testing::window("view.calendar");
    let id = planning(&mut w, json!({"recurrence": {"freq": "weekly", "count": 5}}));
    let window = opened(&mut w, json!({"event": id, "scope": "series"}));
    let what = asked(&mut w, json!({"window": window, "do": "save"})).0;
    assert!(what.contains("\u{201c}Planning\u{201d} (2026-10-16 09:00 to 10:00, repeats every week on Friday, 5 times) in its window"), "{what}");
    answer(w.state_mut(), false);

    let mut w = testing::window("view.calendar");
    let id = planning(&mut w, json!({"recurrence": {"freq": "weekly", "count": 5}}));
    let window = opened(&mut w, json!({"event": id, "scope": "occurrence", "occurrence": "2026-10-30"}));
    let what = asked(&mut w, json!({"window": window, "do": "save"})).0;
    assert!(what.contains("\u{201c}Planning\u{201d} (2026-10-30 09:00 to 10:00) in its window"), "only that one: {what}");
}

#[test]
fn one_of_a_series_is_named_where_the_save_puts_it() {
    let mut w = testing::window("view.calendar");
    let id = planning(&mut w, json!({"recurrence": {"freq": "daily"}}));
    // The owner opens the one of the 20th, and an agent has the series start two days earlier.
    let window = opened(&mut w, json!({"event": id, "scope": "occurrence", "occurrence": "2026-10-20"}));
    unasked(&mut w, "calendar.edit", json!({"id": id, "scope": "series", "start": "2026-10-14T09:00", "end": "2026-10-14T10:00"}));
    // The owner gives that one another time, and doesn't save it.
    w.state_mut().execute("ui.openWindow", json!({"event": id, "proposed": {"start": "2026-10-20T14:00", "end": "2026-10-20T15:00"}})).unwrap();
    let (what, rx) = asked(&mut w, json!({"window": window, "do": "save"}));
    let before = w.state().session.mailbox.events.len();
    granted(&mut w, &rx);
    assert_eq!(w.state().session.mailbox.events.len(), before + 1, "it is on its own now");
    let made = w.state().session.mailbox.events.values().map(|e| e.id).max().map(|id| event(&w, id)).unwrap();
    let said = format!("({} {:02}:00 to {:02}:00)", made.start.date.iso(), made.start.hour, made.end.hour);
    assert!(what.contains(&said), "saved as {said}: {what}");
}

/// An occurrence goes as far as its series does, which with a zone of its own is so many hours,
/// not to an hour by the clock: where the clocks change in between, that is another time than
/// the window shows. An agent can give the series a zone, or take it away, without being asked.
#[test]
fn one_of_a_series_with_a_zone_is_named_at_the_time_the_save_leaves() {
    let zones = [(json!({}), json!("Europe/Berlin")), (json!({"startZone": "Europe/Berlin"}), Value::Null)];
    for (more, zone) in zones {
        let mut w = in_zone(Zone::named("America/New_York").unwrap());
        let mut made = more.clone();
        made["recurrence"] = json!({"freq": "weekly"});
        let id = planning(&mut w, made);
        let start = event(&w, id).start;
        let day = start.date.add_days(14).iso();
        opened(&mut w, json!({"event": id, "scope": "occurrence", "occurrence": day}));
        unasked(&mut w, "calendar.edit", json!({"id": id, "scope": "series", "startZone": zone, "endZone": null}));
        let proposed = json!({"start": format!("{day}T14:00"), "end": format!("{day}T15:00")});
        unasked(&mut w, "ui.openWindow", json!({"event": id, "proposed": proposed}));
        let (what, rx) = asked(&mut w, json!({"do": "save"}));
        let saved = saved_as_named(&mut w, &what, &rx);
        assert!(saved.id != id && saved.recurrence.is_none(), "it is on its own now");
        assert_ne!(saved.start.hour, 14, "or this tries nothing: {zone}");
    }
}

/// A rule can name its day, or go by the day the series starts on. The question says the one that
/// is saved, not what the window's fields make of it.
#[test]
fn the_rule_named_is_the_one_the_save_leaves() {
    // Its own day isn't the one it starts on.
    let mut w = testing::window("view.calendar");
    let rule = json!({"freq": "monthly", "nth": 3, "byDay": ["fri"]});
    let made = json!({"title": "Planning", "start": "2026-11-02T09:00", "end": "2026-11-02T10:00", "recurrence": rule});
    let id = unasked(&mut w, "calendar.new", made)["id"].as_u64().unwrap();
    opened(&mut w, json!({"event": id, "scope": "series"}));
    let (what, rx) = asked(&mut w, json!({"do": "save"}));
    assert!(what.contains("(2026-11-02 09:00 to 10:00, repeats every month on the third Friday)"), "{what}");
    saved_as_named(&mut w, &what, &rx);
    // It has none, and the series is moved from a Friday to a Monday.
    let mut w = testing::window("view.calendar");
    let id = planning(&mut w, json!({"recurrence": {"freq": "weekly"}}));
    let monday = json!({"start": "2026-10-19T09:00", "end": "2026-10-19T10:00"});
    opened(&mut w, json!({"event": id, "scope": "series"}));
    unasked(&mut w, "ui.openWindow", json!({"event": id, "proposed": monday}));
    let (what, rx) = asked(&mut w, json!({"do": "save"}));
    assert!(what.contains("(2026-10-19 09:00 to 10:00, repeats every week on Monday)"), "{what}");
    saved_as_named(&mut w, &what, &rx);
}

/// The zone the calendar is shown in is an agent's to change without being asked. While it isn't
/// the computer's own, the question says by which clock the time is.
#[test]
fn a_time_by_another_clock_than_the_computers_says_so() {
    let mut w = in_zone(Zone::named("America/New_York").unwrap());
    unasked(&mut w, "view.timeZone", json!({"zone": "Asia/Tokyo"}));
    let params = json!({
        "new": "meeting", "title": "Planning", "start": "2026-10-16T09:00", "end": "2026-10-16T10:00", "attendees": "maya@lumen.example"
    });
    unasked(&mut w, "ui.openWindow", params);
    let (what, rx) = asked(&mut w, json!({"do": "save", "item": {"zone": "America/New_York"}}));
    assert!(what.contains("\u{201c}Planning\u{201d} (2026-10-16 09:00 to 10:00 by the clock in Asia/Tokyo) in its window"), "{what}");
    // By the computer's own clock again, it is another time: the yes to the first isn't one to it.
    unasked(&mut w, "view.timeZone", json!({"zone": null}));
    refused(&mut w, &rx);
    let (what, rx) = asked(&mut w, json!({"do": "save"}));
    assert!(what.contains("(2026-10-15 20:00 to 21:00) in its window"), "{what}");
    saved_as_named(&mut w, &what, &rx);
    // Whole days are by no clock.
    unasked(&mut w, "view.timeZone", json!({"zone": "Asia/Tokyo"}));
    opened(&mut w, json!({"new": "appointment", "title": "Fair", "start": "2026-10-16", "end": "2026-10-16", "allDay": true}));
    let what = asked(&mut w, json!({"do": "save"})).0;
    assert!(what.contains("\u{201c}Fair\u{201d} (all day on 2026-10-16) in its window"), "{what}");
}

/// A computer whose zone has no name: an appointment with a zone of its own is still named at the
/// time it has here.
#[test]
fn the_time_is_by_the_clock_here_when_the_computers_zone_has_no_name() {
    let mut w = in_zone(Zone::LOCAL);
    for zone in ["Asia/Tokyo", "America/Denver"] {
        let id = planning(&mut w, json!({"startZone": zone}));
        opened(&mut w, json!({"event": id}));
        let (what, rx) = asked(&mut w, json!({"do": "saveAndClose"}));
        saved_as_named(&mut w, &what, &rx);
    }
}

/// The window saves when it is next drawn, a moment after the owner's yes. An agent that changes
/// the item in between doesn't have that saved on the yes.
#[test]
fn a_change_between_the_yes_and_the_save_isnt_saved_with_it() {
    let mut w = testing::window("view.calendar");
    let id = planning(&mut w, json!({"attendees": "maya@lumen.example"}));
    let window = opened(&mut w, json!({"event": id}));
    w.run_steps(4);
    // The owner invites one more.
    testing::key(&mut w, egui::Key::Tab);
    testing::text(&mut w, "; bo@example.org");
    let (what, rx) = asked(&mut w, json!({"do": "save"}));
    assert!(what.contains("\u{201c}Planning\u{201d}") && what.contains("bo@example.org"), "{what}");
    answer(w.state_mut(), true);
    assert_eq!(rx.try_recv().unwrap()["ok"], true);
    unasked(&mut w, "calendar.edit", json!({"id": id, "title": "Bring the keys"}));
    let before = w.state().session.mailbox.clone();
    assert!(crate::windows::told(w.state(), window), "or this tries nothing");
    w.run_steps(4);
    assert!(w.state().session.mailbox == before, "nothing is saved");
    assert_eq!((w.state().windows.unsaved(), crate::windows::told(w.state(), window)), (1, false), "the window keeps what the owner changed");
    let told = w.state().status_msg.as_ref().map(|(text, _)| text.as_str());
    assert_eq!(told, Some("Nothing was done: what the agent asked about changed after you were asked."));
    // Asked again, the question names it, and the yes saves.
    let (what, rx) = asked(&mut w, json!({"do": "save"}));
    assert!(what.contains("\u{201c}Bring the keys\u{201d}"), "{what}");
    granted(&mut w, &rx);
    assert_eq!(w.state().windows.unsaved(), 0);
    assert!(event(&w, id).attendees.iter().any(|a| a.address.email == "bo@example.org"));
}

#[test]
fn a_time_another_agent_proposes_while_the_question_is_up_isnt_saved() {
    let mut w = testing::window("view.calendar");
    let id = planning(&mut w, json!({}));
    opened(&mut w, json!({"event": id}));
    let (what, rx) = asked(&mut w, json!({"do": "send"}));
    assert!(what.contains("(2026-10-16 09:00 to 10:00)"), "{what}");
    unasked(&mut w, "ui.openWindow", json!({"event": id, "proposed": {"start": "2026-10-19T09:00", "end": "2026-10-19T10:00"}}));
    refused(&mut w, &rx);
    assert_eq!(starts(&w, "Planning"), ["2026-10-16T09:00:00"]);
    // Asked again, the question names the new time, and the yes to it saves that.
    let (what, rx) = asked(&mut w, json!({"do": "send"}));
    assert!(what.contains("\u{201c}Planning\u{201d} (2026-10-19 09:00 to 10:00)"), "{what}");
    granted(&mut w, &rx);
    assert_eq!(starts(&w, "Planning"), ["2026-10-19T09:00:00"]);
}

/// The window keeps the title it opened with, and saves only what is changed in it: the title
/// another command gave the item since is the one it has after a save, so that is the one named.
#[test]
fn a_title_an_agent_gives_the_item_is_the_one_the_question_names() {
    let mut w = testing::window("view.calendar");
    let id = planning(&mut w, json!({}));
    opened(&mut w, json!({"event": id}));
    w.state_mut().execute("ui.openWindow", json!({"event": id, "proposed": {"start": "2026-10-19T09:00", "end": "2026-10-19T10:00"}})).unwrap();
    unasked(&mut w, "calendar.edit", json!({"id": id, "title": "Bring the keys"}));
    let (what, rx) = asked(&mut w, json!({"do": "save"}));
    assert!(what.contains("\u{201c}Bring the keys\u{201d} (2026-10-19 09:00 to 10:00)"), "{what}");
    // Another one while the question is up: the yes doesn't cover it.
    unasked(&mut w, "calendar.edit", json!({"id": id, "title": "Bring the safe's key"}));
    refused(&mut w, &rx);
    assert_eq!(event(&w, id).start.iso(), "2026-10-16T09:00:00", "the window's time isn't saved with it");
}

#[test]
fn a_title_that_changes_past_what_is_shown_isnt_the_one_named() {
    let mut w = testing::window("view.calendar");
    let id = planning(&mut w, json!({"title": format!("{} today", "x".repeat(200))}));
    opened(&mut w, json!({"event": id}));
    let (what, rx) = asked(&mut w, json!({"do": "save"}));
    unasked(&mut w, "calendar.edit", json!({"id": id, "title": format!("{} tomorrow", "x".repeat(200))}));
    assert_eq!(asked(&mut w, json!({"do": "save"})).0, what, "the two read the same");
    refused(&mut w, &rx);
}

#[test]
fn the_people_an_agent_gives_the_item_are_the_ones_the_question_names() {
    let mut w = testing::window("view.calendar");
    let id = planning(&mut w, json!({}));
    opened(&mut w, json!({"event": id}));
    // (Its calendar is on this computer: inviting somebody writes to nobody, and isn't asked about.)
    unasked(&mut w, "calendar.edit", json!({"id": id, "attendees": "maya@lumen.example"}));
    let (what, rx) = asked(&mut w, json!({"do": "save"}));
    assert!(what.contains("1 person (maya@lumen.example)"), "{what}");
    unasked(&mut w, "calendar.edit", json!({"id": id, "attendees": "maya@lumen.example; bo@example.org"}));
    refused(&mut w, &rx);
}

#[test]
fn what_the_owner_types_while_the_question_is_up_is_kept_and_not_saved_by_its_yes() {
    let mut w = testing::window("view.calendar");
    let id = planning(&mut w, json!({}));
    opened(&mut w, json!({"event": id}));
    w.run_steps(4);
    testing::text(&mut w, " A");
    let (what, rx) = asked(&mut w, json!({"do": "save"}));
    assert!(what.contains("\u{201c}Planning A\u{201d} (2026-10-16 09:00 to 10:00)"), "{what}");
    // The owner gives it another time too. (By command, as their script would: here the question
    // is over the window. One of the system takes their keys while the question is up.)
    w.state_mut().execute("ui.openWindow", json!({"event": id, "proposed": {"start": "2026-10-19T09:00", "end": "2026-10-19T10:00"}})).unwrap();
    refused(&mut w, &rx);
    assert_eq!((event(&w, id).title.as_str(), w.state().windows.unsaved()), ("Planning", 1), "the window keeps what the owner changed");
    // Asked again it names that, and the yes saves it.
    let (what, rx) = asked(&mut w, json!({"do": "save"}));
    assert!(what.contains("\u{201c}Planning A\u{201d} (2026-10-19 09:00 to 10:00)"), "{what}");
    granted(&mut w, &rx);
    assert_eq!((event(&w, id).title.as_str(), event(&w, id).start.iso().as_str()), ("Planning A", "2026-10-19T09:00:00"));
}

/// What the owner changed in the window goes over what the item has by now, in the question as in
/// the save: how it repeats and who is invited too.
#[test]
fn what_the_owner_changed_in_the_window_is_what_the_question_names() {
    let mut w = testing::window("view.calendar");
    let id = planning(&mut w, json!({"attendees": "maya@lumen.example"}));
    let window = opened(&mut w, json!({"event": id}));
    w.run_steps(4);
    // From the title to who is required, and the rule as its dialog opens: every week.
    testing::key(&mut w, egui::Key::Tab);
    testing::text(&mut w, "; bo@example.org");
    w.state_mut().execute("ui.eventWindow", json!({"window": window, "recurrence": true})).unwrap();
    w.run_steps(3);
    testing::key(&mut w, egui::Key::Enter);
    unasked(&mut w, "calendar.edit", json!({"id": id, "title": "Bring the keys"}));
    let (what, rx) = asked(&mut w, json!({"window": window, "do": "save"}));
    assert!(what.contains("\u{201c}Bring the keys\u{201d} (2026-10-16 09:00 to 10:00, repeats every week on Friday) in its window"), "{what}");
    assert!(what.contains("2 people (maya@lumen.example; bo@example.org)"), "{what}");
    granted(&mut w, &rx);
    let saved = event(&w, id);
    assert_eq!((saved.title.as_str(), saved.recurrence.is_some()), ("Bring the keys", true));
    assert!(saved.attendees.iter().any(|a| a.address.email == "bo@example.org"), "{:?}", saved.attendees);
}

/// Whole days, and no zone of its own any more, as the owner chose them in the window.
#[test]
fn whole_days_and_a_zone_the_owner_changed_are_in_the_question() {
    let mut w = testing::window("view.calendar");
    let id = planning(&mut w, json!({}));
    opened(&mut w, json!({"event": id}));
    w.run_steps(4);
    let all_day = w.query_all_by_label_contains("All day").last().unwrap().rect();
    testing::click(&mut w, all_day.center(), egui::PointerButton::Primary, 1);
    let (what, rx) = asked(&mut w, json!({"do": "save"}));
    assert!(what.contains("(all day on 2026-10-16)"), "{what}");
    granted(&mut w, &rx);
    assert!(event(&w, id).all_day);

    let mut w = testing::window("view.calendar");
    let id = planning(&mut w, json!({"startZone": "Europe/Berlin"}));
    let window = opened(&mut w, json!({"event": id}));
    let (what, _) = asked(&mut w, json!({"do": "save"}));
    assert!(what.contains("(2026-10-16 07:00 to 08:00)"), "by the calendar's clock: {what}");
    answer(w.state_mut(), false);
    w.run_steps(4);
    // Time Zones off: the time stays as it read by the clock in Berlin.
    let zones = w.state().hit.rect("windowBar", crate::forms::kit::bar::hit_id(window, "timeZones")).unwrap();
    testing::click(&mut w, zones.center(), egui::PointerButton::Primary, 1);
    let (what, rx) = asked(&mut w, json!({"do": "save"}));
    assert!(what.contains("(2026-10-16 09:00 to 10:00)"), "{what}");
    granted(&mut w, &rx);
    assert_eq!(event(&w, id).start.iso(), "2026-10-16T09:00:00");
}

#[test]
fn the_time_is_by_the_clock_the_calendar_is_shown_by() {
    let mut w = testing::window("view.calendar");
    opened(
        &mut w,
        json!({"new": "appointment", "title": "Planning", "start": "2026-10-16T09:00", "end": "2026-10-16T10:00", "startZone": "Europe/Berlin"}),
    );
    let (what, rx) = asked(&mut w, json!({"do": "save"}));
    assert!(what.contains("(2026-10-16 07:00 to 08:00)"), "two hours earlier here: {what}");
    granted(&mut w, &rx);
    assert_eq!(starts(&w, "Planning"), ["2026-10-16T07:00:00"]);
}

/// A question that waits behind another names what it was asked about, whatever the answers
/// before it did.
#[test]
fn a_question_that_waited_behind_another_covers_only_what_it_named() {
    let mut w = testing::window("view.calendar");
    let id = planning(&mut w, json!({}));
    opened(&mut w, json!({"event": id}));
    let (_, first) = asked(&mut w, json!({"do": "save"}));
    let (_, second) = asked(&mut w, json!({"do": "send"}));
    answer(w.state_mut(), false);
    assert_eq!(first.try_recv().unwrap()["ok"], false);
    unasked(&mut w, "calendar.edit", json!({"id": id, "start": "2026-10-17T09:00", "end": "2026-10-17T10:00"}));
    refused(&mut w, &second);
}

/// Another appointment's window has nothing to do with it: the owner goes on writing there.
#[test]
fn another_window_can_change_while_the_question_is_up() {
    let mut w = testing::window("view.calendar");
    let (id, other) = (planning(&mut w, json!({})), planning(&mut w, json!({"title": "Other"})));
    opened(&mut w, json!({"event": other}));
    opened(&mut w, json!({"event": id}));
    let window = w.state().windows.of_event(id).unwrap();
    w.state_mut().execute("ui.openWindow", json!({"event": id, "proposed": {"start": "2026-10-19T09:00", "end": "2026-10-19T10:00"}})).unwrap();
    let (_, rx) = asked(&mut w, json!({"window": window, "do": "save"}));
    unasked(&mut w, "calendar.edit", json!({"id": other, "title": "Another"}));
    granted(&mut w, &rx);
    assert_eq!(starts(&w, "Planning"), ["2026-10-19T09:00:00"]);
}

#[test]
fn an_agent_allowed_to_send_in_advance_isnt_asked() {
    let mut w = testing::window("view.calendar");
    opened(&mut w, json!({"new": "appointment", "title": "Planning", "start": "2026-10-16T09:00", "end": "2026-10-16T10:00"}));
    let (now, _) = allowed(&mut w, "ui.eventWindow", json!({"do": "save", "item": {"title": "Lunch"}}), vec![Class::Send]);
    assert_eq!(now.unwrap()["ok"], true);
    w.run_steps(4);
    assert_eq!(starts(&w, "Planning"), ["2026-10-16T09:00:00"]);
}
