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

/// Which of a series a window saves is what that window was opened for. What the owner said of
/// another window of it, which they closed without saving, isn't said of this one.
#[test]
fn a_window_of_the_series_the_question_names_saves_no_other_part_of_it() {
    for selected in [true, false] {
        let mut w = testing::window("view.calendar");
        let id = planning(&mut w, json!({"recurrence": {"freq": "weekly"}}));
        let day = mailcraft_time::Date::parse_iso("2026-10-30");
        (w.state_mut().session.sel.event, w.state_mut().session.sel.event_day) = (Some(id), day);
        assert_eq!(w.state_mut().run("ui.openWindow", json!({"event": id})).unwrap()["pending"], "confirm");
        w.run_steps(4);
        pressed(&mut w, "Just This One");
        assert!(w.state().windows.of_event(id).is_some());
        w.state_mut().execute("ui.closeWindow", json!({"all": true})).unwrap();
        // The next one is for the series, or for whichever the owner says once it saves.
        unasked(&mut w, "ui.openWindow", json!({"event": id}));
        w.run_steps(4);
        testing::text(&mut w, " A");
        if !selected {
            (w.state_mut().session.sel.event, w.state_mut().session.sel.event_day) = (None, None);
        }
        let (what, rx) = asked(&mut w, json!({"do": "save"}));
        assert!(what.contains("\u{201c}Planning A\u{201d} (2026-10-16 09:00 to 10:00, repeats every week on Friday) in its window"), "{what}");
        granted(&mut w, &rx);
        if selected {
            assert_eq!((testing::dialog(&w), starts(&w, "Planning A").len()), (Some("confirm"), 0), "asked which, and nothing saved until then");
            pressed(&mut w, "The Entire Series");
        }
        assert_eq!((starts(&w, "Planning A"), starts(&w, "Planning").len()), (vec!["2026-10-16T09:00:00".to_string()], 0), "selected: {selected}");
        assert!(event(&w, id).recurrence.is_some() && event(&w, id).exceptions.is_empty());
    }
}

