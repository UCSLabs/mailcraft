// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The default sort in File › Options (#2828): a folder with no arrangement of its own has it,
//! the folder an arrangement was picked in keeps that, a refused default changes nothing, and
//! settings from before the default existed load.

use serde_json::json;

use crate::{Prefs, Session, SortBy};

const NOW: i64 = 1_791_993_600;

fn session() -> Session {
    Session::at(crate::sample::mailbox(NOW, 0), NOW, 0)
}

fn state(s: &Session) -> (SortBy, bool, Vec<(SortBy, bool)>) {
    (s.view.sort, s.view.sort_descending, s.view.then_by.iter().map(|k| (k.by, k.descending)).collect())
}

fn go(s: &mut Session, kind: &str) {
    s.run("folder.select", &json!({"kind": kind})).unwrap();
}

#[test]
fn a_folder_without_its_own_sort_has_the_default() {
    let mut s = session();
    s.run("file.options", &json!({"defaultSort": {"by": "read", "then": [{"by": "date", "descending": true}]}})).unwrap();
    // The folder in view takes it at once.
    assert_eq!(state(&s), (SortBy::Read, true, vec![(SortBy::Date, true)]));
    go(&mut s, "sent");
    assert_eq!(state(&s), (SortBy::Read, true, vec![(SortBy::Date, true)]));
    go(&mut s, "inbox");
    assert_eq!(state(&s), (SortBy::Read, true, vec![(SortBy::Date, true)]));
}

#[test]
fn a_sort_picked_in_a_folder_stays_with_that_folder() {
    let mut s = session();
    s.run("file.options", &json!({"defaultSort": {"by": "read"}})).unwrap();
    go(&mut s, "sent");
    s.run("view.sort", &json!({"by": "size", "descending": true})).unwrap();
    go(&mut s, "inbox");
    assert_eq!(s.view.sort, SortBy::Read);
    go(&mut s, "sent");
    assert_eq!((s.view.sort, s.view.sort_descending), (SortBy::Size, true));
    s.run("view.reverseSort", &json!({})).unwrap();
    go(&mut s, "inbox");
    go(&mut s, "sent");
    assert_eq!((s.view.sort, s.view.sort_descending), (SortBy::Size, false));
}

#[test]
fn a_new_default_starts_every_folder_over_and_none_leaves_the_last_sort() {
    let mut s = session();
    s.run("file.options", &json!({"defaultSort": {"by": "read"}})).unwrap();
    s.run("view.sort", &json!({"by": "size"})).unwrap();
    s.run("file.options", &json!({"defaultSort": {"by": "subject"}})).unwrap();
    assert_eq!(s.view.sort, SortBy::Subject);
    s.run("file.options", &json!({"defaultSort": null})).unwrap();
    assert!(s.prefs.default_sort.is_none());
    go(&mut s, "sent");
    assert_eq!(s.view.sort, SortBy::Subject, "without a default the sort is the last one picked, in every folder");
}

#[test]
fn a_refused_default_changes_nothing() {
    let mut s = session();
    s.run("file.options", &json!({"defaultSort": {"by": "read"}})).unwrap();
    let before = s.prefs.clone();
    for bad in [
        json!("date"),
        json!({"by": "nothing"}),
        json!({}),
        json!({"by": "date", "then": [{"by": "categories"}]}),
        json!({"by": "date", "then": [{"by": "date"}]}),
    ] {
        assert!(s.run("file.options", &json!({"twelveHour": false, "defaultSort": bad})).is_err());
        assert_eq!(s.prefs, before);
    }
}

#[test]
fn settings_from_before_the_default_load_and_a_strange_one_is_none() {
    let old: Prefs = serde_json::from_value(json!({"twelveHour": false})).unwrap();
    assert!(old.default_sort.is_none());
    let json = serde_json::to_value(&old).unwrap();
    assert!(json.get("defaultSort").is_none(), "none is not written, so an older build reads the file");
    let strange: Prefs = serde_json::from_value(json!({"twelveHour": false, "defaultSort": {"by": 5}})).unwrap();
    assert!(!strange.twelve_hour);
    assert!(strange.default_sort.is_none());
    assert!(crate::lenient_folder_sorts(json!([{"folder": 1, "sort": {"by": 5}}])).unwrap().is_empty());
    // A key only a later build knows: none, not By Date.
    let later: Prefs = serde_json::from_value(json!({"defaultSort": {"by": "somethingNew"}})).unwrap();
    assert!(later.default_sort.is_none());
    assert!(crate::lenient_folder_sorts(json!([{"folder": 1, "sort": {"by": "somethingNew"}}])).unwrap().is_empty());
    // A further key only a later build knows is left out, the rest kept.
    let later: Prefs = serde_json::from_value(
        json!({"defaultSort": {"by": "size", "descending": true, "then": [{"by": "read", "descending": false}, {"by": "x"}]}}),
    )
    .unwrap();
    let spec = later.default_sort.unwrap();
    assert_eq!((spec.by, spec.descending, spec.then_by.len()), (SortBy::Size, true, 1));
    // Written as `file.options` takes it.
    assert!(serde_json::to_value(&spec).unwrap().get("then").is_some());
    let p = Prefs { default_sort: Some(crate::SortSpec { by: SortBy::Read, descending: true, then_by: vec![] }), ..Prefs::default() };
    let kept: Prefs = serde_json::from_value(serde_json::to_value(p).unwrap()).unwrap();
    assert_eq!(kept.default_sort.map(|s| s.by), Some(SortBy::Read));
}

