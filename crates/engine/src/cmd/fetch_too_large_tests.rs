// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What the session remembers of a message its server wouldn't give whole for its size (#2997):
//! only while it is so, of this mailbox, and wherever the message has been moved to since.

use mailcraft_model::sync::{FolderDelta, FolderListing, GraphFetchResult, GraphFetched, GraphFolder, GraphMailResult, GraphMessage, MessagePage};
use mailcraft_model::sync::{ServerMessage, SyncResult};
use mailcraft_model::{FolderKind, Id, Mailbox};
use serde_json::json;

use crate::Session;
use crate::cmd::account::apply_sync;
use crate::cmd::graph_mail::{apply_graph_fetch, apply_graph_mail};

const NOW: i64 = 1_791_993_600;

/// A session with a Microsoft account whose Inbox holds "Holiday photos" (server id `R1`), of
/// which only the headers are here: the session, the account and the message.
fn session() -> (Session, Id, Id) {
    let mut s = Session::at(Mailbox::with_local_account("", ""), NOW, 0);
    let ms = s.run("account.add", &json!({"email": "ada@example.org", "kind": "microsoft"})).unwrap()["id"].as_u64().unwrap();
    let inbox = GraphFolder { id: "in".into(), name: "Inbox".into(), kind: FolderKind::Inbox, ..Default::default() };
    let listing = Some(FolderListing { folders: vec![inbox], complete: true });
    apply_graph_mail(&mut s, GraphMailResult { account: ms, listing, ..Default::default() }).unwrap();
    let there = GraphMessage {
        server: ServerMessage { id: "R1".into(), folder: "in".into(), ..Default::default() },
        subject: "Holiday photos".into(),
        ..Default::default()
    };
    let page = MessagePage { folder: "in".into(), messages: vec![there], ..Default::default() };
    apply_graph_mail(&mut s, GraphMailResult { account: ms, pages: vec![page], partial: true, ..Default::default() }).unwrap();
    let id = s.mailbox.messages.values().find(|m| m.subject == "Holiday photos").unwrap().id;
    assert!(s.mailbox.message(id).unwrap().unfetched);
    (s, ms, id)
}

/// The server refused `R1` for its size.
fn refused(s: &mut Session, ms: Id) {
    let ids = vec!["R1".to_owned()];
    apply_graph_fetch(s, GraphFetchResult { account: ms, failed: ids.clone(), too_large: ids, ..Default::default() }).unwrap();
}

fn too_large(s: &Session, id: Id) -> bool {
    s.too_large_to_download(s.mailbox.message(id).unwrap())
}

#[test]
fn another_mailbox_starts_with_nothing_refused_for_its_size() {
    let (mut s, ms, id) = session();
    refused(&mut s, ms);
    assert!(too_large(&s, id));
    // The same ids, but another mailbox (here the same file read again as another one).
    let other = s.mailbox.clone();
    s.replace_mailbox(other, None);
    assert!(!too_large(&s, id), "the old mailbox's refusal carried over");
}

#[test]
fn another_mailbox_has_nothing_passed_over_by_the_background() {
    let (mut s, ms, _) = session();
    refused(&mut s, ms);
    assert!(!s.graph_unfetchable.is_empty());
    let other = s.mailbox.clone();
    s.replace_mailbox(other, None);
    assert!(s.graph_unfetchable.is_empty(), "the old mailbox's refused messages are still passed over in the new one");
}

#[test]
fn a_message_downloaded_after_all_is_too_large_no_longer() {
    let (mut s, ms, id) = session();
    refused(&mut s, ms);
    assert!(too_large(&s, id));
    let mime = b"Subject: Holiday photos\r\n\r\nThe photos.\r\n".to_vec();
    apply_graph_fetch(&mut s, GraphFetchResult { account: ms, fetched: vec![GraphFetched { id: "R1".into(), mime }], ..Default::default() }).unwrap();
    assert!(!s.mailbox.message(id).unwrap().unfetched);
    assert!(!too_large(&s, id), "its refusal outlived its download");
    // Refused again later: said again.
    refused(&mut s, ms);
    assert!(too_large(&s, id));
}

#[test]
fn a_refused_message_moved_into_an_imap_folder_is_still_said_to_be_too_large() {
    let (mut s, ms, id) = session();
    let servers = json!({"email": "avery@mail.example", "incoming": {"host": "imap.mail.example"}, "outgoing": {"host": "smtp.mail.example"}});
    let imap = s.run("account.add", &servers).unwrap()["id"].as_u64().unwrap();
    let inbox = FolderDelta { remote: "INBOX".into(), kind: FolderKind::Inbox, uid_validity: 7, ..Default::default() };
    apply_sync(&mut s, SyncResult { account: imap, folders: vec![inbox], ..Default::default() }).unwrap();
    refused(&mut s, ms);
    let there = s.mailbox.folder_of_kind(imap, FolderKind::Inbox).unwrap();
    s.run("mail.move", &json!({"ids": [id], "folder": there})).unwrap();
    let m = s.mailbox.message(id).unwrap();
    assert!(m.account == imap && m.server.is_none() && m.unfetched, "moved, still only its headers");
    assert!(m.moving_out.as_ref().is_some_and(|out| out.account == ms && out.id == "R1"));
    assert!(too_large(&s, id), "its old server still has it, and still won't give it whole");
}

#[test]
fn only_what_was_refused_is_remembered_as_too_large_and_no_more_than_a_thousand() {
    let (mut s, ms, id) = session();
    // A host's answer of any length: too large but not refused is no refusal.
    let failed: Vec<String> = (0..5_000).map(|n| format!("F{n}")).collect();
    let mut too: Vec<String> = (0..5_000).map(|n| format!("F{}", n * 2)).collect();
    too.push("R1".into());
    apply_graph_fetch(&mut s, GraphFetchResult { account: ms, failed, too_large: too, ..Default::default() }).unwrap();
    assert!(!too_large(&s, id), "R1 was not among those refused");
    assert_eq!(s.fetch_too_large.len(), 1_000);
    assert!(
        s.fetch_too_large
            .iter()
            .all(|(account, server)| *account == ms && server.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()).is_some_and(|n| n % 2 == 0))
    );
}