/// The button `label` of the dialog in the main window is clicked.
fn pressed(w: &mut Window, label: &str) {
    let pos = w.query_all_by_label_contains(label).last().unwrap_or_else(|| panic!("nothing says {label}")).rect().center();
    testing::click(w, pos, egui::PointerButton::Primary, 1);
    w.run_steps(4);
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

/// The window is the one its number names, also written as `12.0`, which the command takes for 12:
/// not the one in front.
#[test]
fn the_question_is_about_the_window_its_number_names_however_it_is_written() {
    let mut w = testing::window("view.calendar");
    let (id, other) = (planning(&mut w, json!({})), planning(&mut w, json!({"title": "Other"})));
    let window = opened(&mut w, json!({"event": id}));
    opened(&mut w, json!({"event": other}));
    let (what, rx) = asked(&mut w, json!({"window": window as f64, "do": "save"}));
    assert!(what.contains("\u{201c}Planning\u{201d}"), "{what}");
    unasked(&mut w, "calendar.edit", json!({"id": id, "start": "2026-10-17T09:00", "end": "2026-10-17T10:00"}));
    refused(&mut w, &rx);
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

/// The series "Planning" with the rule `rule`, from `start` for an hour by the clock in `zone`, in a
/// calendar shown by the clock in `here`, and what the question about saving it says.
fn series_said(here: &str, zone: &str, start: &str, rule: Value) -> (Window, Id, String, Receiver<Value>) {
    let mut w = in_zone(Zone::named(here).unwrap());
    let end = start.replacen(":30", ":45", 1);
    let made = json!({"title": "Planning", "start": start, "end": end, "startZone": zone, "recurrence": rule});
    let id = w.state_mut().execute("calendar.new", made).unwrap()["id"].as_u64().unwrap();
    opened(&mut w, json!({"event": id, "scope": "series"}));
    let (what, rx) = asked(&mut w, json!({"do": "save"}));
    (w, id, what, rx)
}

/// A series repeats by the days of its own zone, which are others than those here where the date
/// changes in between: the question says those days, and whose they are.
#[test]
fn a_rule_is_said_by_the_clock_it_goes_by() {
    // The calendar's zone, the series' own, its first start there and here, its rule, that rule in
    // words, and the next day it happens on there.
    let east = ("UTC", "Asia/Tokyo");
    let west = ("Asia/Tokyo", "America/New_York");
    for ((here, zone), start, first, freq, words, next) in [
        (east, "2026-10-31T00:30", "2026-10-30 15:30 to 15:45", "monthly", "every month on day 31", "2026-11-30"),
        (east, "2026-10-16T00:30", "2026-10-15 15:30 to 15:45", "weekly", "every week on Friday", "2026-10-23"),
        (east, "2027-01-01T00:30", "2026-12-31 15:30 to 15:45", "yearly", "every year on January 1", "2028-01-01"),
        (west, "2026-10-30T20:30", "2026-10-31 09:30 to 09:45", "monthly", "every month on day 30", "2026-11-30"),
        (west, "2026-10-16T20:30", "2026-10-17 09:30 to 09:45", "weekly", "every week on Friday", "2026-10-23"),
        (west, "2026-12-31T20:30", "2027-01-01 10:30 to 10:45", "yearly", "every year on December 31", "2027-12-31"),
    ] {
        let (mut w, id, what, rx) = series_said(here, zone, start, json!({"freq": freq}));
        let said = format!("\u{201c}Planning\u{201d} ({first}, repeats by the clock in {zone} {words}) in its window");
        assert!(what.contains(&said), "{said}: {what}");
        // Nothing has changed: the yes counts, and the series is what the question said.
        granted(&mut w, &rx);
        let saved = event(&w, id);
        let (here, zone) = (Zone::named(here).unwrap(), Zone::named(zone).unwrap());
        let days = saved.occurrences_in(saved.start.date.add_days(1), saved.start.date.add_days(400), &|instant| here.offset_at(instant));
        assert_eq!(here.wall_in(days[0].start, zone).date.iso(), next, "{what}");
    }
}

/// The zone of a series is said only when the calendar is shown by another clock.
#[test]
fn a_rule_by_the_calendars_own_clock_names_no_zone() {
    let (mut w, _, what, rx) = series_said("Europe/Berlin", "Europe/Berlin", "2026-10-16T00:30", json!({"freq": "weekly"}));
    assert!(what.contains("(2026-10-16 00:30 to 00:45, repeats every week on Friday) in its window"), "{what}");
    granted(&mut w, &rx);
}

/// A rule can end after a number of times and by a day, whichever comes first: the question says
/// both, and another day isn't what the yes was to.
#[test]
fn a_series_that_ends_by_a_number_and_by_a_day_says_both() {
    let mut w = testing::window("view.calendar");
    let rule = |until: &str| json!({"freq": "daily", "count": 10, "until": until});
    let id = planning(&mut w, json!({"recurrence": rule("2026-10-30")}));
    opened(&mut w, json!({"event": id, "scope": "series"}));
    let (what, rx) = asked(&mut w, json!({"do": "save"}));
    unasked(&mut w, "calendar.edit", json!({"id": id, "scope": "series", "recurrence": rule("2026-10-17")}));
    refused(&mut w, &rx);
    assert!(what.contains("repeats every day, at most 10 times, until Oct 30, 2026)"), "{what}");
    let (what, rx) = asked(&mut w, json!({"do": "save"}));
    assert!(what.contains("repeats every day, at most 10 times, until Oct 17, 2026)"), "{what}");
    granted(&mut w, &rx);
}

/// Two rules that read the same are two rules: a weekly one on its own day, and one that goes by
/// the day the series starts on.
#[test]
fn a_rule_that_changes_and_reads_the_same_isnt_the_one_named() {
    let mut w = testing::window("view.calendar");
    let id = planning(&mut w, json!({"recurrence": {"freq": "weekly"}}));
    opened(&mut w, json!({"event": id, "scope": "series"}));
    let (what, rx) = asked(&mut w, json!({"do": "save"}));
    unasked(&mut w, "calendar.edit", json!({"id": id, "scope": "series", "recurrence": {"freq": "weekly", "byDay": ["fri"]}}));
    assert_eq!(asked(&mut w, json!({"do": "save"})).0, what, "the two read the same");
    refused(&mut w, &rx);
}

/// What the question says of the appointment "Planning" that is there from `start` to `end` (UTC),
/// in the calendar of a computer in the zone `here` that is shown by the clock in `shown`; a yes
/// saves it at those times.
fn instants_said(here: &str, shown: &str, start: &str, end: &str) -> String {
    let mut w = in_zone(Zone::named(here).unwrap());
    unasked(&mut w, "view.timeZone", json!({"zone": shown}));
    let id = planning(&mut w, json!({"start": start, "end": end, "startZone": "UTC"}));
    let was = event(&w, id);
    opened(&mut w, json!({"event": id}));
    let (what, rx) = asked(&mut w, json!({"do": "save"}));
    granted(&mut w, &rx);
    let now = event(&w, id);
    assert_eq!((now.start, now.start_repeated, now.end, now.end_repeated), (was.start, was.start_repeated, was.end, was.end_repeated));
    what
}

/// On the night the clocks go back they show an hour twice: the question says which of the two a
/// time in it is, for the start and for the end, by the clock it goes by. A time they show once
/// reads as ever.
#[test]
fn a_time_the_clocks_show_twice_says_which_of_the_two_it_is() {
    let (york, tokyo) = ("America/New_York", "Asia/Tokyo");
    // The computer's zone, the calendar's, the start and the end in UTC, and what is said.
    for (here, shown, start, end, says) in [
        // Both in the first, both in the second, and from the first into the second.
        (york, york, "2026-11-01T05:30", "2026-11-01T05:45", "2026-11-01 01:30 (before the clocks go back) to 01:45 (before the clocks go back)"),
        (york, york, "2026-11-01T06:30", "2026-11-01T06:45", "2026-11-01 01:30 (after the clocks go back) to 01:45 (after the clocks go back)"),
        (york, york, "2026-11-01T05:30", "2026-11-01T06:30", "2026-11-01 01:30 (before the clocks go back) to 01:30 (after the clocks go back)"),
        // Only the start, only the end, and an end on the next day.
        (york, york, "2026-11-01T06:30", "2026-11-01T07:00", "2026-11-01 01:30 (after the clocks go back) to 02:00"),
        (york, york, "2026-11-01T04:30", "2026-11-01T05:30", "2026-11-01 00:30 to 01:30 (before the clocks go back)"),
        (york, york, "2026-11-01T03:00", "2026-11-01T06:00", "2026-10-31 23:00 to 2026-11-01 01:00 (after the clocks go back)"),
        // The hours around it, the same time a day later, and the night they go forward.
        (york, york, "2026-11-01T04:00", "2026-11-01T07:00", "2026-11-01 00:00 to 02:00"),
        (york, york, "2026-11-02T06:30", "2026-11-02T06:45", "2026-11-02 01:30 to 01:45"),
        (york, york, "2027-03-14T06:30", "2027-03-14T07:30", "2027-03-14 01:30 to 03:30"),
        // By the clock the calendar is shown by, whatever the computer's own does.
        (york, tokyo, "2026-11-01T06:30", "2026-11-01T06:45", "2026-11-01 15:30 to 15:45 by the clock in Asia/Tokyo"),
        (
            tokyo,
            york,
            "2026-11-01T05:30",
            "2026-11-01T06:30",
            "2026-11-01 01:30 (before the clocks go back) to 01:30 (after the clocks go back) by the clock in America/New_York",
        ),
    ] {
        let what = instants_said(here, shown, start, end);
        assert!(what.contains(&format!("\u{201c}Planning\u{201d} ({says}) in its window")), "{says}: {what}");
    }
}

/// A new appointment is at the first of the two, as the command reads a time. Whole days are by no
/// clock, also where midnight is what comes twice, as in the Azores.
#[test]
fn a_new_one_is_at_the_first_of_the_two_and_whole_days_are_at_neither() {
    for (more, says) in [
        (
            json!({"start": "2026-10-25T00:00", "end": "2026-10-25T00:30"}),
            "2026-10-25 00:00 (before the clocks go back) to 00:30 (before the clocks go back)",
        ),
        (json!({"start": "2026-10-25", "end": "2026-10-25", "allDay": true}), "all day on 2026-10-25"),
        (json!({"start": "2026-10-23", "end": "2026-10-24", "allDay": true}), "all day from 2026-10-23 to 2026-10-24"),
    ] {
        let mut w = in_zone(Zone::named("Atlantic/Azores").unwrap());
        let mut params = more.clone();
        (params["new"], params["title"]) = (json!("appointment"), json!("Planning"));
        opened(&mut w, params);
        let (what, rx) = asked(&mut w, json!({"do": "save"}));
        assert!(what.contains(&format!("\u{201c}Planning\u{201d} ({says}) in its window")), "{says}: {what}");
        granted(&mut w, &rx);
        assert_eq!(starts(&w, "Planning").len(), 1);
    }
}

/// Whole days stay the same days when the calendar is shown by another clock while the question is
/// up, or right after the yes. So the yes to a single whole-day appointment saves it, also where
/// midnight comes twice by one of the two clocks (the Azores on 2026-10-25), at the start of the
/// first day or the end of the last.
#[test]
fn whole_days_are_the_ones_named_by_whichever_clock_they_are_shown() {
    let (azores, utc) = ("Atlantic/Azores", "UTC");
    let mut lost = Vec::new();
    for (was, now) in [(azores, utc), (utc, azores)] {
        for (first, last) in [("2026-10-25", "2026-10-25"), ("2026-10-23", "2026-10-24"), ("2026-10-16", "2026-10-16")] {
            for (new, after_the_yes) in [(false, false), (false, true), (true, false), (true, true)] {
                let mut w = in_zone(Zone::named(was).unwrap());
                let mut params = json!({"title": "Planning", "start": first, "end": last, "allDay": true});
                if new {
                    params["new"] = json!("appointment");
                } else {
                    params = json!({"event": planning(&mut w, params)});
                }
                opened(&mut w, params);
                w.run_steps(4);
                testing::text(&mut w, " A");
                let (what, rx) = asked(&mut w, json!({"do": "save"}));
                if after_the_yes {
                    answer(w.state_mut(), true);
                }
                unasked(&mut w, "view.timeZone", json!({"zone": now}));
                if !after_the_yes {
                    assert_eq!(asked(&mut w, json!({"do": "save"})).0, what, "the question reads the same");
                    answer(w.state_mut(), true);
                }
                let said = rx.try_recv().unwrap();
                w.run_steps(4);
                if said["ok"] != true || starts(&w, "Planning A") != [format!("{first}T00:00:00")] {
                    lost.push(format!("{first} to {last}, {was} to {now}, new: {new}, after the yes: {after_the_yes}: {}", said["error"]));
                }
            }
        }
    }
    assert!(lost.is_empty(), "{} of 24 not saved on the yes:\n{}", lost.len(), lost.join("\n"));
}

/// A series is said by its first day and one of it by its own, so by the clocks of that day; by
/// another zone's clock that one can be in the second of the two.
#[test]
fn one_of_a_series_in_the_hour_that_comes_twice_says_which_it_is() {
    let one = |day: &str| json!({"scope": "occurrence", "occurrence": day});
    let series = json!({"scope": "series"});
    // The first day and the zone of a daily series, what is opened, and what is said of it.
    for (start, zone, which, says) in [
        ("2026-10-30T01:30", None, &series, "2026-10-30 01:30 to 01:45, repeats every day"),
        ("2026-10-30T01:30", None, &one("2026-11-01"), "2026-11-01 01:30 (before the clocks go back) to 01:45 (before the clocks go back)"),
        ("2026-10-30T01:30", None, &one("2026-11-02"), "2026-11-02 01:30 to 01:45"),
        ("2026-10-30T06:30", Some("UTC"), &one("2026-11-02"), "2026-11-02 01:30 to 01:45"),
        ("2026-10-30T06:30", Some("UTC"), &one("2026-11-01"), "2026-11-01 01:30 (after the clocks go back) to 01:45 (after the clocks go back)"),
        (
            "2026-11-01T06:30",
            Some("UTC"),
            &series,
            "2026-11-01 01:30 (after the clocks go back) to 01:45 (after the clocks go back), repeats by the clock in UTC every day",
        ),
    ] {
        let mut w = in_zone(Zone::named("America/New_York").unwrap());
        let made = json!({"start": start, "end": start.replacen(":30", ":45", 1), "startZone": zone, "recurrence": {"freq": "daily"}});
        let id = planning(&mut w, made);
        let mut params = which.clone();
        params["event"] = json!(id);
        opened(&mut w, params);
        let what = asked(&mut w, json!({"do": "save"})).0;
        assert!(what.contains(&format!("\u{201c}Planning\u{201d} ({says}) in its window")), "{says}: {what}");
    }
}

/// On the night the clocks go back they show 01:30 twice. An appointment at the second one that an
/// agent puts at the first is an hour earlier, and not the one the question named.
#[test]
fn the_other_of_two_times_that_read_the_same_isnt_the_one_named() {
    for after_the_yes in [false, true] {
        let mut w = in_zone(Zone::named("America/New_York").unwrap());
        let made = json!({"title": "Planning", "start": "2026-11-01T06:30", "end": "2026-11-01T06:45", "startZone": "UTC"});
        let id = unasked(&mut w, "calendar.new", made)["id"].as_u64().unwrap();
        assert!(event(&w, id).start_repeated, "or this tries nothing");
        opened(&mut w, json!({"event": id}));
        let (what, rx) = asked(&mut w, json!({"do": "save"}));
        assert!(what.contains("(2026-11-01 01:30 (after the clocks go back) to 01:45 (after the clocks go back))"), "{what}");
        if after_the_yes {
            answer(w.state_mut(), true);
            assert_eq!(rx.try_recv().unwrap()["ok"], true);
        }
        unasked(&mut w, "calendar.move", json!({"id": id, "start": "2026-11-01T01:30"}));
        assert_eq!((event(&w, id).start.iso().as_str(), event(&w, id).start_repeated), ("2026-11-01T01:30:00", false));
        if after_the_yes {
            w.run_steps(4);
            told_it_changed(&w);
        } else {
            refused(&mut w, &rx);
        }
    }
}

/// The owner was told that nothing was done, since what the agent asked about has changed.
fn told_it_changed(w: &Window) {
    let told = w.state().status_msg.as_ref().map(|(text, _)| text.as_str());
    assert_eq!(told, Some("Nothing was done: what the agent asked about changed after you were asked."));
}

/// The question doesn't say all that is saved. A yes doesn't cover the rest either once it has
/// changed.
#[test]
fn what_the_question_doesnt_say_is_held_to_the_yes_too() {
    for change in [
        json!({"location": "Room 2"}),
        json!({"description": "Bring the keys"}),
        json!({"reminder": 60}),
        json!({"showAs": "free"}),
        json!({"private": true}),
        json!({"categories": ["Red"]}),
    ] {
        let mut w = testing::window("view.calendar");
        let id = planning(&mut w, json!({"location": "Room 1", "description": "Bring the plans"}));
        opened(&mut w, json!({"event": id}));
        let (what, rx) = asked(&mut w, json!({"do": "save"}));
        // (By the owner's script: an agent would be asked about some of these.)
        let mut params = change.clone();
        params["id"] = json!(id);
        w.state_mut().execute("calendar.edit", params.clone()).unwrap();
        let (again, second) = asked(&mut w, json!({"do": "save"}));
        assert_eq!(again, what, "{change}: the question says nothing of it");
        refused(&mut w, &rx);
        // The yes to what it is now is one, until it changes again before the window saves.
        answer(w.state_mut(), true);
        assert_eq!(second.try_recv().unwrap()["ok"], true, "{change}");
        w.state_mut().status_msg = None;
        w.state_mut().execute("edit.undo", json!({})).unwrap();
        w.run_steps(4);
        told_it_changed(&w);
    }
}

/// The place and the text of an appointment are compared, and told to nobody: not in the question,
/// nor in what is kept with it, what `ui.inspect` says or an agent is answered.
#[test]
fn the_text_of_the_appointment_isnt_said_to_an_agent() {
    let mut w = testing::window("view.calendar");
    let id = planning(&mut w, json!({"location": "Harbour Street", "description": "The safe opens at nine"}));
    opened(&mut w, json!({"event": id}));
    let (what, rx) = asked(&mut w, json!({"do": "save"}));
    let asking = w.state().asking.back().unwrap().params.to_string();
    let ctx = w.ctx.clone();
    let inspected = crate::control::inspect(w.state_mut(), &ctx).to_string();
    unasked(&mut w, "calendar.edit", json!({"id": id, "location": "Quay Street"}));
    answer(w.state_mut(), true);
    let refused = rx.try_recv().unwrap().to_string();
    assert!(refused.contains("changed since the owner was asked"), "{refused}");
    let status = w.state().status_msg.clone().unwrap().0;
    for text in [what, asking, inspected, refused, status] {
        assert!(!text.contains("Street") && !text.contains("safe opens"), "{text}");
    }
}

/// What a server's download brings along with an appointment (its marks, who has answered, a link
/// to join it by) is nothing the owner was asked about, and doesn't stop the save, also when the
/// owner invites one more.
#[test]
fn what_a_server_notes_of_an_appointment_doesnt_stop_the_save() {
    for invites in [false, true] {
        let mut w = testing::window("view.calendar");
        let id = planning(&mut w, json!({"attendees": "maya@lumen.example"}));
        // (Teams meetings are a server's to make.)
        w.state_mut().session.mailbox.event_mut(id).unwrap().online = Some(mailcraft_model::OnlineMeeting::default());
        opened(&mut w, json!({"event": id}));
        w.run_steps(4);
        testing::text(&mut w, " A");
        if invites {
            testing::key(&mut w, egui::Key::Tab);
            testing::text(&mut w, "; Bo <bo@example.org>");
        }
        let (_, rx) = asked(&mut w, json!({"do": "send"}));
        for round in ["1", "2"] {
            let e = w.state_mut().session.mailbox.event_mut(id).unwrap();
            e.origin.change_key = format!("key-{round}");
            e.organizer = Some(mailcraft_model::Address::new(format!("Ada {round}"), "ada@example.org"));
            e.attendees[0].response = if round == "1" { mailcraft_model::Response::Tentative } else { mailcraft_model::Response::Accepted };
            e.attendees[0].address.name = format!("Maya {round}");
            e.online = Some(mailcraft_model::OnlineMeeting { join_url: format!("https://teams.example.org/{round}"), ..Default::default() });
            e.proposals.push(mailcraft_model::Proposal::default());
            e.has_attachments = round == "2";
            if round == "1" {
                answer(w.state_mut(), true);
                assert_eq!(rx.try_recv().unwrap()["ok"], true);
            }
        }
        w.run_steps(4);
        let saved = event(&w, id);
        assert_eq!((saved.title.as_str(), saved.attendees.len()), ("Planning A", if invites { 2 } else { 1 }));
        assert_eq!(saved.attendees[0].response, mailcraft_model::Response::Accepted, "and the answer that came is kept");
    }
}

/// The yes to an appointment that stays as it is does what it was asked for, whatever kind it is.
#[test]
fn an_unchanged_item_is_saved_on_the_yes() {
    let night = json!({"start": "2026-11-01T06:30", "end": "2026-11-01T06:45", "startZone": "UTC"});
    for (more, how, action) in [
        (json!({}), json!({}), "save"),
        (json!({"allDay": true, "start": "2026-10-16", "end": "2026-10-17"}), json!({}), "saveAndClose"),
        (json!({"recurrence": {"freq": "daily", "count": 10, "until": "2026-10-30"}}), json!({"scope": "series"}), "save"),
        (json!({"recurrence": {"freq": "monthly"}, "startZone": "Asia/Tokyo"}), json!({"scope": "series"}), "save"),
        (json!({"recurrence": {"freq": "weekly"}, "startZone": "Europe/Berlin"}), json!({"scope": "occurrence", "occurrence": "2026-11-06"}), "save"),
        (night, json!({}), "save"),
        (
            json!({"attendees": "maya@lumen.example", "optional": "bo@example.org", "location": "Room 1", "description": "One\nTwo\n"}),
            json!({}),
            "send",
        ),
    ] {
        let mut w = in_zone(Zone::named("America/New_York").unwrap());
        let id = planning(&mut w, more.clone());
        let was = event(&w, id);
        let mut params = how.clone();
        params["event"] = json!(id);
        opened(&mut w, params);
        w.run_steps(4);
        testing::text(&mut w, " A");
        let (_, rx) = asked(&mut w, json!({"do": action}));
        granted(&mut w, &rx);
        assert_eq!(starts(&w, "Planning A").len(), 1, "{more} is saved");
        if how["scope"] != "occurrence" {
            let now = event(&w, id);
            assert_eq!((now.start, now.start_repeated, now.recurrence), (was.start, was.start_repeated, was.recurrence), "{more}");
        }
    }
    // A new one, and a new meeting that is sent.
    for (new, action) in [("appointment", "save"), ("meeting", "send")] {
        let mut w = testing::window("view.calendar");
        let people = if new == "meeting" { "maya@lumen.example" } else { "" };
        opened(
            &mut w,
            json!({"new": new, "title": "Planning", "start": "2026-10-16T09:00", "end": "2026-10-16T10:00", "attendees": people, "location": "Room 1"}),
        );
        w.run_steps(4);
        let (_, rx) = asked(&mut w, json!({"do": action}));
        granted(&mut w, &rx);
        assert_eq!(starts(&w, "Planning"), ["2026-10-16T09:00:00"], "{new}");
    }
}

/// The keyboard goes to the field `key` of the form in the window `window`.
fn into(w: &mut Window, window: Id, key: &'static str) {
    use crate::forms::kit::{Host, field_id, hosted};
    let id = hosted(Host { id: window, fill: false }, || field_id(key));
    w.ctx.memory_mut(|m| m.request_focus(id));
    w.run_steps(2);
}

/// `text` typed over what is in a field, as events of one frame.
fn typed(text: &str) -> Vec<egui::Event> {
    let all = egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND };
    vec![all, egui::Event::Text(text.to_string())]
}

/// A click at `pos`, as events of one frame. The pointer is there already.
fn clicked(w: &mut Window, pos: egui::Pos2) -> Vec<egui::Event> {
    w.input_mut().events.push(egui::Event::PointerMoved(pos));
    w.run_steps(45);
    [true, false]
        .map(|pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE })
        .to_vec()
}

