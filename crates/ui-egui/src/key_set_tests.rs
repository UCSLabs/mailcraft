// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Whatever shows a key or acts on one goes by the key set in force (#2833): the main window, one
//! where a message is being written, an appointment's, the tooltips and the list of commands an
//! agent reads. (The menu bar: `menubar/tests.rs`; a message's window of the system's, which has
//! its keys to itself: `windows/message_actions_tests.rs`.)
//!
//! The Mac's set is offered on a Mac alone, and works the same wherever the tests run.

use std::sync::{Arc, Mutex};

use egui::{Event, Key, Modifiers};
use mailcraft_engine::keys::{KeyChoice, KeySet};
use mailcraft_model::FolderKind;
use serde_json::{Value, json};

use crate::FileDialogRequest;
use crate::keys::{combo, key_name, parse};
use crate::people_view::testing::{self, Window};

const NONE: Modifiers = Modifiers::NONE;
const COMMAND: Modifiers = Modifiers::COMMAND;
const SHIFT_COMMAND: Modifiers = Modifiers::COMMAND.plus(Modifiers::SHIFT);
/// ⌃⌘, as a Mac says it.
const CTRL_COMMAND: Modifiers = Modifiers { ctrl: true, mac_cmd: true, command: true, ..Modifiers::NONE };

/// The sample mailbox with `module` in front and the keys of `set`, and no reminder over it.
fn window(module: &str, set: KeyChoice) -> Window {
    let mut h = testing::window(module);
    h.state_mut().session.prefs.keys = set;
    run(&mut h, "ui.dismissReminder", json!({"all": true}));
    h
}

fn run(h: &mut Window, command: &str, params: Value) -> Value {
    let answer = h.state_mut().execute(command, params).unwrap_or_else(|e| panic!("{command}: {e}"));
    h.run_steps(3);
    answer
}

fn press(h: &mut Window, key: Key, modifiers: Modifiers) {
    for pressed in [true, false] {
        h.input_mut().events.push(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
    }
    h.run_steps(3);
}

fn focus(h: &mut Window, field: egui::Id) {
    h.ctx.memory_mut(|m| m.request_focus(field));
    h.run_steps(3);
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(field));
}

/// How many windows of their own are open.
fn windows(h: &Window) -> usize {
    crate::windows::inspect(h.state()).as_array().map_or(0, Vec::len)
}

/// The subjects of the messages being written.
fn writing(h: &Window) -> Vec<String> {
    h.state().session.all_composing().map(|c| c.subject.clone()).collect()
}

/// The first message of the list, selected.
fn first_message(h: &mut Window) -> u64 {
    let id = h.state_mut().session.rows().first().map(|r| r.id).unwrap();
    run(h, "mail.select", json!({"id": id}));
    id
}

fn folder(h: &Window, message: u64) -> FolderKind {
    let mailbox = &h.state().session.mailbox;
    mailbox.folder(mailbox.message(message).unwrap().folder).unwrap().kind
}

/// What the window asked the system for a file for.
fn file_dialogs(h: &mut Window) -> Arc<Mutex<Vec<FileDialogRequest>>> {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = asked.clone();
    h.state_mut().services.file_dialog = Some(Box::new(move |request| {
        seen.lock().unwrap().push(request);
        std::sync::mpsc::channel().1
    }));
    asked
}

#[test]
fn the_main_window_runs_the_keys_of_the_set() {
    for (set, forwards, doesnt) in [(KeyChoice::Outlook, COMMAND, SHIFT_COMMAND), (KeyChoice::Mac, SHIFT_COMMAND, COMMAND)] {
        let mut h = window("view.mail", set);
        first_message(&mut h);
        press(&mut h, Key::F, doesnt);
        assert!(writing(&h).is_empty(), "{set:?}");
        press(&mut h, Key::F, forwards);
        // (⌘F went to the search box in the Mac's set, which has the keyboard now: a key with ⌘
        // works from there too.)
        assert!(matches!(&writing(&h)[..], [s] if s.starts_with("FW:")), "{set:?}: {:?}", writing(&h));
    }
}

