// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Whom a scheduling row names (#1263).

use mailcraft_engine::Session;
use mailcraft_model::contact_sync::{ContactFolder, FolderOwner};
use mailcraft_model::{Address, Contact, Labeled, Origin};

use super::name_of;
use crate::{MailApp, Services};

/// Others may name whom they like in a public folder's address book: a row doesn't show their name
/// for an address (CodeRabbit on #3243).
#[test]
fn a_row_is_not_named_from_a_public_book() {
    let now = 1_791_993_600;
    let mut app = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(now, 0), now, 0), Services::default());
    let mailbox = &mut app.session.mailbox;
    let account = mailbox.accounts[0].id;
    mailbox.contact_folders.push(ContactFolder { id: 9_000, account, remote: "pf-1".into(), owner: FolderOwner::Public, ..Default::default() });
    let mut contact = Contact {
        display_name: "Head Office".into(),
        emails: vec![Labeled::new("work", "zelda@outside.example")],
        folder: 9_000,
        origin: Origin { account, id: "c-1".into(), ..Default::default() },
        ..Default::default()
    };
    mailbox.add_contact(contact.clone());
    let who = Address::new("", "zelda@outside.example");
    assert_eq!(name_of(&app, &who, true), "zelda@outside.example");
    (contact.display_name, contact.folder, contact.origin) = ("Zelda".into(), 0, Default::default());
    app.session.mailbox.add_contact(contact);
    assert_eq!(name_of(&app, &who, true), "Zelda");
}
