// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A calendar saved from MailCraft and imported again, and a file imported twice: nothing doubles,
//! nothing of what is here is lost, and what only has the same number stays (#3658).

use std::collections::BTreeMap;
use std::sync::Arc;

use mailcraft_model::{Event, FlagStatus, Id, Origin, Task};
use mailcraft_time::{Date, DateTime, Timestamp};
use serde_json::{Value, json};

use crate::Session;

fn now() -> Timestamp {
    DateTime::new(Date::new(2026, 10, 14).unwrap(), 16, 0, 0).unwrap().to_timestamp(0)
}

fn empty() -> Session {
    Session::at(mailcraft_model::Mailbox::with_local_account("", ""), now(), 0)
}

fn new(s: &mut Session, command: &str, params: Value) -> Id {
    s.run(command, &params).unwrap()["id"].as_u64().unwrap()
}

/// The calendar and the to-dos saved to a file.
fn saved(s: &mut Session) -> Value {
    s.run("file.exportCalendar", &json!({})).unwrap()["data"].clone()
}

/// `data` imported; how many events and to-dos replaced one that was here.
fn import(s: &mut Session, data: &Value) -> (u64, u64) {
    let said = s.run("file.import", &json!({"name": "calendar.ics", "data": data})).unwrap();
    (said["updated"].as_u64().unwrap(), said["updatedTasks"].as_u64().unwrap())
}

fn import_text(s: &mut Session, components: &str) -> (u64, u64) {
    let text = format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{}END:VCALENDAR\r\n", components.replace('\n', "\r\n"));
    let said = crate::io::import(s, "calendar.ics", text.as_bytes(), None).unwrap();
    (said["updated"].as_u64().unwrap(), said["updatedTasks"].as_u64().unwrap())
}

fn all(s: &Session) -> (BTreeMap<Id, Arc<Event>>, BTreeMap<Id, Arc<Task>>) {
    let events = s.mailbox.events.iter().map(|(id, e)| (*id, e.clone())).collect();
    (events, s.mailbox.tasks.iter().map(|(id, t)| (*id, t.clone())).collect())
}

fn titles(s: &Session) -> (Vec<&str>, Vec<&str>) {
    let mut titles: (Vec<_>, Vec<_>) =
        (s.mailbox.events.values().map(|e| e.title.as_str()).collect(), s.mailbox.tasks.values().map(|t| t.title.as_str()).collect());
    titles.0.sort_unstable();
    titles.1.sort_unstable();
    titles
}

/// The owner's own appointment and to-do, saved to a file and imported again, are the ones already
/// here.
#[test]
fn a_calendar_saved_here_and_imported_again_doubles_nothing() {
    let mut s = empty();
    s.run("calendar.new", &json!({"title": "Dentist", "start": "2026-10-20T09:00", "end": "2026-10-20T10:00"})).unwrap();
    s.run("tasks.new", &json!({"title": "Call the venue"})).unwrap();
    let file = saved(&mut s);
    for _ in 0..2 {
        assert_eq!(import(&mut s, &file), (1, 1));
        assert_eq!(titles(&s), (vec!["Dentist"], vec!["Call the venue"]));
    }
    // One that was deleted since comes back.
    let id = *s.mailbox.events.keys().next().unwrap();
    s.run("calendar.delete", &json!({"id": id})).unwrap();
    assert_eq!(import(&mut s, &file), (0, 1));
    assert_eq!(titles(&s), (vec!["Dentist"], vec!["Call the venue"]));
}