/// The keys that act on the message selected in the list, and what each did with it: nothing
/// (`None`), or the folder it is in after.
#[test]
fn the_keys_that_file_a_message_are_those_of_the_set() {
    use FolderKind::{Archive, Deleted, Junk};
    for (key, held, outlook, mac) in [
        (Key::Backspace, NONE, Some(Archive), Some(Deleted)),
        (Key::Delete, NONE, Some(Deleted), Some(Deleted)),
        (Key::D, COMMAND, Some(Deleted), Some(Deleted)),
        (Key::A, CTRL_COMMAND, None, Some(Archive)),
        (Key::J, SHIFT_COMMAND, None, Some(Junk)),
    ] {
        for (set, expected) in [(KeyChoice::Outlook, outlook), (KeyChoice::Mac, mac)] {
            let mut h = window("view.mail", set);
            let message = first_message(&mut h);
            let before = folder(&h, message);
            press(&mut h, key, held);
            assert_eq!(folder(&h, message), expected.unwrap_or(before), "{set:?}: {}", combo(held, key_name(key).unwrap()));
        }
    }
}

#[test]
fn one_key_marks_a_message_as_read_or_unread_in_the_macs_set() {
    for set in KeyChoice::ALL {
        let mut h = window("view.mail", set);
        let message = first_message(&mut h);
        let read = |h: &Window| h.state().session.mailbox.message(message).unwrap().read;
        let before = read(&h);
        press(&mut h, Key::U, SHIFT_COMMAND);
        assert_eq!(read(&h) != before, set == KeyChoice::Mac, "{set:?}");
        press(&mut h, Key::U, SHIFT_COMMAND);
        assert_eq!(read(&h), before, "{set:?}: and back");
        // Mark as Unread has the key it always had, in both.
        press(&mut h, Key::U, COMMAND);
        assert!(!read(&h), "{set:?}");
    }
}

/// Held down, that key marks once: its repeats don't mark back what the press marked. In the text
/// of a message being written they are taken too, and mark nothing. Pressed again it marks back.
#[test]
fn the_macs_key_for_read_or_unread_marks_once_however_long_it_is_held() {
    for writing in [false, true] {
        let mut h = window("view.mail", KeyChoice::Mac);
        let message = first_message(&mut h);
        let compose = writing.then(|| run(&mut h, "mail.new", json!({"subject": "Plans", "body": "Here they are."}))["compose"].as_u64().unwrap());
        if let Some(compose) = compose {
            focus(&mut h, crate::compose::editor::id_of(compose));
        }
        let read = |h: &Window| h.state().session.mailbox.message(message).unwrap().read;
        for repeats in [1, 2] {
            let before = read(&h);
            for _ in 0..=repeats {
                // (egui says itself which presses are the repeats of a key that is down.)
                h.input_mut().events.push(Event::Key { key: Key::U, physical_key: None, pressed: true, repeat: false, modifiers: SHIFT_COMMAND });
                h.run_steps(2);
            }
            assert_ne!(read(&h), before, "writing: {writing}, {repeats} repeats");
            h.input_mut().events.push(Event::Key { key: Key::U, physical_key: None, pressed: false, repeat: false, modifiers: SHIFT_COMMAND });
            h.run_steps(2);
        }
        if let Some(compose) = compose {
            testing::text(&mut h, "!");
            let text = h.state().session.composing_by_id(compose).unwrap().body.plain();
            assert!(text.contains("Here they are.") && text.contains('!'), "{text:?}");
        }
    }
}

/// ⌘F searches and ⌘E still does; ⌫ in the box deletes text, not the message selected.
#[test]
fn the_search_box_has_the_macs_key_and_keeps_its_own() {
    for key in [Key::F, Key::E] {
        let mut h = window("view.mail", KeyChoice::Mac);
        let message = first_message(&mut h);
        let before = folder(&h, message);
        press(&mut h, key, COMMAND);
        assert!(h.ctx.memory(|m| m.has_focus(crate::chrome::search_box_id())), "{key:?}");
        testing::text(&mut h, "ab");
        press(&mut h, Key::Backspace, NONE);
        assert_eq!((h.state().search_text.as_str(), folder(&h, message)), ("a", before), "{key:?}");
    }
}

/// Send/Receive's key in the set. (The sample mailbox has no server to ask.)
#[test]
fn send_receive_has_the_macs_key() {
    let s = mailcraft_engine::Session::empty();
    let command = |key: &str, set: KeySet| s.registry.by_shortcut(key, set).map(|c| c.id);
    assert_eq!((command("Mod+Shift+N", KeySet::MAC), command("F9", KeySet::MAC)), (Some("sync.request"), Some("sync.request")));
    assert_eq!((command("Mod+Shift+N", KeySet::OUTLOOK), command("F9", KeySet::OUTLOOK)), (None, Some("sync.request")));
}

