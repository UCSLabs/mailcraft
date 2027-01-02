// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A contact's full name when one of its names is corrected (#3645).

use mailcraft_model::{Contact, Labeled};
use serde_json::{Value, json};

use crate::Session;

/// The full name and the name shown of a contact with these names after an edit.
fn edited(first: &str, middle: &str, last: &str, full: &str, edit: Value) -> (String, String) {
    let mut s = Session::empty();
    let id = s.mailbox.add_contact(Contact {
        first: first.into(),
        middle: middle.into(),
        last: last.into(),
        display_name: full.into(),
        emails: vec![Labeled::new("work", "grace@example.org")],
        ..Default::default()
    });
    let mut params = edit;
    params["id"] = json!(id);
    s.run("people.edit", &params).unwrap();
    let contact = s.mailbox.contact(id).unwrap();
    // The name on mail is the one shown.
    assert_eq!(contact.address().unwrap().name, contact.name());
    (contact.display_name.clone(), contact.name())
}

#[test]
fn a_full_name_made_of_the_names_follows_them() {
    let both = |name: &str| (name.to_string(), name.to_string());
    assert_eq!(edited("Grace", "", "Hoper", "Grace Hoper", json!({"last": "Hopper"})), both("Grace Hopper"));
    assert_eq!(edited("Grace", "B.", "Hoper", " Grace B. Hoper ", json!({"last": "Hopper"})), both("Grace B. Hopper"));
    assert_eq!(edited("Grace", "", "Hopper", "Grace Hopper", json!({"middle": "Brewster", "first": "G."})), both("G. Brewster Hopper"));
    assert_eq!(edited("Grace", "", "Hopper", "Grace Hopper", json!({"last": ""})), both("Grace"));
}

#[test]
fn a_null_display_name_allows_the_full_name_to_follow() {
    let names = edited("Grace", "", "Hoper", "Grace Hoper", json!({"last": "Hopper", "displayName": null}));
    assert_eq!(names, ("Grace Hopper".to_string(), "Grace Hopper".to_string()));
}

#[test]
fn a_full_name_of_its_own_stays() {
    let shown = |full: &str, edit: Value| edited("Grace", "", "Hoper", full, edit).0;
    assert_eq!(shown("Amazing Grace", json!({"last": "Hopper"})), "Amazing Grace");
    assert_eq!(shown("Hoper, Grace", json!({"last": "Hopper"})), "Hoper, Grace");
    // One given with the edit is the one kept, whatever it is.
    assert_eq!(shown("Grace Hoper", json!({"last": "Hopper", "displayName": "Grace Hoper"})), "Grace Hoper");
    assert_eq!(shown("Grace Hoper", json!({"last": "Hopper", "displayName": "Admiral Hopper"})), "Admiral Hopper");
    // With all its names taken away ("Acme Support" was never a first and a last name), it is what is left.
    assert_eq!(shown("Grace Hoper", json!({"first": "", "last": ""})), "Grace Hoper");
    // Another change leaves it as it is.
    assert_eq!(shown(" Grace Hoper", json!({"notes": "Compilers"})), " Grace Hoper");
}

#[test]
fn a_contact_without_a_full_name_gets_none() {
    assert_eq!(edited("Grace", "", "Hoper", "", json!({"last": "Hopper"})), (String::new(), "Grace Hopper".to_string()));
    assert_eq!(edited("", "", "", "", json!({"last": "Hopper"})), (String::new(), "Hopper".to_string()));
}
