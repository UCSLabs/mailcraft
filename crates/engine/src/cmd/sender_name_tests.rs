// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A contact made of a sender has the sender's first and last name the right way round (#3675).

use mailcraft_model::{Address, FolderKind, Id, Message};
use serde_json::json;

use super::sender_name::first_and_last;
use crate::Session;

/// Wednesday 2026-10-14 16:10 UTC.
const NOW: i64 = 1_791_993_600 + 600;

#[test]
fn a_comma_says_which_name_is_the_last_name() {
    for (shown, first, last) in [
        ("Smith, John", "John", "Smith"),
        ("SMITH,JOHN", "JOHN", "SMITH"),
        ("O'Brien-Lee, Pat", "Pat", "O'Brien-Lee"),
        ("van der Berg, Anna Maria", "Anna Maria", "van der Berg"),
        ("Smith Jr., John A.", "John A.", "Smith Jr."),
        ("Smith, John (Sales)", "John (Sales)", "Smith"),
        ("Smith, John Jr.", "John Jr.", "Smith"),
        ("Smith, S. A.", "S. A.", "Smith"),
        ("Smith, J.R.", "J.R.", "Smith"),
        ("Smith, A.B.", "A.B.", "Smith"),
        ("Kim, Se Hun", "Se Hun", "Kim"),
        ("Kim, Se H.", "Se H.", "Kim"),
        ("Müller, Jürgen", "Jürgen", "Müller"),
        // First name first, or only one name.
        ("Robin Vale", "Robin", "Vale"),
        ("Anna Maria van Berg", "Anna Maria van", "Berg"),
        ("Robin", "Robin", ""),
        ("", "", ""),
        // A comma that isn't between a last and a first name.
        ("Acme, Inc.", "Acme,", "Inc."),
        ("Acme Tools, Pty Ltd", "Acme Tools, Pty", "Ltd"),
        ("Acme, Co. Ltd.", "Acme, Co.", "Ltd."),
        ("Acme, Pty.Ltd.", "Acme,", "Pty.Ltd."),
        ("Acme, S.A.", "Acme,", "S.A."),
        ("Acme, s.r.o.", "Acme,", "s.r.o."),
        ("Acme, & Co", "Acme, &", "Co"),
        ("Ann Lee, Ph.D.", "Ann Lee,", "Ph.D."),
        ("Ann Lee, Ph. D.", "Ann Lee, Ph.", "D."),
        ("Ann Lee, Ph. D. MBA", "Ann Lee, Ph. D.", "MBA"),
        ("Ann Lee, MD PhD", "Ann Lee, MD", "PhD"),
        ("Ann Lee, PhD, MBA", "Ann Lee, PhD,", "MBA"),
        ("John Smith, Jr.", "John Smith,", "Jr."),
        ("Office of the Registrar, Example University", "Office of the Registrar, Example", "University"),
        ("Room 5, Annex", "Room 5,", "Annex"),
        ("Smith,", "Smith,", ""),
        (", John", ",", "John"),
        ("Smith, .", "Smith,", "."),
        (",", ",", ""),
    ] {
        assert_eq!(first_and_last(shown), (first.to_string(), last.to_string()), "{shown:?}");
    }
}

/// By Add Sender to Contacts, and by a message dropped on People.
#[test]
fn a_sender_shown_last_name_first_is_added_the_right_way_round() {
    let mut s = Session::at(crate::sample::mailbox(NOW, 0), NOW, 0);
    let account = s.mailbox.accounts[0].id;
    let folder = s.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    let from = Address::new("Smith, John", "john.smith@example.org");
    let id: Id = s.mailbox.add_message(Message { account, folder, subject: "Hello".into(), from, ..Default::default() }).unwrap();

    let dropped = s.run("mail.itemFromMessage", &json!({"id": id, "as": "contact"})).unwrap();
    assert_eq!(dropped, json!({"first": "John", "last": "Smith", "email": "john.smith@example.org"}));

    let made = s.run("people.fromMessage", &json!({"id": id})).unwrap()["id"].as_u64().unwrap();
    let contact = s.mailbox.contact(made).unwrap();
    assert_eq!((contact.name(), contact.file_as()), ("John Smith".into(), "Smith, John".into()));
}