/// All that an appointment or a to-do can have is as it was, what no file says too.
#[test]
fn nothing_of_what_is_here_changes_when_it_is_imported_as_it_was_saved() {
    let mut s = Session::at(crate::sample::mailbox(now(), 0), now(), 0);
    // Without the names the sample gives its events, as those made here have none.
    let ids: Vec<Id> = s.mailbox.events.keys().copied().collect();
    for id in ids {
        s.mailbox.event_mut(id).unwrap().uid.clear();
    }
    let long = format!("{}end", "Agenda, item; \\ \n".repeat(8_000));
    for params in [
        json!({"title": "Zahnarzt, 2. Termin; früh", "start": "2026-10-20T09:00", "end": "2026-10-20T10:00", "description": long, "private": true}),
        json!({"title": "Trip", "start": "2026-11-02", "end": "2026-11-05", "allDay": true, "categories": ["Travel", "Not one here"]}),
        json!({"title": "From a Tuesday, on Mondays", "start": "2026-10-20T09:00", "recurrence": {"freq": "weekly", "byDay": ["mon"], "count": 5}}),
        json!({"title": "Last day of the month", "start": "2027-01-31T09:00", "recurrence": {"freq": "monthly", "until": "2027-12-31"}, "reminder": 30}),
        json!({"title": "Call abroad", "start": "2026-10-21T09:00", "startZone": "America/Chicago", "recurrence": {"freq": "daily"}}),
        json!({"title": "(none)", "start": "2026-10-22T09:00", "importance": "high", "showAs": "free"}),
        json!({"title": "Review", "start": "2026-10-23T09:00", "attendees": "bo@example.org", "optional": "cy@example.org", "allowProposals": false}),
    ] {
        let id = new(&mut s, "calendar.new", params);
        // (What the .pst import and a server's word leave with one.)
        let event = s.mailbox.event_mut(id).unwrap();
        (event.imported, event.has_attachments) = (format!("key-{id}"), true);
        if event.title == "(none)" {
            event.title.clear();
        }
    }
    let series = new(&mut s, "calendar.new", json!({"title": "Daily", "start": "2026-10-20T16:10", "recurrence": {"freq": "daily"}}));
    s.run("calendar.edit", &json!({"id": series, "scope": "occurrence", "occurrence": "2026-10-23", "start": "2026-10-20T17:00"})).unwrap();
    s.run("calendar.delete", &json!({"id": series, "scope": "occurrence", "occurrence": "2026-10-24"})).unwrap();
    let inbox = s.mailbox.messages.values().find(|m| !m.draft).unwrap().id;
    s.run("tasks.fromMessage", &json!({"id": inbox})).unwrap();
    let rent = json!({"title": "Rent", "due": "2026-10-31", "recurrence": {"freq": "monthly"}, "reminder": "2026-10-31T09:00", "notes": "a\nb; c"});
    let rent = new(&mut s, "tasks.new", rent);
    s.run("tasks.complete", &json!({"id": rent})).unwrap();
    let kept = new(&mut s, "tasks.new", json!({"title": "Keep here", "start": "2026-10-15", "importance": "low", "categories": ["Travel"]}));
    let task = s.mailbox.task_mut(kept).unwrap();
    (task.kept_here, task.local_only, task.imported) = (true, true, "key".into());

    let before = all(&s);
    let file = saved(&mut s);
    assert_eq!(import(&mut s, &file), (before.0.len() as u64, before.1.len() as u64));
    let after = all(&s);
    assert_eq!((after.0.len(), after.1.len()), (before.0.len(), before.1.len()));
    for (id, event) in &before.0 {
        assert_eq!(after.0.get(id), Some(event));
    }
    for (id, task) in &before.1 {
        assert_eq!(after.1.get(id), Some(task));
    }
}

/// What was changed in the file, or here since it was saved, but for the title and the time, is as
/// the file has it, as with an event that has a `UID`.
#[test]
fn the_files_copy_replaces_the_one_here() {
    let mut s = empty();
    let event =
        new(&mut s, "calendar.new", json!({"title": "Dentist", "start": "2026-10-20T09:00", "end": "2026-10-20T10:00", "location": "Main St"}));
    let task = new(&mut s, "tasks.new", json!({"title": "Call", "due": "2026-10-20", "notes": "before"}));
    let file = saved(&mut s);
    s.run("calendar.edit", &json!({"id": event, "location": "", "end": "2026-10-20T11:00"})).unwrap();
    s.run("tasks.edit", &json!({"id": task, "notes": "after"})).unwrap();
    assert_eq!(import(&mut s, &file), (1, 1));
    let (have, task) = (s.mailbox.event(event).unwrap(), s.mailbox.task(task).unwrap());
    assert_eq!((have.location.as_str(), have.end.hour, have.uid.as_str()), ("Main St", 10, ""));
    assert_eq!((task.notes.as_str(), task.uid.as_str()), ("before", ""));
}