/// What is selected in the other modules goes with the keys that delete a message.
#[test]
fn the_other_modules_delete_with_the_keys_of_the_set() {
    let events = |h: &Window| h.state().session.mailbox.events.len();
    let contacts = |h: &Window| h.state().session.mailbox.contacts.len();
    let tasks = |h: &Window| h.state().session.mailbox.tasks.len();
    let lunch = json!({"title": "Lunch", "start": "2026-10-14T12:00", "end": "2026-10-14T13:00"});
    type Count = fn(&Window) -> usize;
    let modules: [(&str, &str, Value, &str, Count); 3] = [
        ("view.calendar", "calendar.new", lunch, "calendar.select", events),
        ("view.people", "people.new", json!({"first": "Ada", "last": "Quill"}), "people.select", contacts),
        ("view.tasks", "tasks.new", json!({"title": "Water the plants"}), "tasks.select", tasks),
    ];
    for (module, new, params, select, count) in modules {
        for (key, held, outlook) in [(Key::Delete, NONE, true), (Key::Backspace, NONE, false), (Key::D, COMMAND, false)] {
            for (set, typing) in KeyChoice::ALL.into_iter().flat_map(|set| [(set, false), (set, true)]) {
                let mut h = window(module, set);
                let id = run(&mut h, new, params.clone())["id"].as_u64().unwrap();
                run(&mut h, module, json!({}));
                run(&mut h, select, json!({"id": id}));
                let before = count(&h);
                // In a text field the plain keys are the text's; one with ⌘ works from there too, as
                // it does in Mail.
                if typing {
                    h.state_mut().search_focus = true;
                    h.run_steps(3);
                    assert!(h.ctx.memory(|m| m.has_focus(crate::chrome::search_box_id())));
                }
                press(&mut h, key, held);
                let goes = (!typing || held == COMMAND) && (outlook || set == KeyChoice::Mac);
                // (A contact has no Deleted Items to go to: the window asks first.)
                let asked = matches!(&h.state().dialog, Some(crate::dialogs::Dialog::Confirm { command, .. }) if command == "people.delete");
                let gone = count(&h) + 1 == before;
                assert_eq!(gone || asked, goes, "{module}, {set:?}: {key:?}, typing: {typing}");
                assert_eq!(asked, goes && module == "view.people", "{module}, {set:?}: {key:?}, typing: {typing}");
            }
        }
    }
}

#[test]
fn a_message_written_in_a_window_is_sent_by_the_keys_of_the_set() {
    for (set, key, held, sends) in [
        (KeyChoice::Outlook, Key::D, SHIFT_COMMAND, false),
        (KeyChoice::Outlook, Key::Enter, COMMAND, true),
        (KeyChoice::Mac, Key::D, SHIFT_COMMAND, true),
        (KeyChoice::Mac, Key::Enter, COMMAND, true),
    ] {
        for own_window in [false, true] {
            let mut h = window("view.mail", set);
            let message = json!({"to": "ada@example.org", "subject": "Plans", "body": "Here they are."});
            let compose = run(&mut h, "mail.new", message)["compose"].as_u64().unwrap();
            if own_window {
                run(&mut h, "ui.openWindow", json!({"compose": compose}));
            }
            press(&mut h, Key::S, COMMAND);
            let draft = |h: &Window| h.state().session.composing_by_id(compose).map(|c| c.draft.is_some());
            assert_eq!(draft(&h), Some(true), "{set:?}: saved");
            press(&mut h, key, held);
            assert_eq!(draft(&h).is_none(), sends, "{set:?}: {key:?}, a window of its own: {own_window}");
        }
    }
}

