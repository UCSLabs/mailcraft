// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Every exact copy of a contact merged at once (`people.mergeExact`), on this computer; against a
//! contacts server: `contacts_merge_dav_tests.rs`.

use mailcraft_model::{Contact, ContactKey, Id, KeyKind, Labeled};
use serde_json::json;

use crate::Session;
use crate::agent::{Access, Class, classify, describe};

fn person(first: &str) -> Contact {
    Contact {
        first: first.into(),
        emails: vec![Labeled::new("work", format!("{}@example.org", first.to_lowercase()))],
        notes: "Met at the fair.".into(),
        ..Default::default()
    }
}

fn add(s: &mut Session, c: &Contact, n: usize) -> Vec<Id> {
    (0..n).map(|_| s.mailbox.add_contact(c.clone())).collect()
}

fn counts(s: &mut Session) -> (u64, u64) {
    let v = s.run("people.exactDuplicates", &json!({})).unwrap();
    (v["people"].as_u64().unwrap(), v["copies"].as_u64().unwrap())
}

#[test]
fn only_what_is_the_same_in_everything_is_a_copy() {
    let key = ContactKey { kind: KeyKind::X509, data: vec![0x30, 1], ..Default::default() };
    let mut s = Session::empty();
    add(&mut s, &person("Rowan"), 1);
    let others = [
        Contact { notes: "Met at the fair".into(), ..person("Rowan") },
        Contact { emails: vec![Labeled::new("home", "rowan@example.org")], ..person("Rowan") },
        Contact { keys: vec![key], ..person("Rowan") },
        Contact { by_agent: true, ..person("Rowan") },
        Contact { imported_from: "old.pst".into(), ..person("Rowan") },
        Contact { categories: vec!["Garden".into()], ..person("Rowan") },
        person("ROWAN"),
    ];
    for c in &others {
        add(&mut s, c, 1);
    }
    assert_eq!(counts(&mut s), (0, 0));
    // What is each contact's own doesn't make it another.
    add(&mut s, &Contact { favorite: true, uid: "u-2".into(), imported: "f:2".into(), ..person("Rowan") }, 1);
    assert_eq!(counts(&mut s), (1, 1));
}

#[test]
fn a_favourite_stays_else_the_oldest_and_one_undo_brings_all_back() {
    let mut s = Session::empty();
    let plain = add(&mut s, &Contact { imported: "f:1".into(), ..person("Rowan") }, 3);
    let liked = add(&mut s, &person("Sasha"), 3);
    let alone = add(&mut s, &person("Toni"), 1)[0];
    s.mailbox.contact_mut(liked[1]).unwrap().favorite = true;
    s.mailbox.contact_mut(plain[2]).unwrap().imported = "f:9 f:1".into();
    s.mailbox.contact_mut(plain[2]).unwrap().uid = "u-9".into();
    let before = s.mailbox.contacts.clone();
    s.sel.contact = Some(plain[1]);
    assert_eq!(counts(&mut s), (2, 4));
    assert_eq!(s.mailbox.contacts, before);
    assert_eq!(s.run("people.mergeExact", &json!({})).unwrap(), json!({"people": 2, "copies": 4}));
    assert_eq!(s.mailbox.contacts.keys().copied().collect::<Vec<_>>(), [plain[0], liked[1], alone]);
    let kept = s.mailbox.contact(plain[0]).unwrap();
    assert_eq!((kept.imported.as_str(), kept.uid.as_str(), kept.favorite), ("f:1 f:9", "u-9", false));
    assert!(s.mailbox.contact(liked[1]).unwrap().favorite);
    assert_eq!((s.sel.contact, s.undo_label()), (Some(plain[0]), Some("Merge All Exact Copies")));
    assert!(s.undo());
    assert_eq!(s.mailbox.contacts, before);
    assert!(s.run("people.mergeExact", &json!({})).is_ok());
    let none = s.run("people.mergeExact", &json!({})).unwrap_err().to_string();
    assert!(none.contains("no contact has an exact copy"), "{none}");
}

#[test]
fn an_agent_may_count_and_asks_with_the_numbers_before_it_merges() {
    let mut s = Session::empty();
    add(&mut s, &person("Rowan"), 3);
    add(&mut s, &person("Sasha"), 2);
    assert_eq!(classify(&s, "people.exactDuplicates", &json!({})), Access::Safe);
    assert_eq!(classify(&s, "people.mergeExact", &json!({})), Access::Owner(Class::Delete));
    let asked = describe(&s, "people.mergeExact", &json!({}));
    assert!(asked.contains("the exact copies of 2 contacts") && asked.contains("permanently delete 3 copies"), "{asked}");
}

#[test]
fn contacts_that_are_all_copies_of_one_are_merged_in_one_go() {
    let mut s = Session::empty();
    add(&mut s, &person("Rowan"), 5_000);
    let at = std::time::Instant::now();
    assert_eq!(s.run("people.mergeExact", &json!({})).unwrap(), json!({"people": 1, "copies": 4_999}));
    println!("5,000 copies of one merged in {:?}", at.elapsed());
    assert!(at.elapsed().as_secs() < 20);
}

/// The owner's yes is for the contacts there were, not for as many others.
#[test]
fn a_yes_to_the_merge_is_for_the_copies_it_was_asked_about() {
    use crate::agent::bind::Shown;
    let mut s = Session::empty();
    let rowan = add(&mut s, &person("Rowan"), 2);
    let sasha = add(&mut s, &person("Sasha"), 2);
    s.mailbox.contact_mut(sasha[1]).unwrap().notes = "Another".into();
    let (id, params) = ("people.mergeExact", json!({}));
    let what = describe(&s, id, &params);
    let shown = Shown::new(&s, id, &params, &what).unwrap();
    assert!(shown.check(&s, id, &params).is_ok());
    s.mailbox.contact_mut(rowan[1]).unwrap().notes = "Another".into();
    s.mailbox.contact_mut(sasha[1]).unwrap().notes = person("Sasha").notes;
    assert_eq!(describe(&s, id, &params), what, "the question reads the same");
    assert!(shown.check(&s, id, &params).is_err());
}