/// Another mailbox has another appointment and to-do with the same numbers: they come in beside
/// those here, and the second time they are the ones that came in.
#[test]
fn the_same_number_in_another_mailbox_is_something_else() {
    let (mut s, mut other) = (empty(), empty());
    let made = |s: &mut Session, title: &str, start: &str, due: &str| {
        (new(s, "calendar.new", json!({"title": title, "start": start})), new(s, "tasks.new", json!({"title": title, "due": due})))
    };
    let here = made(&mut s, "Dentist", "2026-10-20T09:00", "2026-10-20");
    assert_eq!(made(&mut other, "Lunch", "2026-10-20T09:00", "2026-10-20"), here);
    let file = saved(&mut other);
    assert_eq!(import(&mut s, &file), (0, 0));
    assert_eq!(import(&mut s, &file), (1, 1));
    assert_eq!(titles(&s), (vec!["Dentist", "Lunch"], vec!["Dentist", "Lunch"]));
    // The same title at another time is something else too.
    let mut third = empty();
    assert_eq!(made(&mut third, "Dentist", "2026-10-27T09:00", "2026-10-27"), here);
    let file = saved(&mut third);
    let mut s = empty();
    made(&mut s, "Dentist", "2026-10-20T09:00", "2026-10-20");
    assert_eq!(import(&mut s, &file), (0, 0));
    assert_eq!(titles(&s), (vec!["Dentist", "Dentist"], vec!["Dentist", "Dentist"]));
}

/// A file with one that came from another mailbox, under the number that one here has: each is the
/// one it was.
#[test]
fn two_with_one_number_are_told_apart() {
    let (mut s, mut other) = (empty(), empty());
    let here = new(&mut s, "calendar.new", json!({"title": "Dentist", "start": "2026-10-20T09:00"}));
    assert_eq!(new(&mut other, "calendar.new", json!({"title": "Lunch", "start": "2026-10-21T12:00"})), here);
    let file = saved(&mut other);
    import(&mut s, &file);
    let before = all(&s);
    let file = saved(&mut s);
    assert_eq!(import(&mut s, &file), (2, 0));
    assert_eq!(all(&s), before);
}

/// The appointment and its copy, which an import before this left beside it, are two in the file and
/// two here: what was changed of the one since isn't undone by the other.
#[test]
fn a_copy_from_before_stays_the_copy() {
    let mut s = empty();
    let id = new(&mut s, "calendar.new", json!({"title": "Dentist", "start": "2026-10-20T09:00", "location": "Main St"}));
    let mut copy = s.mailbox.event(id).cloned().unwrap();
    copy.uid = format!("mailcraft-{id}@mailcraft.local");
    let copy = s.mailbox.add_event(copy).unwrap();
    s.run("calendar.edit", &json!({"id": id, "location": "New St"})).unwrap();
    let before = all(&s);
    let file = saved(&mut s);
    assert_eq!(import(&mut s, &file), (2, 0));
    assert_eq!(all(&s), before);
    assert_eq!([id, copy].map(|id| s.mailbox.event(id).unwrap().location.as_str()), ["New St", "Main St"]);
}

/// An appointment and a to-do made here, and one of each that came in under their number, with the same
/// title at the same time: the numbers of (those that came, those made here).
fn two_of_one_number(s: &mut Session, came_first: bool) -> [(Id, Id); 2] {
    let mut event = |place: &str| new(s, "calendar.new", json!({"title": "Dentist", "start": "2026-10-20T09:00", "location": place}));
    let events = if came_first { (event("Main St"), event("New St")) } else { (event("New St"), event("Main St")) };
    let mut task = |notes: &str| new(s, "tasks.new", json!({"title": "Call", "due": "2026-10-20", "notes": notes}));
    let tasks = if came_first { (task("Ask for Lee"), task("Ask for Sam")) } else { (task("Ask for Sam"), task("Ask for Lee")) };
    let [events, tasks] = [events, tasks].map(|(first, second)| if came_first { (first, second) } else { (second, first) });
    s.mailbox.event_mut(events.0).unwrap().uid = format!("mailcraft-{}@mailcraft.local", events.1);
    s.mailbox.task_mut(tasks.0).unwrap().uid = format!("mailcraft-task-{}@mailcraft.local", tasks.1);
    [events, tasks]
}

