// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Mail moved out of a folder that the server then deleted, as when an owner sorts a mailbox
//! anew: the listing that no longer has the folder comes before the delta of the folder the mail
//! went to, and the mail is the same message there, not new mail to download again.

use mailcraft_model::sync::{GraphFolder, GraphMailResult, GraphMessage, MessagePage, ServerMessage};
use mailcraft_model::{Body, FolderKind, Message};
use serde_json::json;

use super::*;

const ACCOUNT_EMAIL: &str = "owner@example.org";

fn take(s: &mut Session, account: Id, mut result: GraphMailResult) -> Value {
    result.account = account;
    result.email = ACCOUNT_EMAIL.into();
    apply_graph_mail(s, result).unwrap()
}

fn folder(id: &str, name: &str, kind: FolderKind) -> GraphFolder {
    GraphFolder { id: id.into(), name: name.into(), kind, ..Default::default() }
}

fn listing(folders: Vec<GraphFolder>) -> GraphMailResult {
    GraphMailResult { listing: Some(FolderListing { folders, complete: true }), partial: true, ..Default::default() }
}

/// A Microsoft account with an Inbox, an Archive and the owner's "Projects"; in Projects one
/// message fetched whole and flagged, and one only its headers. Its id, and those of the two.
fn session() -> (Session, Id, Id, Id) {
    let mut s = Session::empty();
    let account = s.run("account.add", &json!({"email": ACCOUNT_EMAIL, "kind": "microsoft"})).unwrap()["id"].as_u64().unwrap();
    take(
        &mut s,
        account,
        listing(vec![
            folder("in", "Inbox", FolderKind::Inbox),
            folder("ar", "Archive", FolderKind::Archive),
            folder("pr", "Projects", FolderKind::Custom),
        ]),
    );
    let projects = s.mailbox.folder_by_server(account, "pr").unwrap();
    let server = |id: &str| Some(ServerMessage { id: id.into(), folder: "pr".into(), read: true, ..Default::default() });
    let whole = s
        .mailbox
        .add_message(Message {
            account,
            folder: projects,
            subject: "Plans".into(),
            message_id: "plans@example.org".into(),
            body: Body { text: "The whole text, fetched once.".into(), html: None },
            read: true,
            server: server("m1"),
            ..Default::default()
        })
        .unwrap();
    let headers = s
        .mailbox
        .add_message(Message {
            account,
            folder: projects,
            subject: "Minutes".into(),
            read: true,
            unfetched: true,
            server: server("m2"),
            ..Default::default()
        })
        .unwrap();
    (s, account, whole, headers)
}

/// The server's word on a message it now has in `folder`.
fn there(id: &str, folder: &str, subject: &str) -> GraphMessage {
    GraphMessage {
        server: ServerMessage { id: id.into(), folder: folder.into(), read: true, ..Default::default() },
        subject: subject.into(),
        ..Default::default()
    }
}

#[test]
fn mail_moved_out_of_a_folder_the_server_then_deleted_is_the_same_message_in_its_new_folder() {
    let (mut s, account, whole, headers) = session();
    let archive = s.mailbox.folder_by_server(account, "ar").unwrap();
    // A change of the owner's not yet sent up: the server's word doesn't undo it.
    s.mailbox.message_mut(whole).unwrap().flag = mailcraft_model::FlagStatus::Flagged;
    // Projects is gone from the listing: the folder goes at once.
    take(&mut s, account, listing(vec![folder("in", "Inbox", FolderKind::Inbox), folder("ar", "Archive", FolderKind::Archive)]));
    assert!(s.mailbox.folder_by_server(account, "pr").is_none());
    // Then the Archive's delta brings both, under the ids they always had (Graph's immutable ids).
    let page = MessagePage { folder: "ar".into(), messages: vec![there("m1", "ar", "Plans"), there("m2", "ar", "Minutes")], ..Default::default() };
    let answer = take(&mut s, account, GraphMailResult { pages: vec![page], partial: true, ..Default::default() });
    assert_eq!(answer["new"], 0, "{answer}");
    let m = s.mailbox.message(whole).expect("the same message, by the id it had here");
    assert_eq!(m.folder, archive);
    assert_eq!(m.body.text, "The whole text, fetched once.");
    assert!(!m.unfetched, "what was fetched of it stays: it isn't downloaded again");
    assert_eq!(m.flag, mailcraft_model::FlagStatus::Flagged);
    assert_eq!(m.server.as_ref().map(|s| s.folder.as_str()), Some("ar"));
    assert_eq!(s.mailbox.message(headers).map(|m| m.folder), Some(archive));
    assert_eq!(s.mailbox.messages.values().filter(|m| m.account == account).count(), 2, "no second copy");
    // The run ends: nothing is left waiting, and both stay.
    take(&mut s, account, GraphMailResult { whole: true, ..Default::default() });
    assert!(s.mailbox.gone_with_folders.is_empty());
    assert!(s.mailbox.message(whole).is_some() && s.mailbox.message(headers).is_some());
}

#[test]
fn mail_of_a_deleted_folder_seen_nowhere_else_goes_once_every_folder_was_read() {
    let (mut s, account, whole, headers) = session();
    take(&mut s, account, listing(vec![folder("in", "Inbox", FolderKind::Inbox), folder("ar", "Archive", FolderKind::Archive)]));
    // Not in any folder meanwhile, and none of it in the mailbox's own folders.
    assert!(s.mailbox.message(whole).is_none() && s.mailbox.message(headers).is_none());
    // Only one of them turns up in another folder.
    let page = MessagePage { folder: "ar".into(), messages: vec![there("m2", "ar", "Minutes")], ..Default::default() };
    take(&mut s, account, GraphMailResult { pages: vec![page], partial: true, ..Default::default() });
    let answer = take(&mut s, account, GraphMailResult { whole: true, ..Default::default() });
    assert_eq!(answer["removedMessages"], 1, "{answer}");
    assert!(s.mailbox.gone_with_folders.is_empty());
    // A message the server brings later under that id is new mail, not the one deleted.
    let page = MessagePage { folder: "ar".into(), messages: vec![there("m1", "ar", "Plans")], ..Default::default() };
    take(&mut s, account, GraphMailResult { pages: vec![page], partial: true, ..Default::default() });
    let again: Vec<&Message> = s.mailbox.messages.values().filter(|m| m.subject == "Plans").map(|m| m.as_ref()).collect();
    assert_eq!(again.len(), 1);
    assert!(again[0].id != whole && again[0].unfetched);
}

#[test]
fn what_was_set_aside_goes_with_its_account() {
    let (mut s, account, ..) = session();
    take(&mut s, account, listing(vec![folder("in", "Inbox", FolderKind::Inbox)]));
    assert_eq!(s.mailbox.gone_with_folders.len(), 2);
    s.run("account.remove", &json!({"id": account})).unwrap();
    assert!(s.mailbox.gone_with_folders.is_empty());
}