/// Where the button `key` of the window's bar is.
fn bar(w: &Window, window: Id, key: &str) -> egui::Pos2 {
    w.state().hit.rect("windowBar", crate::forms::kit::bar::hit_id(window, key)).unwrap().center()
}

/// The window saves in the frame it is next drawn, which takes in what was typed and clicked by
/// then. What the owner does to the appointment in that very frame isn't what the yes was to.
#[test]
fn what_the_owner_changes_in_the_frame_that_saves_isnt_saved_on_the_yes() {
    let fields = ["title", "required", "optional", "start_date", "start_time", "end_date", "end_time", "location", "description"];
    let clicks = ["All day", "private", "importanceHigh", "invite", "recurrence"];
    let (mut saved, mut untold) = (Vec::new(), Vec::new());
    for what in fields.into_iter().chain(clicks) {
        let mut w = testing::window("view.calendar");
        let id = planning(&mut w, json!({"attendees": "maya@lumen.example", "location": "Room 1", "description": "Bring the plans"}));
        let window = opened(&mut w, json!({"event": id}));
        w.run_steps(4);
        let input = match what {
            "All day" => {
                let pos = w.query_all_by_label_contains("All day").last().unwrap().rect().center();
                clicked(&mut w, pos)
            }
            key if clicks.contains(&key) => {
                let pos = bar(&w, window, key);
                clicked(&mut w, pos)
            }
            key => {
                into(&mut w, window, key);
                typed(match key {
                    "required" | "optional" => "bo@example.org",
                    "start_date" | "end_date" => "2026-10-19",
                    "start_time" | "end_time" => "14:00",
                    _ => "Something else",
                })
            }
        };
        let before = w.state().session.mailbox.clone();
        let (_, rx) = asked(&mut w, json!({"do": "save"}));
        answer(w.state_mut(), true);
        assert_eq!(rx.try_recv().unwrap()["ok"], true, "{what}");
        assert!(crate::windows::told(w.state(), window), "or this tries nothing");
        w.input_mut().events.extend(input);
        w.run_steps(4);
        assert!(!crate::windows::told(w.state(), window));
        if w.state().session.mailbox != before {
            saved.push(what);
            continue;
        }
        if w.state().status_msg.is_none() {
            untold.push(what);
            continue;
        }
        told_it_changed(&w);
        // (Opening the recurrence dialog changes nothing yet.)
        assert_eq!(w.state().windows.unsaved(), usize::from(what != "recurrence"), "{what}: the window keeps it");
    }
    assert!(saved.is_empty() && untold.is_empty(), "saved on the yes to something else: {saved:?}; not saved, and nobody told: {untold:?}");
}