fn what_they_say(s: &Session) -> (Vec<(Id, &str)>, Vec<(Id, &str)>) {
    (s.mailbox.events.values().map(|e| (e.id, e.location.as_str())).collect(), s.mailbox.tasks.values().map(|t| (t.id, t.notes.as_str())).collect())
}

/// Whichever of the two the file has first, each gets what the file says of it, and not what it says
/// of the other: one that the file has just as it is here is known by that.
#[test]
fn two_under_one_number_dont_take_each_others_place() {
    for came_first in [true, false] {
        let mut s = empty();
        let [(came, made), (came_task, made_task)] = two_of_one_number(&mut s, came_first);
        let (before, file) = (all(&s), saved(&mut s));
        assert_eq!(import(&mut s, &file), (2, 2));
        assert_eq!(all(&s), before, "{came_first}");
        for (event, task) in [(came, came_task), (made, made_task)] {
            s.run("calendar.edit", &json!({"id": event, "location": "Elm St"})).unwrap();
            s.run("tasks.edit", &json!({"id": task, "notes": "Ask for Kim"})).unwrap();
            assert_eq!(import(&mut s, &file), (2, 2));
            let said = what_they_say(&s);
            let was: Vec<_> = before.0.values().map(|e| (e.id, e.location.as_str())).collect();
            assert_eq!(said.0, was, "{came_first}");
            let was: Vec<_> = before.1.values().map(|t| (t.id, t.notes.as_str())).collect();
            assert_eq!(said.1, was, "{came_first}");
        }
        // The one made here is at another time now: the file's comes in beside it, and not in the
        // place of the other.
        s.run("calendar.edit", &json!({"id": made, "start": "2026-10-22T09:00"})).unwrap();
        s.run("tasks.edit", &json!({"id": made_task, "due": "2026-10-22"})).unwrap();
        let moved = all(&s);
        assert_eq!(import(&mut s, &file), (1, 1));
        let now = all(&s);
        assert!(moved.0.iter().all(|(id, e)| now.0.get(id) == Some(e)) && moved.1.iter().all(|(id, t)| now.1.get(id) == Some(t)), "{came_first}");
        let said = what_they_say(&s);
        assert_eq!((said.0.last().unwrap().1, said.1.last().unwrap().1, now.0.len(), now.1.len()), ("New St", "Ask for Sam", 3, 3));
    }
}

/// In another mailbox both of them come in, and are there once however often they are imported.
#[test]
fn two_under_one_number_both_come_in() {
    for came_first in [true, false] {
        let (mut s, mut other) = (empty(), empty());
        two_of_one_number(&mut other, came_first);
        let file = saved(&mut other);
        assert_eq!(import(&mut s, &file), (0, 0));
        let once = all(&s);
        assert_eq!((once.0.len(), once.1.len()), (2, 2));
        assert_eq!(import(&mut s, &file), (2, 2));
        assert_eq!(all(&s), once);
    }
}

/// Two that came in under one number, and then a file that has only the one of them that is further
/// back: as it is here, or with a word more.
#[test]
fn a_file_with_one_of_two_under_one_number_leaves_the_other() {
    let event = |day: u8, place: &str| {
        format!("BEGIN:VEVENT\nUID:mailcraft-5@mailcraft.local\nDTSTART:202610{day}T120000\nSUMMARY:Lunch\nLOCATION:{place}\nEND:VEVENT\n")
    };
    let todo = |day: u8, notes: &str| {
        format!("BEGIN:VTODO\nUID:mailcraft-task-5@mailcraft.local\nSUMMARY:Call\nDUE;VALUE=DATE:202610{day}\nDESCRIPTION:{notes}\nEND:VTODO\n")
    };
    let has = |s: &Session| {
        let events: Vec<_> = s.mailbox.events.values().map(|e| (e.start.date.day, e.location.clone())).collect();
        let tasks: Vec<_> = s.mailbox.tasks.values().map(|t| (t.due.unwrap().day, t.notes.clone())).collect();
        (events, tasks)
    };
    for (due, later, now) in [(21, "Bo's", "Bo's"), (20, "Bo's", "Bo's"), (21, "Cy's", "Cy's")] {
        let mut s = empty();
        let first = format!("{}{}", event(20, "Ann's"), todo(20, "Ann's"));
        assert_eq!(import_text(&mut s, &format!("{first}{}{}", event(21, "Bo's"), todo(due, "Bo's"))), (0, 0));
        // (The second to-do is due the same day as the first, where only its notes tell them apart.)
        assert_eq!(import_text(&mut s, &format!("{}{}", event(21, later), todo(due, later))), (1, 1));
        let (events, tasks) = has(&s);
        assert_eq!(events, [(20, "Ann's".to_owned()), (21, now.to_owned())], "due {due}, {later}");
        assert_eq!(tasks, [(20, "Ann's".to_owned()), (due, now.to_owned())], "due {due}, {later}");
    }
}

