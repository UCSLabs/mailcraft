// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A large message of an Exchange server account, fetched whole (#2997): one of up to
//! [`MAX_EWS_MESSAGE`] (150 MiB, Exchange Online's own limit) is taken in with its attachments; a
//! larger one is refused and remembered as too large to download, never promised with the next
//! Send/Receive.

use mailcraft_model::sync::{EwsFolderDeltas, EwsMessagePage, GraphFetched, GraphFolder, GraphMessage, MAX_EWS_MESSAGE, ServerMessage};
use mailcraft_model::{Address, Message};

use super::*;

const ME: &str = "ada@example.org";
const URL: &str = "https://exchange.example.org/EWS/Exchange.asmx";

/// A session with an Exchange server account that keeps all its mail whole, whose Inbox holds
/// "Holiday photos" (server id `A1`), of which only the headers are here.
fn session() -> (Session, Id) {
    let mut s = Session::empty();
    let account = s.run("account.add", &json!({"email": ME, "kind": "exchange", "ews": {"url": URL}})).unwrap()["id"].as_u64().unwrap();
    s.run("account.edit", &json!({"id": account, "keepOffline": "all"})).unwrap();
    let piece = || EwsMailResult { account, email: ME.into(), url: URL.into(), partial: true, ..Default::default() };
    let inbox = GraphFolder { id: "F1".into(), name: "Inbox".into(), kind: FolderKind::Inbox, ..Default::default() };
    let deltas = EwsFolderDeltas { changed: vec![inbox], afresh: true, ..Default::default() };
    apply_ews_mail(&mut s, EwsMailResult { folders: Some(deltas), hierarchy: "HIER-1".into(), ..piece() }).unwrap();
    let mail = GraphMessage {
        server: ServerMessage { id: "A1".into(), size: 4 << 20, change_key: "CK1".into(), ..Default::default() },
        message_id: "A1@example.org".into(),
        subject: "Holiday photos".into(),
        from: Address::new("Zoe Park", "zoe@example.org"),
        to: vec![Address::new("Ada", ME)],
        sent: 1_000,
        received: 1_060,
        ..Default::default()
    };
    let page = EwsMessagePage { folder: "F1".into(), messages: vec![mail], afresh: true, last: true, state: "S-1".into(), ..Default::default() };
    apply_ews_mail(&mut s, EwsMailResult { pages: vec![page], ..piece() }).unwrap();
    assert!(message(&s, account).unfetched);
    (s, account)
}

fn message(s: &Session, account: Id) -> &Message {
    s.mailbox.messages.values().map(|m| &**m).find(|m| m.account == account && m.subject == "Holiday photos").unwrap()
}

/// A message with a file attached whose base64 runs to `lines` lines of 76 characters (57 bytes
/// each), and the size of the file.
fn with_photos(lines: usize) -> (Vec<u8>, usize) {
    let mut mime = b"From: Zoe Park <zoe@example.org>\r\nTo: Ada <ada@example.org>\r\nSubject: Holiday photos\r\n\
Message-ID: <A1@example.org>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"b1\"\r\n\r\n\
--b1\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nThe photos from the trip.\r\n\
--b1\r\nContent-Type: application/zip; name=\"photos.zip\"\r\nContent-Disposition: attachment; filename=\"photos.zip\"\r\n\
Content-Transfer-Encoding: base64\r\n\r\n"
        .to_vec();
    let line = [b'A'; 76];
    mime.reserve(lines * 78 + 16);
    for _ in 0..lines {
        mime.extend_from_slice(&line);
        mime.extend_from_slice(b"\r\n");
    }
    mime.extend_from_slice(b"--b1--\r\n");
    (mime, lines * 57)
}

fn fetched(account: Id, mime: Vec<u8>) -> GraphFetchResult {
    GraphFetchResult { account, email: ME.into(), fetched: vec![GraphFetched { id: "A1".into(), mime }], ..Default::default() }
}

#[test]
fn a_message_past_the_old_fifty_mebibytes_is_taken_in_whole_with_its_attachment() {
    let (mut s, account) = session();
    let (mime, file) = with_photos((60 << 20) / 78);
    assert!(mime.len() > 50 << 20 && mime.len() <= MAX_EWS_MESSAGE, "{}", mime.len());
    let said = apply_ews_fetch(&mut s, fetched(account, mime)).unwrap();
    assert_eq!((said["fetched"].clone(), said["failed"].clone()), (json!(1), json!(0)), "{said}");
    let m = message(&s, account);
    assert!(!m.unfetched);
    assert_eq!(m.attachments.iter().map(|a| (a.name.as_str(), a.size())).collect::<Vec<_>>(), [("photos.zip", file)]);
    assert!(!s.too_large_to_download(m));
}

#[test]
fn a_message_past_150_mebibytes_is_too_large_to_download_not_waiting_for_the_next_send_receive() {
    let (mut s, account) = session();
    let (mut mime, _) = with_photos(1);
    mime.resize(MAX_EWS_MESSAGE + 1, b'A');
    let said = apply_ews_fetch(&mut s, fetched(account, mime)).unwrap();
    assert_eq!((said["fetched"].clone(), said["failed"].clone()), (json!(0), json!(1)), "{said}");
    let m = message(&s, account);
    assert!(m.unfetched, "nothing of it was taken");
    assert!(s.too_large_to_download(m), "refused for its size, yet promised with the next Send/Receive");
    // (An empty one is refused, but no matter of its size.)
    let (mut s, account) = session();
    apply_ews_fetch(&mut s, fetched(account, Vec::new())).unwrap();
    assert!(!s.too_large_to_download(message(&s, account)));
}

#[test]
fn a_fetch_is_asked_with_the_size_each_message_was_listed_at() {
    // (Listed within what the account downloads in full in the background.)
    let (s, account) = session();
    let id = message(&s, account).id;
    for request in [ews_fetch_request(&s, account, None, 10).unwrap(), ews_fetch_request(&s, account, Some(id), 10).unwrap()] {
        assert_eq!((request.ids, request.sizes), (vec!["A1".to_owned()], vec![4 << 20]));
    }
}

#[test]
fn the_size_asked_with_is_of_the_message_picked_not_searched_for_in_the_mailbox() {
    // (Two messages with one server id, as a mailbox file may say, listed at different sizes: a
    // search by that id, through every message for each one opened, finds the last for both.)
    let (mut s, account) = session();
    let first = message(&s, account).id;
    let mut other = message(&s, account).clone();
    other.received += 60;
    if let Some(server) = other.server.as_mut() {
        server.size = 1 << 20;
    }
    let second = s.mailbox.add_message(other).unwrap();
    assert!(second > first);
    let sizes = |message| ews_fetch_request(&s, account, message, 10).unwrap().sizes;
    assert_eq!((sizes(Some(first)), sizes(Some(second))), (vec![4 << 20], vec![1 << 20]));
    assert_eq!(sizes(None), [1 << 20, 4 << 20], "the background's too, the newest first");
}