/// Nor is another name for somebody who is invited, which goes out with the invitation: the
/// question says only their addresses, and the yes was to the names in the window then.
#[test]
fn a_name_the_owner_gives_somebody_in_that_frame_isnt_saved_on_the_yes() {
    for new in [true, false] {
        let mut w = testing::window("view.calendar");
        let window = if new {
            let meeting = json!({"new": "meeting", "title": "Planning", "start": "2026-10-16T09:00", "end": "2026-10-16T10:00"});
            opened(&mut w, meeting)
        } else {
            let id = planning(&mut w, json!({"attendees": "maya@lumen.example"}));
            opened(&mut w, json!({"event": id}))
        };
        w.run_steps(4);
        into(&mut w, window, "required");
        w.input_mut().events.extend(typed("Maya <maya@lumen.example>"));
        w.run_steps(4);
        let before = w.state().session.mailbox.clone();
        let (what, rx) = asked(&mut w, json!({"do": "send"}));
        assert!(what.contains("1 person (maya@lumen.example)"), "{what}");
        answer(w.state_mut(), true);
        assert_eq!(rx.try_recv().unwrap()["ok"], true);
        w.input_mut().events.extend(typed("The Boss <maya@lumen.example>"));
        w.run_steps(4);
        assert!(w.state().session.mailbox == before, "nothing is saved, new: {new}");
        told_it_changed(&w);
        // Asked again, the yes is to that name.
        let (_, rx) = asked(&mut w, json!({"do": "send"}));
        granted(&mut w, &rx);
        let named = w.state().session.mailbox.events.values().filter(|e| e.title == "Planning").map(|e| e.attendees[0].address.name.clone());
        assert_eq!(named.collect::<Vec<_>>(), ["The Boss"], "new: {new}");
    }
}