/// What is said of a file before it is imported is what the import does: how many of the events here
/// it replaces.
#[test]
fn what_a_file_would_replace_is_counted_as_the_import_does_it() {
    let text = |components: &str| format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{}END:VCALENDAR\r\n", components.replace('\n', "\r\n"));
    let lunch = |title: &str| format!("BEGIN:VEVENT\nUID:mailcraft-5@mailcraft.local\nDTSTART:20261020T120000\nSUMMARY:{title}\nEND:VEVENT\n");
    let mut s = empty();
    s.run("calendar.new", &json!({"title": "Dentist", "start": "2026-10-20T09:00", "end": "2026-10-20T10:00"})).unwrap();
    let own = s.run("file.exportCalendar", &json!({})).unwrap()["data"].as_str().unwrap().to_owned();
    let own = crate::cmd::base64_decode(&own).unwrap();
    for (file, replaced) in
        [(own, 1), (text(&lunch("Lunch")).into_bytes(), 0), (text(&lunch("Lunch")).into_bytes(), 1), (text(&lunch("Dinner")).into_bytes(), 0)]
    {
        let said = crate::io::count_calendar(&s, &file);
        assert_eq!((said.events, said.replaced), (1, replaced), "{}", String::from_utf8_lossy(&file));
        let done = crate::io::import(&mut s, "calendar.ics", &file, None).unwrap();
        assert_eq!(done["updated"], json!(replaced));
    }
}

/// An item of a file that has no `UID` gets the next number here, which the `UID` of the one after it
/// in the file can be made of.
#[test]
fn what_just_came_in_is_none_of_the_files_others() {
    let mut s = empty();
    let number = new(&mut s, "tasks.new", json!({"title": "Call"})) + 1;
    let pair = |kind: &str, uid: &str, rest: &str| {
        format!("BEGIN:{kind}\n{rest}DESCRIPTION:One\nEND:{kind}\nBEGIN:{kind}\nUID:{uid}@mailcraft.local\n{rest}DESCRIPTION:Two\nEND:{kind}\n")
    };
    let events = pair("VEVENT", &format!("mailcraft-{number}"), "DTSTART:20261020T120000\nSUMMARY:Lunch\n");
    assert_eq!(import_text(&mut s, &events), (0, 0));
    assert!(s.mailbox.event(number).unwrap().uid.is_empty());
    let number = s.mailbox.events.keys().max().unwrap() + 1;
    let todos = pair("VTODO", &format!("mailcraft-task-{number}"), "SUMMARY:Order\nDUE;VALUE=DATE:20261020\n");
    assert_eq!(import_text(&mut s, &todos), (0, 0));
    assert!(s.mailbox.task(number).unwrap().uid.is_empty());
    let (events, todos) = (s.mailbox.events.values(), s.mailbox.tasks.values());
    assert_eq!(events.map(|e| e.description.as_str()).collect::<Vec<_>>(), ["One", "Two"]);
    assert_eq!(todos.map(|t| t.notes.as_str()).collect::<Vec<_>>(), ["", "One", "Two"]);
}

/// A file's line is read up to a megabyte: longer notes of a to-do come back cut, and aren't cut here
/// by that.
#[test]
fn notes_longer_than_a_file_gives_back_stay_whole() {
    let mut s = empty();
    let notes = "abcdefg ".repeat(150_000);
    let id = new(&mut s, "tasks.new", json!({"title": "Call", "notes": notes}));
    let file = saved(&mut s);
    assert_eq!(import(&mut s, &file), (0, 1));
    assert!(s.mailbox.task(id).unwrap().notes == notes, "{} bytes of {}", s.mailbox.task(id).unwrap().notes.len(), notes.len());
    // Other notes in the file are taken.
    s.run("tasks.edit", &json!({"id": id, "notes": "Short"})).unwrap();
    let short = saved(&mut s);
    s.run("tasks.edit", &json!({"id": id, "notes": notes})).unwrap();
    assert_eq!(import(&mut s, &short), (0, 1));
    assert_eq!(s.mailbox.task(id).unwrap().notes, "Short");
}

