// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Action Shortcuts in the mailbox file (#2335): an old file still loads, and a file can say
//! anything of them.

use serde_json::{Map, json};

use crate::action_shortcuts::{self, ActionShortcut, MAX_SHORTCUTS, MAX_STEPS, ShortcutStep, repair, starters};
use crate::{Mailbox, from_json};

fn step(command: &str) -> ShortcutStep {
    ShortcutStep { command: command.into(), params: Map::new() }
}

fn shortcut(id: u32, name: &str) -> ActionShortcut {
    ActionShortcut { id, name: name.into(), steps: vec![step("mail.markRead")], ..Default::default() }
}

#[test]
fn a_new_mailbox_has_the_starters() {
    let mb = Mailbox::default();
    assert_eq!(mb.action_shortcuts, starters());
    assert!(!starters().is_empty());
}

#[test]
fn a_file_from_before_has_the_starters_and_one_with_none_keeps_none() {
    let old = serde_json::to_value(Mailbox::default()).unwrap();
    let mut old = old.as_object().unwrap().clone();
    old.remove("actionShortcuts");
    let mb = from_json(&serde_json::to_vec(&old).unwrap(), usize::MAX).unwrap();
    assert_eq!(mb.action_shortcuts, starters());

    // All removed: written as an empty list, read back as none.
    let mut mb = Mailbox::default();
    mb.action_shortcuts.clear();
    let bytes = serde_json::to_vec(&mb).unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains("\"actionShortcuts\":[]"));
    assert!(from_json(&bytes, usize::MAX).unwrap().action_shortcuts.is_empty());
}

#[test]
fn shortcuts_are_written_and_read_back_whole() {
    let mut mb = Mailbox::default();
    let mut params = Map::new();
    params.insert("folder".into(), json!(7));
    mb.action_shortcuts = vec![ActionShortcut {
        id: 4,
        name: "To projects".into(),
        icon: "folder".into(),
        key: 3,
        steps: vec![step("mail.markRead"), ShortcutStep { command: "mail.move".into(), params }],
    }];
    let back = from_json(&serde_json::to_vec(&mb).unwrap(), usize::MAX).unwrap();
    assert_eq!(back.action_shortcuts, mb.action_shortcuts);
}

#[test]
fn entries_that_are_no_shortcuts_are_dropped_on_reading() {
    let mut file = serde_json::to_value(Mailbox::default()).unwrap();
    file["actionShortcuts"] = json!([
        7,
        "text",
        {"id": "x"},
        {"id": 2, "name": "Kept", "steps": [{"command": "mail.flag"}]},
        {"id": 3, "name": "Steps not a list", "steps": {"deep": [[[]]]}}
    ]);
    // (One with an id that isn't a number is read, with no name, and goes when it is repaired.)
    let mut mb = from_json(&serde_json::to_vec(&file).unwrap(), usize::MAX).unwrap();
    mb.repair();
    assert_eq!(mb.action_shortcuts.len(), 1);
    assert_eq!(mb.action_shortcuts[0].name, "Kept");
    // Not a list at all: none.
    file["actionShortcuts"] = json!({"a": 1});
    assert!(from_json(&serde_json::to_vec(&file).unwrap(), usize::MAX).unwrap().action_shortcuts.is_empty());
}