/// ⇧⌘A attaches a file from the body and from the fields, in the reading pane and in a window of
/// the message's own, and the text doesn't take it for ⌘A as well: what is typed next would
/// replace all of it.
#[test]
fn a_file_is_attached_with_the_macs_key_wherever_the_keyboard_is_in_the_message() {
    for (set, own_window, body) in
        KeyChoice::ALL.into_iter().flat_map(|set| [(set, false, true), (set, false, false), (set, true, true), (set, true, false)])
    {
        let mut h = window("view.mail", set);
        let asked = file_dialogs(&mut h);
        let compose = run(&mut h, "mail.new", json!({"to": "ada@example.org", "subject": "Plans", "body": "Here they are."}));
        let compose = compose["compose"].as_u64().unwrap();
        if own_window {
            run(&mut h, "ui.openWindow", json!({"compose": compose}));
        }
        let field = if body { crate::compose::editor::id_of(compose) } else { crate::compose::header_id(compose, "subject") };
        focus(&mut h, field);
        press(&mut h, Key::A, SHIFT_COMMAND);
        let place = format!("{set:?}, a window of its own: {own_window}, in the body: {body}");
        let expected: &[FileDialogRequest] = if set == KeyChoice::Mac { &[FileDialogRequest::Open { purpose: "attach".into() }] } else { &[] };
        assert_eq!(*asked.lock().unwrap(), expected, "{place}");
        assert!(h.state().dialog.is_none(), "{place}: no New Appointment");
        if set == KeyChoice::Mac {
            testing::text(&mut h, "!");
            let c = h.state().session.composing_by_id(compose).unwrap();
            let kept = if body { c.body.plain().contains("Here they are.") } else { c.subject.contains("Plans") };
            assert!(kept, "{place}: {:?}, {:?}", c.subject, c.body.plain());
        }
    }
}

/// ⌃⌘A archives and ⇧⌘U marks as read or unread from the message being written too, from its text as
/// from a field, as ⌘D deletes there; in a window of the message's own, which has no such commands,
/// they do nothing. The text never takes them for ⌘A or ⌘U: what is typed next would replace all of it.
#[test]
fn the_keys_the_macs_set_adds_are_never_the_texts_of_a_message_being_written() {
    for (key, held) in [(Key::A, CTRL_COMMAND), (Key::U, SHIFT_COMMAND)] {
        for (set, own_window, body) in
            KeyChoice::ALL.into_iter().flat_map(|set| [(set, false, true), (set, false, false), (set, true, true), (set, true, false)])
        {
            let mut h = window("view.mail", set);
            let message = first_message(&mut h);
            let state = |h: &Window| (folder(h, message), h.state().session.mailbox.message(message).unwrap().read);
            let compose = run(&mut h, "mail.new", json!({"to": "ada@example.org", "subject": "Plans", "body": "Here they are."}));
            let compose = compose["compose"].as_u64().unwrap();
            if own_window {
                run(&mut h, "ui.openWindow", json!({"compose": compose}));
            }
            let field = if body { crate::compose::editor::id_of(compose) } else { crate::compose::header_id(compose, "subject") };
            focus(&mut h, field);
            let before = state(&h);
            press(&mut h, key, held);
            let place = format!("{key:?}, {set:?}, a window of its own: {own_window}, in the body: {body}");
            let expected = match (set, own_window, key) {
                (KeyChoice::Mac, false, Key::A) => (FolderKind::Archive, before.1),
                (KeyChoice::Mac, false, _) => (before.0, !before.1),
                _ => before,
            };
            assert_eq!(state(&h), expected, "{place}");
            if set == KeyChoice::Mac {
                testing::text(&mut h, "!");
                let c = h.state().session.composing_by_id(compose).unwrap();
                let (text, was) = if body { (c.body.plain(), "Here they are.") } else { (c.subject.clone(), "Plans") };
                assert!(text.contains(was) && text.contains('!'), "{place}: {text:?}");
            }
        }
    }
}

/// With nothing selected to archive, ⌃⌘A still isn't the text's ⌘A.
#[test]
fn a_key_the_macs_set_adds_isnt_the_texts_when_its_command_cant_run() {
    let mut h = window("view.mail", KeyChoice::Mac);
    run(&mut h, "mail.select", json!({"ids": []}));
    let compose = run(&mut h, "mail.new", json!({"subject": "Plans", "body": "Here they are."}))["compose"].as_u64().unwrap();
    let spec = h.state().session.registry.get("mail.archive").unwrap();
    assert!((spec.enabled)(&h.state().session).is_some(), "nothing to archive");
    focus(&mut h, crate::compose::editor::id_of(compose));
    press(&mut h, Key::A, CTRL_COMMAND);
    testing::text(&mut h, "!");
    let text = h.state().session.composing_by_id(compose).unwrap().body.plain();
    assert!(text.contains("Here they are.") && text.contains('!'), "{text:?}");
}