/// Of what came from another mailbox, a third mailbox has the numbers too: only the title tells them
/// apart then.
#[test]
fn what_a_third_mailbox_has_replaces_nothing() {
    let mut s = empty();
    let from = |title: &str, day: &str| {
        let mut other = empty();
        new(&mut other, "calendar.new", json!({"title": title, "start": format!("{day}T09:00"), "location": title}));
        new(&mut other, "tasks.new", json!({"title": title, "due": day}));
        saved(&mut other)
    };
    for (title, day, updated, now) in [
        ("Lunch", "2026-10-20", 0, vec!["Lunch"]),
        ("Buy milk", "2026-10-20", 0, vec!["Buy milk", "Lunch"]),
        // Put off there since: the same one.
        ("Lunch", "2026-10-22", 1, vec!["Buy milk", "Lunch"]),
        // Each of them is still known.
        ("Buy milk", "2026-10-20", 1, vec!["Buy milk", "Lunch"]),
    ] {
        assert_eq!(import(&mut s, &from(title, day)), (updated, updated), "{title}");
        assert_eq!(titles(&s), (now.clone(), now));
    }
    let days: Vec<_> = s.mailbox.events.values().map(|e| (e.title.as_str(), e.location.as_str(), e.start.date.day)).collect();
    assert_eq!(days, [("Lunch", "Lunch", 22), ("Buy milk", "Buy milk", 20)]);
    let lunch = s.mailbox.tasks.values().find(|t| t.title == "Lunch").unwrap();
    assert_eq!(lunch.due, Date::new(2026, 10, 22));
}

/// What came from another mailbox is still the same one after it was given a title here that an import
/// writes another way; and a changed day of a series goes by its title as well.
#[test]
fn an_event_with_a_number_is_known_by_its_title_as_it_comes_in() {
    let (mut s, mut other) = (empty(), empty());
    new(&mut other, "calendar.new", json!({"title": "Lunch", "start": "2026-10-20T12:00"}));
    let file = saved(&mut other);
    assert_eq!(import(&mut s, &file), (0, 0));
    let id = *s.mailbox.events.keys().next().unwrap();
    assert!(s.mailbox.event(id).unwrap().uid.starts_with("mailcraft-"));
    for title in ["Lunch\twith Bo", "Lunch \u{7}with Bo", " Lunch with\u{7} "] {
        s.run("calendar.edit", &json!({"id": id, "title": title})).unwrap();
        let before = all(&s);
        let file = saved(&mut s);
        assert_eq!(import(&mut s, &file), (1, 0), "{title:?}");
        assert_eq!(all(&s), before);
    }
    let day = "BEGIN:VEVENT\nUID:mailcraft-5@mailcraft.local\nRECURRENCE-ID:20261023T090000\nDTSTART:20261023T100000\nSUMMARY:Stand-up\nEND:VEVENT\n";
    let mut s = empty();
    assert_eq!(import_text(&mut s, day), (0, 0));
    assert_eq!(import_text(&mut s, &day.replace("Stand-up", "Yoga")), (0, 0));
    assert_eq!(import_text(&mut s, day), (1, 0));
    assert_eq!(titles(&s).0, ["Stand-up", "Yoga"]);
}

/// A to-do's title can have a tab, which a file has too: without it, it is another title. What a file
/// doesn't have makes no other title.
#[test]
fn a_title_is_the_one_that_a_file_gives_back() {
    for (here, there, same) in [("Buymilk", "Buy\tmilk", 0), ("Buy\tmilk", "Buy\tmilk", 1), ("Buy\u{7}milk", "Buymilk", 1)] {
        let (mut s, mut other) = (empty(), empty());
        let id = new(&mut s, "tasks.new", json!({"title": here}));
        assert_eq!(new(&mut other, "tasks.new", json!({"title": there})), id);
        let file = saved(&mut other);
        assert_eq!(import(&mut s, &file), (0, same), "{here:?}, {there:?}");
        assert_eq!(import(&mut s, &file), (0, 1), "{here:?}, {there:?}");
    }
}

