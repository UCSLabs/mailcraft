// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A message an Exchange server account sent stays in its Sent Items here, in its conversation, from
//! the moment the server took it; the copy the server files comes down runs later and is taken for
//! it, never a second one. (Before, the message was forgotten when it went and its copy was in no
//! list, and in no conversation, for the two or three runs it took to come down.)

use mailcraft_model::sync::{EwsMailResult, EwsMessagePage, GraphMessage, SendDone, SendOutcome, ServerMessage};
use mailcraft_model::{Address, FolderKind, Id};
use serde_json::json;

use super::up_tests::{piece, setup, took};
use super::{apply_ews_mail, ews_mail_request};
use crate::Session;

/// A reply to `original`, sent: its id and the run that offers it.
fn reply(s: &mut Session, account: Id, original: Id) -> Id {
    s.run("mail.reply", &json!({"id": original})).unwrap();
    s.run("compose.set", &json!({"body": "Here is the list."})).unwrap();
    let id = s.run("compose.send", &json!({})).unwrap()["id"].as_u64().unwrap();
    assert!(ews_mail_request(s, account, false).unwrap().sends.iter().any(|send| send.message == id), "it waits in the Outbox to be sent");
    id
}

fn went(s: &mut Session, account: Id, message: Id) {
    let done = SendDone { message, outcome: SendOutcome::Sent, ..Default::default() };
    took(s, account, EwsMailResult { sent: vec![done], partial: true, ..piece(account) });
}

#[test]
fn a_reply_that_went_stays_in_sent_items_and_in_its_conversation_while_the_servers_copy_is_to_come() {
    let (mut s, account, original, _) = setup();
    let id = reply(&mut s, account, original);
    went(&mut s, account, id);

    let sent = s.mailbox.folder_of_kind(account, FolderKind::Sent).unwrap();
    let m = s.mailbox.message(id).expect("the message that went is not forgotten");
    assert_eq!((m.folder, m.account, m.read, m.draft), (sent, account, true, false), "in Sent Items, as what was sent");
    assert!(m.server.is_none() && m.held.is_empty() && !m.sending);
    // Sent: not offered to the server again.
    assert!(ews_mail_request(&s, account, false).unwrap().sends.is_empty());
    // The original says it was answered, and the conversation holds both.
    assert!(s.mailbox.message(original).unwrap().answered);
    let conversation = s.run("mail.get", &json!({"id": original})).unwrap()["conversation"].clone();
    assert!(conversation.as_array().is_some_and(|c| c.iter().any(|x| x.as_u64() == Some(id)) && c.len() == 2), "{conversation}");
}

#[test]
fn the_servers_copy_of_a_sent_reply_is_taken_for_the_message_kept_not_added_beside_it() {
    let (mut s, account, original, _) = setup();
    let id = reply(&mut s, account, original);
    let message_id = s.mailbox.message(id).unwrap().message_id.clone();
    assert!(!message_id.is_empty());
    went(&mut s, account, id);

    // A later run lists the copy the server filed in Sent Items: same Message-ID, an id of its own.
    let copy = GraphMessage {
        server: ServerMessage { id: "S1".into(), folder: "F2".into(), change_key: "CK".into(), ..Default::default() },
        message_id: message_id.clone(),
        subject: s.mailbox.message(id).unwrap().subject.clone(),
        from: Address::new("Ada", "ada@example.org"),
        to: vec![Address::new("Zoe", "zoe@example.org")],
        sent: 2_000,
        received: 2_000,
        ..Default::default()
    };
    let page = EwsMessagePage { folder: "F2".into(), messages: vec![copy], afresh: true, last: true, state: "S1".into(), ..Default::default() };
    apply_ews_mail(&mut s, EwsMailResult { pages: vec![page], partial: true, ..piece(account) }).unwrap();

    let same: Vec<_> = s.mailbox.messages.values().filter(|m| m.message_id == message_id).collect();
    assert_eq!(same.len(), 1, "one message, not the kept one and the server's");
    assert_eq!(same[0].id, id, "the one kept here");
    assert_eq!(same[0].server.as_ref().map(|server| server.id.as_str()), Some("S1"), "now the server's by its id");
    assert!(!same[0].draft);
}

/// The page that lists the copy the server filed in Sent Items for `id`.
fn copy_listed(s: &mut Session, account: Id, id: Id) {
    let kept = s.mailbox.message(id).unwrap();
    let copy = GraphMessage {
        server: ServerMessage { id: "S1".into(), folder: "F2".into(), change_key: "CK".into(), ..Default::default() },
        message_id: kept.message_id.clone(),
        subject: kept.subject.clone(),
        from: Address::new("Ada", "ada@example.org"),
        to: vec![Address::new("Zoe", "zoe@example.org")],
        sent: 2_000,
        received: 2_000,
        ..Default::default()
    };
    let page = EwsMessagePage { folder: "F2".into(), messages: vec![copy], afresh: true, last: true, state: "S1".into(), ..Default::default() };
    apply_ews_mail(s, EwsMailResult { pages: vec![page], partial: true, ..piece(account) }).unwrap();
}

#[test]
fn a_message_moved_out_of_sent_items_before_the_servers_copy_is_listed_is_still_the_one_it_is_taken_for() {
    let (mut s, account, original, _) = setup();
    let id = reply(&mut s, account, original);
    let message_id = s.mailbox.message(id).unwrap().message_id.clone();
    went(&mut s, account, id);

    // The owner moves it elsewhere (a move clears `sent_here`), then the copy is listed.
    let elsewhere = s.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    {
        let m = s.mailbox.message_mut(id).unwrap();
        (m.folder, m.sent_here) = (elsewhere, false);
    }
    copy_listed(&mut s, account, id);

    let same: Vec<_> = s.mailbox.messages.values().filter(|m| m.message_id == message_id).collect();
    assert_eq!(same.len(), 1, "no second message in Sent Items, no local-only one left behind");
    assert_eq!((same[0].id, same[0].folder), (id, elsewhere), "the one moved, where it was put");
    assert_eq!(same[0].server.as_ref().map(|server| server.id.as_str()), Some("S1"));
}

#[test]
fn a_reply_sent_signed_is_not_kept_here_in_the_clear() {
    use mailcraft_model::digital_signature::SignatureFormat;
    use mailcraft_model::signing::SigningKey;
    let (mut s, account, original, _) = setup();
    let id = reply(&mut s, account, original);
    s.mailbox.message_mut(id).unwrap().sign_with =
        Some(SigningKey { format: SignatureFormat::Smime, fingerprint: "AB".repeat(32), label: String::new() });
    went(&mut s, account, id);

    // Forgotten, as before: the server's copy (the protected one) comes down as the message sent.
    assert!(s.mailbox.message(id).is_none(), "the clear text is not kept");
}

#[test]
fn a_reply_the_server_has_not_taken_waits_in_the_outbox_and_is_offered_again() {
    let (mut s, account, original, _) = setup();
    let id = reply(&mut s, account, original);
    // A run that couldn't reach the server answered nothing: the message is where it was, and goes
    // with the next run.
    took(&mut s, account, EwsMailResult { partial: true, ..piece(account) });
    let outbox = s.mailbox.folder_of_kind(account, FolderKind::Outbox).unwrap();
    assert_eq!(s.mailbox.message(id).unwrap().folder, outbox);
    assert!(ews_mail_request(&s, account, false).unwrap().sends.iter().any(|send| send.message == id));
}