/// Nor while it is held down in a window of the message's own, whether its command is one of that
/// window's (⇧⌘A) or not (⌃⌘A).
#[test]
fn a_key_the_macs_set_gives_away_isnt_the_texts_while_it_is_held() {
    for held in [SHIFT_COMMAND, CTRL_COMMAND] {
        let mut h = window("view.mail", KeyChoice::Mac);
        let asked = file_dialogs(&mut h);
        let compose = run(&mut h, "mail.new", json!({"subject": "Plans", "body": "Here they are."}))["compose"].as_u64().unwrap();
        run(&mut h, "ui.openWindow", json!({"compose": compose}));
        focus(&mut h, crate::compose::editor::id_of(compose));
        for repeat in [false, true, true] {
            h.input_mut().events.push(Event::Key { key: Key::A, physical_key: None, pressed: true, repeat, modifiers: held });
            h.run_steps(1);
        }
        assert_eq!(asked.lock().unwrap().len(), usize::from(held == SHIFT_COMMAND), "asked for once");
        testing::text(&mut h, "!");
        let text = h.state().session.composing_by_id(compose).unwrap().body.plain();
        assert!(text.contains("Here they are.") && text.contains('!'), "{held:?}: {text:?}");
    }
}

/// A key a command of the set always had stays the text's while it is written: ⌘E centres the
/// paragraph, and doesn't go to the search box, although the set lists it again with Search's.
#[test]
fn a_key_the_macs_set_only_repeats_stays_the_texts() {
    for set in KeyChoice::ALL {
        let mut h = window("view.mail", set);
        let compose = run(&mut h, "mail.new", json!({"subject": "Plans", "body": "Here they are."}))["compose"].as_u64().unwrap();
        let field = crate::compose::editor::id_of(compose);
        focus(&mut h, field);
        press(&mut h, Key::E, COMMAND);
        let c = h.state().session.composing_by_id(compose).unwrap();
        assert!(c.body.text().paragraphs().iter().any(|p| p.align == mailcraft_model::rich::Align::Center), "{set:?}");
        assert_eq!(h.ctx.memory(|m| m.focused()), Some(field), "{set:?}");
    }
}

/// In Calendar it is New Appointment's in both sets, and in a text field the field's.
#[test]
fn the_same_key_makes_an_appointment_otherwise() {
    for set in KeyChoice::ALL {
        for typing in [false, true] {
            let mut h = window("view.calendar", set);
            let asked = file_dialogs(&mut h);
            if typing {
                run(&mut h, "ui.focusSearch", json!({}));
            }
            press(&mut h, Key::A, SHIFT_COMMAND);
            let opened = windows(&h) == 1 || testing::dialog(&h).is_some();
            assert_eq!(opened, !typing, "{set:?}, typing: {typing}");
            assert!(asked.lock().unwrap().is_empty(), "{set:?}");
        }
    }
}

/// While a message is being written ⌘F is Find's in both sets.
#[test]
fn command_f_finds_while_writing_in_the_macs_set_too() {
    let mut h = window("view.mail", KeyChoice::Mac);
    let compose = run(&mut h, "mail.new", json!({"subject": "Plans", "body": "Here they are."}))["compose"].as_u64().unwrap();
    for field in [crate::compose::editor::id_of(compose), crate::compose::header_id(compose, "subject")] {
        focus(&mut h, field);
        press(&mut h, Key::F, COMMAND);
        assert_eq!(testing::dialog(&h), Some("find"));
        press(&mut h, Key::Escape, NONE);
        assert_eq!((testing::dialog(&h), writing(&h)), (None, vec!["Plans".to_string()]));
    }
}