/// The reminder of a to-do that repeats was at a time that the clocks skipped that day. As it is, the
/// next one is at that time again; at the time that a file gives it, the next one is at that.
#[test]
fn a_reminder_out_of_a_file_is_the_one_that_goes_on() {
    let mut s = empty();
    let rent = json!({"title": "Rent", "due": "2026-10-31", "recurrence": {"freq": "monthly"}, "reminder": "2026-10-31T09:00"});
    let id = new(&mut s, "tasks.new", rent);
    let nine = saved(&mut s);
    s.run("tasks.edit", &json!({"id": id, "reminder": "2026-10-31T03:00"})).unwrap();
    s.mailbox.task_mut(id).unwrap().repeat.as_mut().unwrap().remind_at = Some(150);
    let as_it_is = saved(&mut s);
    for (file, remind_at, hour) in [(as_it_is, Some(150), 3), (nine, None, 9)] {
        assert_eq!(import(&mut s, &file), (0, 1));
        let task = s.mailbox.task(id).unwrap();
        assert_eq!((task.repeat.as_ref().unwrap().remind_at, s.local(task.reminder.unwrap()).hour), (remind_at, hour));
    }
    let next = s.run("tasks.complete", &json!({"id": id})).unwrap()["next"].as_u64().unwrap();
    let next = s.local(s.mailbox.task(next).unwrap().reminder.unwrap());
    assert_eq!((next.date, next.hour, next.minute), (Date::new(2026, 11, 30).unwrap(), 9, 0));
}

/// An event that a file has twice, as it was and as it was changed since, is one, however often the
/// file is imported: the last is how it is.
#[test]
fn an_event_that_a_file_has_twice_is_one() {
    let event = "BEGIN:VEVENT\nUID:lunch-1@example.org\nDTSTART:20261020T120000\nSUMMARY:Lunch\nEND:VEVENT\n";
    let twice = format!("{event}{}", event.replace("Lunch", "Late lunch"));
    let mut s = empty();
    for updated in [1, 2] {
        assert_eq!(import_text(&mut s, &twice), (updated, 0));
        assert_eq!(titles(&s).0, ["Late lunch"]);
    }
}

const TODO: &str = "BEGIN:VTODO\nUID:todo-1@example.org\nSUMMARY:Order the cake\nDUE;VALUE=DATE:20261020\nEND:VTODO\n";

/// A file from another program, imported twice.
#[test]
fn a_todo_with_a_uid_is_replaced_by_the_same_one() {
    let mut s = empty();
    assert_eq!(import_text(&mut s, TODO), (0, 0));
    assert_eq!(import_text(&mut s, &TODO.replace("cake", "cakes")), (0, 1));
    assert_eq!(titles(&s).1, ["Order the cakes"]);
    // Two of one UID in a file (a series, and one of its days changed) are two, once.
    let two = format!("{TODO}{}", TODO.replace("Order the cake", "Order the flowers"));
    assert_eq!(import_text(&mut s, &two), (0, 1));
    assert_eq!(import_text(&mut s, &two), (0, 2));
    assert_eq!(titles(&s).1, ["Order the cake", "Order the flowers"]);
    // None without a UID is taken for another.
    let unnamed = TODO.replace("UID:todo-1@example.org\n", "");
    assert_eq!(import_text(&mut s, &unnamed), (0, 0));
    assert_eq!(import_text(&mut s, &unnamed), (0, 0));
    assert_eq!(s.mailbox.tasks.len(), 4);
}

/// A due date out of a file moves a to-do that repeats as one given by hand does: the series stays
/// where it was, and the next one isn't the same day again.
#[test]
fn a_due_date_out_of_a_file_leaves_the_series_where_it_was() {
    let mut s = empty();
    import_text(&mut s, TODO);
    let id = *s.mailbox.tasks.keys().next().unwrap();
    s.run("tasks.edit", &json!({"id": id, "recurrence": {"freq": "weekly"}})).unwrap();
    assert_eq!(import_text(&mut s, &TODO.replace("20261020", "20261018")), (0, 1));
    assert_eq!(s.mailbox.task(id).unwrap().due, Date::new(2026, 10, 18));
    let next = s.run("tasks.complete", &json!({"id": id})).unwrap()["next"].as_u64().unwrap();
    assert_eq!(s.mailbox.task(next).unwrap().due, Date::new(2026, 10, 27));
}