#[test]
fn repair_keeps_them_sound() {
    let mut huge = Map::new();
    huge.insert("text".into(), json!("x".repeat(10_000)));
    let mut list = vec![
        // No name, or only control characters: dropped.
        shortcut(1, ""),
        shortcut(2, "\u{0}\r\n"),
        // No steps left once those that name no command are gone: dropped.
        ActionShortcut {
            id: 3,
            name: "Nothing".into(),
            steps: vec![step(""), step("rm -rf"), step("mail..x"), step("x".repeat(200).as_str())],
            ..Default::default()
        },
        // Parameters too big: that step goes.
        ActionShortcut {
            id: 4,
            name: "Big".into(),
            steps: vec![ShortcutStep { command: "mail.flag".into(), params: huge }, step("mail.markRead")],
            ..Default::default()
        },
        // An icon this version doesn't draw, a key past 9, too many steps.
        ActionShortcut { id: 5, name: " Many ".into(), icon: "<svg>".into(), key: 12, steps: vec![step("mail.flag"); 40] },
        // Ids repeated, 0 or past the highest; a key taken already.
        ActionShortcut { key: 1, ..shortcut(5, "Same id") },
        ActionShortcut { key: 1, ..shortcut(0, "No id") },
        shortcut(u32::MAX, "Far id"),
    ];
    assert!(repair(&mut list));
    let names: Vec<&str> = list.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["Big", "Many", "Same id", "No id", "Far id"]);
    assert_eq!(list[0].steps, [step("mail.markRead")]);
    assert_eq!((list[1].icon.as_str(), list[1].key, list[1].steps.len()), ("bolt", 0, MAX_STEPS));
    assert_eq!((list[2].key, list[3].key), (1, 0));
    let mut ids: Vec<u32> = list.iter().map(|s| s.id).collect();
    assert!(ids.iter().all(|id| (1..=action_shortcuts::MAX_SHORTCUT_ID).contains(id)));
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), list.len());
    // Sound already: nothing changes.
    assert!(!repair(&mut list));
    assert!(!repair(&mut starters()));
}

#[test]
fn repair_caps_how_many() {
    let mut list: Vec<ActionShortcut> = (1..=200).map(|i| shortcut(i, &format!("S{i}"))).collect();
    assert!(repair(&mut list));
    assert_eq!(list.len(), MAX_SHORTCUTS);
}

#[test]
fn the_next_id_is_free_whatever_the_ids() {
    assert_eq!(action_shortcuts::next_id(&[]), 1);
    assert_eq!(action_shortcuts::next_id(&[shortcut(4, "a"), shortcut(2, "b")]), 5);
    let far = [shortcut(action_shortcuts::MAX_SHORTCUT_ID, "a"), shortcut(1, "b")];
    assert_eq!(action_shortcuts::next_id(&far), 2);
}

#[test]
fn a_mailbox_repairs_its_shortcuts() {
    let mut mb = Mailbox::default();
    mb.action_shortcuts.push(shortcut(1, "Repeated id"));
    let fixed = mb.repair();
    assert!(fixed.iter().any(|f| f.contains("Action Shortcuts")), "{fixed:?}");
    let ids: std::collections::HashSet<u32> = mb.action_shortcuts.iter().map(|s| s.id).collect();
    assert_eq!(ids.len(), mb.action_shortcuts.len());
}

#[test]
fn a_key_or_id_out_of_range_is_repaired_not_dropped() {
    // (CodeRabbit on #2519: a key of 300 or an id past u32 dropped the whole shortcut.)
    let mut file = serde_json::to_value(Mailbox::default()).unwrap();
    file["actionShortcuts"] = json!([
        {"id": 2, "name": "Kept", "key": 3, "steps": [{"command": "mail.flag"}]},
        {"id": 5_000_000_000_u64, "name": "Far id", "key": 300, "steps": [{"command": "mail.flag"}]},
        {"id": -4, "name": "Odd", "key": "seven", "steps": [{"command": "mail.flag"}]},
        {"id": 1.5, "name": "Half", "key": -1, "steps": [{"command": "mail.flag"}]}
    ]);
    let mut mb = from_json(&serde_json::to_vec(&file).unwrap(), usize::MAX).unwrap();
    mb.repair();
    let names: Vec<&str> = mb.action_shortcuts.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["Kept", "Far id", "Odd", "Half"]);
    let keys: Vec<u8> = mb.action_shortcuts.iter().map(|s| s.key).collect();
    assert_eq!(keys, [3, 0, 0, 0]);
    let mut ids: Vec<u32> = mb.action_shortcuts.iter().map(|s| s.id).collect();
    assert!(ids.iter().all(|id| (1..=action_shortcuts::MAX_SHORTCUT_ID).contains(id)), "{ids:?}");
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 4);
}

#[test]
fn a_shortcut_dropped_keeps_no_key_from_another() {
    // (CodeRabbit on #2519: keys were claimed before the shortcuts without a name went.)
    let mut list = vec![ActionShortcut { key: 4, ..shortcut(1, "") }, ActionShortcut { key: 4, ..shortcut(2, "Kept") }];
    assert!(repair(&mut list));
    assert_eq!(list.len(), 1);
    assert_eq!((list[0].name.as_str(), list[0].key), ("Kept", 4));
}