#[test]
fn an_appointment_window_is_saved_and_closed_by_the_keys_of_the_set() {
    for set in KeyChoice::ALL {
        let mut h = window("view.calendar", set);
        let before = h.state().session.mailbox.events.len();
        let saved = |h: &Window| h.state().session.mailbox.events.len() - before;
        run(&mut h, "ui.openWindow", json!({"new": "appointment"}));
        testing::text(&mut h, "Lunch");
        press(&mut h, Key::S, COMMAND);
        assert_eq!((saved(&h), windows(&h)), (1, 1), "{set:?}: saved, and open");
        press(&mut h, Key::D, SHIFT_COMMAND);
        assert_eq!((saved(&h), windows(&h)), (1, usize::from(set == KeyChoice::Outlook)), "{set:?}: \u{21e7}\u{2318}D is the Mac's");
        press(&mut h, Key::Enter, COMMAND);
        assert_eq!(windows(&h), 0, "{set:?}");
        // Each alternative counts, not the first alone; Alt+S is the window's in every set.
        for (title, key, held) in [("Dinner", Key::Enter, COMMAND), ("Tea", Key::S, Modifiers::ALT)] {
            run(&mut h, "ui.openWindow", json!({"new": "appointment"}));
            testing::text(&mut h, title);
            press(&mut h, key, held);
            assert_eq!(windows(&h), 0, "{set:?}: {title}");
        }
        assert_eq!(saved(&h), 3, "{set:?}");
    }
}

#[test]
fn tooltips_and_the_list_of_commands_say_the_keys_of_the_set() {
    for (set, forward, delete) in [(KeyChoice::Outlook, "Mod+F", ""), (KeyChoice::Mac, "Mod+Shift+F", "Delete")] {
        let h = window("view.mail", set);
        for (id, key) in [("mail.forward", forward), ("calendar.delete", delete)] {
            assert_eq!(crate::widgets::shortcut_text(h.state(), id), crate::widgets::key_text(key));
            let all = crate::control::commands(h.state());
            let listed = all.as_array().unwrap().iter().find(|c| c["id"] == id).unwrap()["shortcut"].as_str().unwrap().to_string();
            assert_eq!(listed.split(" / ").next(), Some(key), "{id}");
        }
    }
}

/// A key is found by comparing what was pressed, as [`combo`] writes it, with what a set says: one
/// written another way (`Mod+Alt+Shift+K` for `Mod+Shift+Alt+K`) would never be found.
#[test]
fn every_key_of_every_set_is_written_as_a_key_press_is() {
    let s = mailcraft_engine::Session::empty();
    for set in KeySet::ALL {
        for c in s.registry.all() {
            for k in set.each(c) {
                let (mut held, key) = parse(k).unwrap_or_else(|| panic!("{}: \"{k}\" is no key", c.id));
                // (⌃ with ⌘ is a Mac's alone, and said as such.)
                held.mac_cmd = held.command && held.ctrl;
                assert_eq!(combo(held, key_name(key).unwrap()), k, "{}", c.id);
            }
        }
    }
    for wrong in ["", "Mod+", "+", "Mod+Foo", "Foo+R", "Mod++R", "R+Mod", "Mod+r"] {
        assert_eq!(parse(wrong), None, "{wrong:?}");
    }
}

/// The choice is kept with the other settings, and is a Mac's: settings brought from one to
/// another computer have today's keys there.
#[test]
fn the_choice_starts_the_next_run_on_a_mac() {
    let mut first = window("view.mail", KeyChoice::Mac);
    let saved = serde_json::to_value(first.state_mut().prefs()).unwrap();
    assert_eq!(saved["options"]["keys"], "mac");
    let mut next = window("view.mail", KeyChoice::Outlook);
    next.state_mut().apply_prefs(serde_json::from_value(saved).unwrap());
    let expected = if cfg!(target_os = "macos") { KeyChoice::Mac } else { KeyChoice::Outlook };
    assert_eq!((next.state().session.prefs.keys, next.state().ui.options.keys), (expected, expected));
}

/// The row to choose in is the macOS app's alone.
#[test]
fn the_choice_is_in_file_options_on_a_mac() {
    let mut h = window("view.mail", KeyChoice::Outlook);
    run(&mut h, "ui.backstage", json!({"value": true, "page": "options"}));
    let row = h.state().hit.rect("optionKeys", 0);
    assert_eq!(row.is_some_and(|r| r.is_positive()), cfg!(target_os = "macos"));
    if let Some(row) = row {
        testing::click(&mut h, row.center(), egui::PointerButton::Primary, 1);
        h.run_steps(5);
        let choice = egui_kittest::kittest::Queryable::get_by_label(&h, "Mac style").rect().center();
        testing::click(&mut h, choice, egui::PointerButton::Primary, 1);
        assert_eq!(h.state().session.key_set(), KeySet::MAC);
    }
}