/// A save of the owner's own in that frame, with the button, its key or Enter, is of what there is
/// then, as ever: only the agent's isn't done, and nobody is told that nothing was.
#[test]
fn the_owners_own_save_in_that_frame_is_done() {
    let pressed = |key, modifiers| vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }];
    for with in ["the button", "its key", "Enter"] {
        let mut w = testing::window("view.calendar");
        let id = planning(&mut w, json!({}));
        let window = opened(&mut w, json!({"event": id}));
        w.run_steps(4);
        testing::text(&mut w, " A");
        let input = match with {
            "the button" => {
                let pos = bar(&w, window, "save");
                clicked(&mut w, pos)
            }
            "its key" => pressed(egui::Key::S, egui::Modifiers::COMMAND),
            _ => pressed(egui::Key::Enter, egui::Modifiers::NONE),
        };
        let (_, rx) = asked(&mut w, json!({"do": "save"}));
        answer(w.state_mut(), true);
        assert_eq!(rx.try_recv().unwrap()["ok"], true);
        unasked(&mut w, "calendar.edit", json!({"id": id, "location": "Room 2"}));
        w.input_mut().events.extend(input);
        w.run_steps(4);
        let now = event(&w, id);
        assert_eq!((now.title.as_str(), now.location.as_str()), ("Planning A", "Room 2"), "with {with}");
        let told = w.state().status_msg.as_ref().map(|(text, _)| text.as_str()).unwrap_or_default();
        assert!(!told.contains("Nothing was done"), "with {with}: {told}");
    }
}