/// What was done here since the file was saved stays done, and doing one that repeats or stands
/// for a message is not the file's to do.
#[test]
fn a_file_undoes_nothing_that_is_done() {
    let mut s = empty();
    import_text(&mut s, TODO);
    let id = *s.mailbox.tasks.keys().next().unwrap();
    s.run("tasks.complete", &json!({"id": id})).unwrap();
    let done = s.mailbox.task(id).unwrap().completed;
    assert_eq!(import_text(&mut s, TODO), (0, 1));
    assert_eq!((s.mailbox.task(id).unwrap().completed, done.is_some()), (done, true));
    // One that the file has as done is done.
    let finished = TODO.replace("END:VTODO", "STATUS:COMPLETED\nCOMPLETED:20261019T080000Z\nEND:VTODO");
    s.run("tasks.complete", &json!({"id": id, "value": false})).unwrap();
    import_text(&mut s, &finished);
    assert!(s.mailbox.task(id).unwrap().is_complete());
    // Now it repeats, and has no due date in the file.
    s.run("tasks.complete", &json!({"id": id, "value": false})).unwrap();
    s.run("tasks.edit", &json!({"id": id, "recurrence": {"freq": "weekly"}})).unwrap();
    assert_eq!(import_text(&mut s, &finished.replace("DUE;VALUE=DATE:20261020\n", "")), (0, 1));
    let task = s.mailbox.task(id).unwrap();
    assert!(!task.is_complete() && task.repeat.is_some() && task.due == Date::new(2026, 10, 20));
    // The to-do of a flagged message: the message would still be flagged.
    let mut s = Session::at(crate::sample::mailbox(now(), 0), now(), 0);
    let message = s.mailbox.messages.values().find(|m| !m.draft && m.flag == FlagStatus::None).unwrap().id;
    s.run("tasks.fromMessage", &json!({"id": message})).unwrap();
    let task = s.mailbox.tasks.values().find(|t| t.message == Some(message)).unwrap().id;
    s.mailbox.task_mut(task).unwrap().uid = "todo-1@example.org".into();
    assert_eq!(import_text(&mut s, &finished), (0, 1));
    let task = s.mailbox.task(task).unwrap();
    assert_eq!((task.is_complete(), task.message, task.title.as_str()), (false, Some(message), "Order the cake"));
}

/// What a server keeps, or a calendar on the web, is not the import's to replace: the next download
/// would bring it back.
#[test]
fn what_a_server_keeps_is_left_alone() {
    let mut s = empty();
    let event = new(&mut s, "calendar.new", json!({"title": "Dentist", "start": "2026-10-20T09:00"}));
    let task = new(&mut s, "tasks.new", json!({"title": "Call"}));
    let file = saved(&mut s);
    let origin = Origin { account: 7, id: "server-1".into(), ..Default::default() };
    s.mailbox.event_mut(event).unwrap().origin = origin.clone();
    s.mailbox.task_mut(task).unwrap().origin = origin;
    let before = all(&s);
    assert_eq!(import(&mut s, &file), (0, 0));
    assert_eq!((s.mailbox.events.get(&event), s.mailbox.tasks.get(&task)), (before.0.get(&event), before.1.get(&task)));
    assert_eq!((s.mailbox.events.len(), s.mailbox.tasks.len()), (2, 2));
    // A copy of a calendar on the web.
    let mut s = empty();
    let event = new(&mut s, "calendar.new", json!({"title": "Dentist", "start": "2026-10-20T09:00"}));
    let file = saved(&mut s);
    let calendar = s.mailbox.event(event).unwrap().calendar;
    s.mailbox.calendars.iter_mut().find(|c| c.id == calendar).unwrap().subscription = Some(mailcraft_model::subscription::Subscription::default());
    assert!(s.mailbox.calendar(calendar).unwrap().is_subscribed());
    assert_eq!(import(&mut s, &file), (0, 0));
    assert_eq!(s.mailbox.events.len(), 2);
}
