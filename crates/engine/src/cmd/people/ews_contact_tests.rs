// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Contacts an Exchange server keeps (#962): a change is written down as the fields the owner
//! changed, with the server's mark of the version it changed; a folder that can only be read is
//! refused before anything changes here.

use mailcraft_model::contact_sync::{ContactChangeKind, ContactField, FolderOwner, RemoteContactFolder};
use mailcraft_model::remote::{ContactsDownload, RemoteContact};
use mailcraft_model::{Id, Labeled};
use serde_json::{Value, json};

use crate::Session;

const NOW: i64 = 1_790_000_000;
const EMAIL: &str = "ada@example.org";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.run(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn add_account(s: &mut Session) -> Id {
    run(s, "account.add", json!({"email": EMAIL, "kind": "exchange", "ews": {"url": "https://mail.example.org/EWS/Exchange.asmx"}}))["id"]
        .as_u64()
        .unwrap()
}

fn person(id: &str, first: &str) -> RemoteContact {
    RemoteContact {
        id: id.into(),
        change_key: format!("ck-{id}-1"),
        first: first.into(),
        emails: vec![Labeled::new("work", format!("{}@example.org", first.to_lowercase()))],
        ..Default::default()
    }
}

fn folder(id: &str, owner: FolderOwner, writable: bool) -> RemoteContactFolder {
    RemoteContactFolder { id: id.into(), name: "Contacts".into(), owner, writable, ..Default::default() }
}

fn apply(s: &mut Session, account: Id, contacts: Vec<RemoteContact>, folder: RemoteContactFolder) {
    let download =
        ContactsDownload { account, email: EMAIL.into(), complete: true, contacts, folder: Some(folder), read_at: NOW, ..Default::default() };
    run(s, "sync.applyContacts", json!({"download": download}));
}

fn called(s: &Session, first: &str) -> Id {
    s.mailbox.contacts.values().find(|c| c.first == first).map(|c| c.id).unwrap_or_else(|| panic!("no {first}"))
}

#[test]
fn an_edit_of_an_exchange_contact_waits_as_the_fields_the_owner_changed() {
    let mut s = crate::Session::at(crate::sample::mailbox(NOW, 0), NOW, 0);
    let account = add_account(&mut s);
    apply(&mut s, account, vec![person("c-bo", "Bo")], folder("", FolderOwner::Own, true));
    let bo = called(&s, "Bo");
    run(&mut s, "people.edit", json!({"id": bo, "last": "Marsh"}));
    let notes: Vec<_> = s.mailbox.contact_changes.iter().map(|c| (c.kind, c.fields.iter().copied().collect::<Vec<_>>())).collect();
    assert_eq!(notes, [(ContactChangeKind::Change, vec![ContactField::Last])]);
    let sent = run(&mut s, "sync.contactChanges", json!({"account": account}));
    // the op carries the mark the server handed with the contact, and names the main folder
    assert_eq!(sent["ops"][0]["kind"], "change");
    assert_eq!(sent["ops"][0]["fields"], json!(["last"]));
    assert_eq!(sent["ops"][0]["values"]["changeKey"], "ck-c-bo-1");
    assert!(sent["ops"][0].get("folder").is_none_or(Value::is_null), "{}", sent["ops"][0]);
}

#[test]
fn a_contact_of_a_read_only_exchange_folder_is_refused_before_anything_changes() {
    let mut s = crate::Session::at(crate::sample::mailbox(NOW, 0), NOW, 0);
    let account = add_account(&mut s);
    apply(&mut s, account, vec![person("c-bo", "Bo")], folder("", FolderOwner::Own, false));
    let bo = called(&s, "Bo");
    assert!(s.run("people.edit", &json!({"id": bo, "first": "Changed"})).is_err());
    assert!(s.run("people.delete", &json!({"id": bo})).is_err());
    assert_eq!(s.mailbox.contact(bo).unwrap().first, "Bo");
    assert!(s.mailbox.contact_changes.is_empty(), "a refused contact leaves no note");
}

#[test]
fn a_change_to_a_shared_book_names_the_person_and_the_folder() {
    let mut s = crate::Session::at(crate::sample::mailbox(NOW, 0), NOW, 0);
    let account = add_account(&mut s);
    let owner = FolderOwner::Person("bo@example.org".into());
    apply(&mut s, account, vec![person("c-cy", "Cy")], folder("sub-1", owner.clone(), true));
    let cy = called(&s, "Cy");
    run(&mut s, "people.edit", json!({"id": cy, "company": "Example Ltd"}));
    let sent = run(&mut s, "sync.contactChanges", json!({"account": account}));
    assert_eq!(sent["ops"][0]["folder"], "sub-1");
    assert_eq!(sent["ops"][0]["owner"], json!({"person": "bo@example.org"}));
}