#[test]
fn a_folders_own_sort_is_saved_and_comes_back_in_the_next_run() {
    let mut s = session();
    s.run("file.options", &json!({"defaultSort": {"by": "read"}})).unwrap();
    go(&mut s, "sent");
    s.run("view.sort", &json!({"by": "size", "descending": true, "then": [{"by": "from"}]})).unwrap();
    let sent = s.view.folder;
    let saved = s.folder_sorts();
    assert_eq!(saved.len(), 1);
    // Through ui.json's own text, with a folder that doesn't exist and junk beside it.
    let mut text: Vec<serde_json::Value> = serde_json::from_value(serde_json::to_value(&saved).unwrap()).unwrap();
    text.push(json!({"folder": 987_654_321u64, "sort": {"by": "date"}}));
    text.push(json!({"folder": "x"}));
    text.push(json!(7));
    let back: Vec<_> = crate::lenient_folder_sorts(serde_json::Value::Array(text)).unwrap();
    assert_eq!(back.len(), 2);

    let mut next = session();
    next.run("file.options", &json!({"defaultSort": {"by": "read"}})).unwrap();
    next.restore_folder_sorts(back);
    assert_eq!(next.folder_sorts().len(), 1, "a folder this mailbox lacks is dropped");
    go(&mut next, "sent");
    assert_eq!(next.view.folder, sent);
    assert_eq!(state(&next), (SortBy::Size, true, vec![(SortBy::From, false)]));
    go(&mut next, "inbox");
    assert_eq!(next.view.sort, SortBy::Read);
}

#[test]
fn a_folder_reached_without_picking_it_is_arranged_as_its_own() {
    let mut s = session();
    s.run("file.options", &json!({"defaultSort": {"by": "read"}})).unwrap();
    let inbox = s.view.folder;
    let made = s.run("folder.new", &json!({"name": "Sort test", "parent": inbox})).unwrap();
    s.run("folder.select", &json!({"folder": made["id"]})).unwrap();
    s.run("view.sort", &json!({"by": "size"})).unwrap();
    s.run("folder.delete", &json!({"folder": made["id"]})).unwrap();
    assert_ne!(s.view.folder.to_string(), made["id"].to_string());
    assert_eq!(s.view.sort, SortBy::Read);

    // A message of another folder, opened from outside the list.
    go(&mut s, "sent");
    let sent = s.view.folder;
    s.run("view.sort", &json!({"by": "from"})).unwrap();
    let id = s.mailbox.messages.iter().find(|(_, m)| m.folder == sent).map(|(id, _)| *id).unwrap();
    go(&mut s, "inbox");
    s.run("mail.select", &json!({"ids": [id], "elsewhere": true})).unwrap();
    assert_eq!((s.view.folder, s.view.sort), (sent, SortBy::From));
}

#[test]
fn every_accounts_list_has_the_default_and_saves_nothing_to_a_folder() {
    let mut s = Session::empty();
    for address in ["avery@one.example", "avery@two.example"] {
        let account = json!({"email": address, "incoming": {"host": "imap.one.example"}, "outgoing": {"host": "smtp.one.example"}});
        s.run("account.add", &account).unwrap();
    }
    s.run("file.options", &json!({"defaultSort": {"by": "read"}})).unwrap();
    s.run("view.sort", &json!({"by": "subject"})).unwrap();
    s.run("view.allAccounts", &json!({})).unwrap();
    assert_eq!(s.view.sort, SortBy::Read);
    s.run("view.sort", &json!({"by": "size"})).unwrap();
    s.run("view.reverseSort", &json!({})).unwrap();
    go(&mut s, "inbox");
    assert_eq!(s.view.sort, SortBy::Subject);
}

#[test]
fn another_mailbox_and_no_default_have_no_folder_sorts() {
    let mut s = session();
    s.run("file.options", &json!({"defaultSort": {"by": "read"}})).unwrap();
    s.run("view.sort", &json!({"by": "size"})).unwrap();
    let saved = s.folder_sorts();
    s.replace_mailbox(crate::sample::mailbox(NOW, 0), None);
    assert!(s.folder_sorts().is_empty());
    assert_eq!(s.view.sort, SortBy::Read);

    let mut none = session();
    none.restore_folder_sorts(saved);
    assert!(none.folder_sorts().is_empty());
}

#[test]
fn a_refused_mailbox_replacement_leaves_the_folder_sorts() {
    let mut s = session();
    s.run("file.options", &json!({"defaultSort": {"by": "read"}})).unwrap();
    s.run("view.sort", &json!({"by": "size"})).unwrap();
    assert!(s.run("file.open", &json!({"path": "/nonexistent/x.mailcraft"})).is_err());
    assert_eq!((s.view.sort, s.folder_sorts().len()), (SortBy::Size, 1));
}

#[test]
fn reset_view_puts_the_folder_back_on_the_default() {
    let mut s = session();
    s.run("file.options", &json!({"defaultSort": {"by": "read"}})).unwrap();
    go(&mut s, "sent");
    s.run("view.sort", &json!({"by": "size"})).unwrap();
    s.run("view.reset", &json!({})).unwrap();
    assert_eq!(s.view.sort, SortBy::Read);
    assert!(s.folder_sorts().is_empty());
    go(&mut s, "inbox");
    go(&mut s, "sent");
    assert_eq!(s.view.sort, SortBy::Read);
}
