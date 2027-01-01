// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Sets of keyboard shortcuts (#2833): what a set changes, and that what it doesn't is Outlook's.

use serde_json::json;

use crate::keys::{KeyChoice, KeySet};
use crate::{Prefs, Session};

const OTHER: KeySet = KeySet::new(&[("mail.forward", "Mod+Shift+F / F8"), ("mail.archive", ""), ("mail.toggleRead", "Mod+Shift+U")]);

#[test]
fn every_command_has_its_own_keys_unless_another_set_is_asked_for() {
    let s = Session::empty();
    assert_eq!(s.key_set(), KeySet::OUTLOOK);
    assert_eq!(KeySet::default(), KeySet::OUTLOOK);
    assert!(KeySet::ALL.contains(&KeySet::OUTLOOK));
    for c in s.registry.all() {
        assert_eq!(s.key_set().of(c), c.shortcut, "{}", c.id);
    }
}

#[test]
fn a_set_changes_the_keys_it_names_and_no_others() {
    let (s, keys) = (Session::empty(), OTHER);
    let of = |id: &str| keys.of(s.registry.get(id).unwrap());
    assert_eq!((of("mail.forward"), of("mail.archive"), of("mail.toggleRead")), ("Mod+Shift+F / F8", "", "Mod+Shift+U"));
    for c in s.registry.all().iter().filter(|c| OTHER.changes().iter().all(|(id, _)| *id != c.id)) {
        assert_eq!(keys.of(c), c.shortcut, "{}", c.id);
    }
    // Each alternative is a key of the command, however it is written; no key is none, not "".
    let forward = s.registry.get("mail.forward").unwrap();
    assert_eq!(keys.each(forward).collect::<Vec<_>>(), ["Mod+Shift+F", "F8"]);
    assert!(keys.has(forward, "mod+shift+f") && keys.has(forward, "F8") && !keys.has(forward, "Mod+F"));
    let archive = s.registry.get("mail.archive").unwrap();
    assert!(keys.each(archive).next().is_none() && !keys.has(archive, "") && !keys.has(archive, "Backspace"));
    // A key finds the command that has it in the set.
    let found = |key: &str| s.registry.by_shortcut(key, keys).map(|c| c.id);
    assert_eq!((found("Mod+Shift+F"), found("Backspace"), found("Mod+R")), (Some("mail.forward"), None, Some("mail.reply")));
}

/// An agent reads the keys the owner has (`engine.commands`).
#[test]
fn the_list_of_commands_gives_the_keys_of_the_set() {
    let s = Session::empty();
    let key = |set: KeySet, id: &str| {
        let list = s.registry.describe(set);
        list.as_array().unwrap().iter().find(|c| c["id"] == id).unwrap()["shortcut"].as_str().unwrap().to_string()
    };
    assert_eq!((key(KeySet::OUTLOOK, "mail.forward"), key(OTHER, "mail.forward")), ("Mod+F".to_string(), "Mod+Shift+F / F8".to_string()));
    assert_eq!((key(KeySet::OUTLOOK, "mail.archive"), key(OTHER, "mail.archive")), ("Backspace".to_string(), String::new()));
    assert_eq!(key(OTHER, "mail.reply"), "Mod+R");
}

/// Every set there is: each command it names is one there is, named once, and none has a key that
/// another command of its module has.
#[test]
fn every_set_names_commands_there_are_and_binds_no_key_twice() {
    let s = Session::empty();
    for set in KeySet::ALL {
        let mut named = std::collections::HashSet::new();
        for (id, _) in set.changes() {
            assert!(s.registry.get(id).is_some(), "there is no command {id}");
            assert!(named.insert(id), "{id} twice");
        }
        let mut seen: std::collections::HashMap<String, &str> = std::collections::HashMap::new();
        for c in s.registry.all() {
            for key in set.each(c) {
                // The same key may serve different modules (Delete in mail, people and tasks).
                let scope = c.id.split('.').next().unwrap();
                if let Some(other) = seen.insert(format!("{scope}:{}", key.to_lowercase()), c.id) {
                    panic!("{key} is bound to both {other} and {}", c.id);
                }
            }
        }
    }
}

/// The Mac's keys, command by command, and nothing else changed.
#[test]
fn the_macs_set_has_the_keys_of_the_macs_mail() {
    let mut s = Session::empty();
    s.prefs.keys = KeyChoice::Mac;
    assert_eq!(s.key_set(), KeySet::MAC);
    let deletes = "Delete / Backspace / Mod+D";
    let expected = [
        ("compose.send", "Mod+Shift+D / Mod+Enter"),
        ("compose.attach", "Mod+Shift+A"),
        ("mail.forward", "Mod+Shift+F"),
        ("view.search", "Mod+F / Mod+E / F3"),
        ("mail.toggleRead", "Mod+Shift+U"),
        ("mail.junk", "Mod+Shift+J"),
        ("sync.request", "Mod+Shift+N / F9"),
        ("mail.delete", deletes),
        ("calendar.delete", deletes),
        ("people.delete", deletes),
        ("tasks.delete", deletes),
        ("mail.archive", "Mod+Ctrl+A"),
    ];
    for c in s.registry.all() {
        let keys = expected.iter().find(|(id, _)| *id == c.id).map_or(c.shortcut, |(_, keys)| *keys);
        assert_eq!(s.key_set().of(c), keys, "{}", c.id);
    }
    // What a set takes from a command isn't left without a key: every command that has one keeps one.
    for c in s.registry.all().iter().filter(|c| !c.shortcut.is_empty()) {
        assert!(s.key_set().each(c).next().is_some(), "{}", c.id);
    }
}

#[test]
fn the_choice_is_taken_on_a_mac_alone() {
    let mut s = Session::empty();
    let chosen = s.run("file.options", &json!({"keys": "mac"}));
    if cfg!(target_os = "macos") {
        assert_eq!((&chosen.unwrap()["keys"], s.key_set()), (&json!("mac"), KeySet::MAC));
    } else {
        assert_eq!(chosen.unwrap_err().to_string(), "bad parameters: the \"mac\" keys are for macOS");
        assert_eq!(s.key_set(), KeySet::OUTLOOK);
    }
    for wrong in [json!("gmail"), json!("Mac"), json!(""), json!(1), json!(null), json!({})] {
        let before = s.prefs.clone();
        assert!(s.run("file.options", &json!({"keys": wrong, "previewLines": 3})).is_err(), "{wrong}");
        assert_eq!(s.prefs, before, "{wrong}");
    }
    assert_eq!(s.run("file.options", &json!({"keys": "outlook"})).unwrap()["keys"], "outlook");
    assert_eq!(s.key_set(), KeySet::OUTLOOK);
}

/// Settings saved before there was a choice have today's keys, and so have those of a later version
/// with a set this one doesn't have, which keep every other option.
#[test]
fn saved_settings_without_a_set_or_with_an_unknown_one_have_outlooks() {
    let keys = |saved: serde_json::Value| serde_json::from_value::<Prefs>(saved).unwrap();
    assert_eq!(keys(json!({})), Prefs::default());
    assert_eq!(Prefs::default().keys, KeyChoice::Outlook);
    for unknown in [json!("gmail"), json!(7), json!(null), json!({"a": [1]})] {
        assert_eq!(keys(json!({"keys": unknown, "previewLines": 3})), Prefs { preview_lines: 3, ..Prefs::default() });
    }
    let mac = Prefs { keys: KeyChoice::Mac, ..Prefs::default() };
    let saved = serde_json::to_value(&mac).unwrap();
    assert_eq!((&saved["keys"], keys(saved.clone())), (&json!("mac"), mac));
}