/// A time that is only written another way as its field is left is no change.
#[test]
fn a_field_that_is_tidied_in_the_frame_that_saves_is_saved() {
    let mut w = testing::window("view.calendar");
    let id = planning(&mut w, json!({}));
    let window = opened(&mut w, json!({"event": id}));
    w.run_steps(4);
    into(&mut w, window, "end_time");
    w.input_mut().events.extend(typed("14"));
    w.run_steps(2);
    let (what, rx) = asked(&mut w, json!({"do": "save"}));
    assert!(what.contains("(2026-10-16 09:00 to 14:00)"), "{what}");
    answer(w.state_mut(), true);
    assert_eq!(rx.try_recv().unwrap()["ok"], true);
    testing::key(&mut w, egui::Key::Tab);
    w.run_steps(4);
    assert_eq!(event(&w, id).end.iso(), "2026-10-16T14:00:00");
}

/// What `ui.eventWindow` without `do` answers an agent of the window `window`.
fn looked(w: &mut Window, window: Id) -> Value {
    allowed(w, "ui.eventWindow", json!({"window": window}), Vec::new()).0.unwrap()
}

/// An agent is answered before the window saves or sends, at the yes or, allowed to send in
/// advance, at once. The answer says that it is still to be done (`pending`), as the window's state
/// does until the window is drawn. What came of it can then be seen, also when nothing did: one
/// without a title isn't saved.
#[test]
fn an_agent_is_told_that_the_window_has_still_to_do_it_and_can_see_what_came_of_it() {
    for action in ["save", "saveAndClose", "send"] {
        for (title, in_advance) in [("Planning", false), ("Planning", true), ("", false), ("", true)] {
            let case = format!("{action} \u{201c}{title}\u{201d}, allowed in advance: {in_advance}");
            let mut w = testing::window("view.calendar");
            let window = opened(&mut w, json!({"new": "appointment", "title": title, "start": "2026-10-16T09:00", "end": "2026-10-16T10:00"}));
            let params = json!({"window": window, "do": action});
            let told = if in_advance {
                allowed(&mut w, "ui.eventWindow", params, vec![Class::Send]).0.unwrap()
            } else {
                let (_, rx) = asked(&mut w, params);
                answer(w.state_mut(), true);
                rx.try_recv().unwrap()
            };
            assert_eq!((&told["ok"], &told["result"]["pending"]), (&json!(true), &json!(action)), "{case}: {told}");
            let before = looked(&mut w, window);
            assert_eq!((&before["result"]["pending"], &before["result"]["event"]), (&json!(action), &Value::Null), "{case}: {before}");
            let count = w.state().session.mailbox.events.len();
            w.run_steps(4);
            let after = looked(&mut w, window);
            let day = unasked(&mut w, "calendar.list", json!({"from": "2026-10-16", "to": "2026-10-16"})).to_string();
            let made = w.state().session.mailbox.events.len() - count;
            if title.is_empty() {
                assert_eq!((&after["ok"], &after["result"]["event"], made), (&json!(true), &Value::Null, 0), "{case}: {after}");
            } else {
                assert!(made == 1 && day.contains("\"Planning\""), "{case}: {day}");
                assert_eq!((after["ok"] == true, after["result"]["event"].is_u64()), (action == "save", action == "save"), "{case}: {after}");
            }
            assert_eq!(after["result"]["pending"], Value::Null, "{case}: {after}");
        }
    }
}

/// The same when something changes between the yes and the save: the agent, answered by then, finds
/// what the owner is told in the status bar's line.
#[test]
fn an_agent_can_see_that_a_change_after_the_yes_stopped_the_save() {
    let mut w = testing::window("view.calendar");
    let id = planning(&mut w, json!({}));
    let window = opened(&mut w, json!({"event": id}));
    w.run_steps(4);
    testing::text(&mut w, " A");
    let (_, rx) = asked(&mut w, json!({"window": window, "do": "saveAndClose"}));
    answer(w.state_mut(), true);
    assert_eq!(rx.try_recv().unwrap()["result"]["pending"], "saveAndClose");
    unasked(&mut w, "calendar.edit", json!({"id": id, "location": "Room 2"}));
    w.run_steps(4);
    let after = looked(&mut w, window)["result"].clone();
    assert_eq!((&after["pending"], &after["dirty"]), (&Value::Null, &json!(true)), "still open, and not saved: {after}");
    let ctx = w.ctx.clone();
    let status = crate::control::inspect(w.state_mut(), &ctx)["status"].clone();
    assert_eq!(status, "Nothing was done: what the agent asked about changed after you were asked.");
    assert_eq!(starts(&w, "Planning A").len(), 0);
}
