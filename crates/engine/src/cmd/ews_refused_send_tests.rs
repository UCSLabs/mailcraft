// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A send an Exchange server turns away (Send As denied) may leave what it was given in its
//! Drafts. That copy, listed, is the message held in the Outbox, taken by its Message-ID: never a
//! second message beside it, in Drafts, that the owner finds again in Outlook as a stuck draft.

use mailcraft_model::sync::{EwsMailResult, EwsMessagePage, GraphMessage, SEND_AS_DENIED, SendDone, SendOutcome, ServerMessage};
use mailcraft_model::{Address, FolderKind, Id};
use serde_json::json;

use super::up_tests::{piece, setup, took};
use super::{apply_ews_mail, ews_mail_request};
use crate::Session;

/// A reply to `original`, queued in the Outbox and offered to a run: its id and Message-ID.
fn queued(s: &mut Session, account: Id, original: Id) -> (Id, String) {
    s.run("mail.reply", &json!({"id": original})).unwrap();
    s.run("compose.set", &json!({"body": "Here is the list."})).unwrap();
    let id = s.run("compose.send", &json!({})).unwrap()["id"].as_u64().unwrap();
    assert!(ews_mail_request(s, account, false).unwrap().sends.iter().any(|send| send.message == id), "it waits in the Outbox to be sent");
    let message_id = s.mailbox.message(id).unwrap().message_id.clone();
    assert!(!message_id.is_empty());
    (id, message_id)
}

/// The run that sent `message` is answered with `outcome`.
fn answered(s: &mut Session, account: Id, message: Id, outcome: SendOutcome) {
    let done = SendDone { message, outcome, ..Default::default() };
    took(s, account, EwsMailResult { sent: vec![done], partial: true, ..piece(account) });
}

fn denied() -> SendOutcome {
    SendOutcome::Held { lost: false, why: SEND_AS_DENIED.to_string() }
}

/// What the server lists in Drafts (`F3`) for `message_id`, under `server_id`.
fn copy_in_drafts(message_id: &str, server_id: &str) -> GraphMessage {
    GraphMessage {
        server: ServerMessage { id: server_id.into(), folder: "F3".into(), change_key: "CK".into(), ..Default::default() },
        message_id: message_id.to_string(),
        subject: "RE: Kickoff".into(),
        from: Address::new("Ada", "ada@example.org"),
        to: vec![Address::new("Zoe", "zoe@example.org")],
        draft: Some(true),
        sent: 2_000,
        received: 2_000,
        ..Default::default()
    }
}

/// A run lists those copies in Drafts, afresh.
fn drafts_listing(s: &mut Session, account: Id, copies: Vec<GraphMessage>) {
    let page = EwsMessagePage { folder: "F3".into(), messages: copies, afresh: true, last: true, state: "S3".into(), ..Default::default() };
    apply_ews_mail(s, EwsMailResult { pages: vec![page], partial: true, ..piece(account) }).unwrap();
}

/// Every message of this mailbox with `message_id`.
fn with_id<'a>(s: &'a Session, message_id: &str) -> Vec<&'a mailcraft_model::Message> {
    s.mailbox.messages.values().map(AsRef::as_ref).filter(|m| m.message_id == message_id).collect()
}

fn in_drafts(s: &Session, account: Id) -> usize {
    let drafts = s.mailbox.folder_of_kind(account, FolderKind::Drafts).unwrap();
    s.mailbox.messages_in(drafts).count()
}

#[test]
fn the_copy_a_server_keeps_in_drafts_of_a_send_it_refused_is_the_message_held_not_a_second_one() {
    let (mut s, account, original, _) = setup();
    let (id, message_id) = queued(&mut s, account, original);
    answered(&mut s, account, id, denied());
    let outbox = s.mailbox.folder_of_kind(account, FolderKind::Outbox).unwrap();
    assert!(!s.mailbox.message(id).unwrap().held.is_empty(), "held, with what the server said");

    drafts_listing(&mut s, account, vec![copy_in_drafts(&message_id, "D1")]);

    let same = with_id(&s, &message_id);
    assert_eq!(same.len(), 1, "one message, not the held one and a draft beside it");
    let m = same[0];
    assert_eq!((m.id, m.folder, m.draft), (id, outbox, false), "the one held in the Outbox");
    assert!(!m.held.is_empty(), "still held");
    assert_eq!(m.server.as_ref().map(|server| server.id.as_str()), Some("D1"), "it knows the server's copy by its id");
    assert_eq!(in_drafts(&s, account), 0, "nothing in Drafts here");

    // Listed afresh again (a listing begun over, which marks what was there gone first): the same
    // message, still in the Outbox, not moved to Drafts where Send Again could not reach it.
    drafts_listing(&mut s, account, vec![copy_in_drafts(&message_id, "D1")]);
    let same = with_id(&s, &message_id);
    assert_eq!(same.len(), 1);
    assert_eq!((same[0].id, same[0].folder), (id, outbox), "still in the Outbox");
    assert!(!same[0].held.is_empty(), "still held");
    assert_eq!(in_drafts(&s, account), 0);
    // And it is still offered when the owner sends it again.
    s.run("mail.sendAgain", &json!({"id": id})).unwrap();
    assert!(ews_mail_request(&s, account, false).unwrap().sends.iter().any(|send| send.message == id));
}

#[test]
fn sent_again_it_goes_naming_the_servers_copy_to_take_away_once_it_has_gone() {
    let (mut s, account, original, _) = setup();
    let (id, message_id) = queued(&mut s, account, original);
    answered(&mut s, account, id, denied());
    drafts_listing(&mut s, account, vec![copy_in_drafts(&message_id, "D1")]);

    // Held, nothing is offered; Send Again puts it back, and it goes as the owner's message (not as
    // mail the server put in the Outbox), naming the copy to take away.
    assert!(ews_mail_request(&s, account, false).unwrap().sends.is_empty());
    s.run("mail.sendAgain", &json!({"id": id})).unwrap();
    let sends = ews_mail_request(&s, account, false).unwrap().sends;
    let send = sends.iter().find(|send| send.message == id).expect("offered again");
    assert_eq!(send.draft.as_ref().map(|draft| draft.id.as_str()), Some("D1"), "the copy in Drafts goes once the send is clear");
    assert!(send.mime.is_some(), "as its MIME, as every message of an Exchange account");
}

#[test]
fn a_second_refused_send_and_its_second_copy_are_still_the_one_message() {
    let (mut s, account, original, _) = setup();
    let (id, message_id) = queued(&mut s, account, original);
    answered(&mut s, account, id, denied());
    drafts_listing(&mut s, account, vec![copy_in_drafts(&message_id, "D1")]);

    // Sent again, refused again: the server keeps another copy, under another id.
    s.run("mail.sendAgain", &json!({"id": id})).unwrap();
    assert!(ews_mail_request(&s, account, false).unwrap().sends.iter().any(|send| send.message == id));
    answered(&mut s, account, id, denied());
    drafts_listing(&mut s, account, vec![copy_in_drafts(&message_id, "D1"), copy_in_drafts(&message_id, "D2")]);

    let same = with_id(&s, &message_id);
    assert_eq!(same.len(), 1, "one message however many copies the server kept");
    assert_eq!(same[0].id, id);
    assert_eq!(same[0].server.as_ref().map(|server| server.id.as_str()), Some("D1"), "the copy it knows");
    assert_eq!(in_drafts(&s, account), 0);
    // Listed once more, the same.
    drafts_listing(&mut s, account, vec![copy_in_drafts(&message_id, "D1"), copy_in_drafts(&message_id, "D2")]);
    assert_eq!(with_id(&s, &message_id).len(), 1);
}

#[test]
fn a_copy_listed_while_the_message_is_being_sent_is_it_too() {
    let (mut s, account, original, _) = setup();
    let (id, message_id) = queued(&mut s, account, original);
    // The run that sends it is under way (marked, as the window does before it hands it over), and
    // another listing of Drafts comes first: the server's copy is the message sent, not a new one.
    s.mailbox.message_mut(id).unwrap().sending = true;
    drafts_listing(&mut s, account, vec![copy_in_drafts(&message_id, "D1")]);
    let same = with_id(&s, &message_id);
    assert_eq!(same.len(), 1);
    assert_eq!(same[0].server.as_ref().map(|server| server.id.as_str()), Some("D1"));
    assert_eq!(in_drafts(&s, account), 0);
    // The answer that came after: held, as before, and nothing doubled.
    answered(&mut s, account, id, denied());
    assert_eq!(with_id(&s, &message_id).len(), 1);
    assert!(!s.mailbox.message(id).unwrap().held.is_empty());
}

#[test]
fn a_copy_listed_during_a_send_that_goes_is_taken_away_though_the_send_did_not_name_it() {
    let (mut s, account, original, _) = setup();
    let (id, message_id) = queued(&mut s, account, original);
    // Refused once, and Drafts not listed since: the message knows no copy yet.
    answered(&mut s, account, id, denied());
    s.run("mail.sendAgain", &json!({"id": id})).unwrap();
    let sends = ews_mail_request(&s, account, false).unwrap().sends;
    assert!(sends.iter().find(|send| send.message == id).is_some_and(|send| send.draft.is_none()), "so the send names no copy");
    // The run is under way; Drafts is listed and the copy is taken for the message.
    s.mailbox.message_mut(id).unwrap().sending = true;
    drafts_listing(&mut s, account, vec![copy_in_drafts(&message_id, "D1")]);
    assert_eq!(s.mailbox.message(id).unwrap().server.as_ref().map(|server| server.id.as_str()), Some("D1"));
    // The send goes (the administrator gave the permission meanwhile): the message is gone from the
    // Outbox, and the copy must not stay in the server's Drafts, to come down as a draft of its own.
    answered(&mut s, account, id, SendOutcome::Sent);
    assert!(s.mailbox.message(id).is_none(), "the message sent is gone from the Outbox");
    assert!(
        s.mailbox.queued.iter().any(|q| matches!(q, mailcraft_model::Queued::DeleteMessage { id, .. } if id == "D1")),
        "the copy the server kept is taken away"
    );
}

#[test]
fn a_send_that_may_have_gone_keeps_one_message_too() {
    let (mut s, account, original, _) = setup();
    let (id, message_id) = queued(&mut s, account, original);
    // The answer was lost: held as "may have been sent", and the server may have kept a copy in Drafts.
    answered(&mut s, account, id, SendOutcome::Held { lost: true, why: String::new() });
    assert!(!s.mailbox.message(id).unwrap().held.is_empty());
    drafts_listing(&mut s, account, vec![copy_in_drafts(&message_id, "D1")]);
    assert_eq!(with_id(&s, &message_id).len(), 1);
    assert_eq!(in_drafts(&s, account), 0);
}

#[test]
fn a_draft_listed_in_drafts_that_no_message_held_is_the_servers_is_still_a_new_message() {
    let (mut s, account, original, _) = setup();
    let (id, _) = queued(&mut s, account, original);
    // Held, but another message: its Message-ID is not the one the server lists.
    answered(&mut s, account, id, denied());
    drafts_listing(&mut s, account, vec![copy_in_drafts("someone-elses@example.org", "D9")]);
    assert_eq!(in_drafts(&s, account), 1, "a draft begun elsewhere comes down as it did");
    assert!(s.mailbox.message(id).unwrap().server.is_none(), "and is not taken for the message held");
}

#[test]
fn a_message_only_waiting_to_go_is_not_taken_for_a_copy_the_server_lists() {
    let (mut s, account, original, _) = setup();
    // Queued, neither held nor on its way: nothing was refused, and a draft with its Message-ID is
    // not the message's.
    let (id, message_id) = queued(&mut s, account, original);
    drafts_listing(&mut s, account, vec![copy_in_drafts(&message_id, "D1")]);
    assert!(s.mailbox.message(id).unwrap().server.is_none());
    assert_eq!(in_drafts(&s, account), 1);
}

#[test]
fn mail_the_server_put_in_its_own_outbox_still_follows_the_server_to_another_folder() {
    let (mut s, account, a, _) = setup();
    let outbox = s.mailbox.folder_of_kind(account, FolderKind::Outbox).unwrap();
    let inbox = s.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    // A message of the server's, filed here in the Outbox though the server has it in the Inbox:
    // not queued here (held, being sent, or a draft saved from here), so it goes where the server says.
    s.mailbox.message_mut(a).unwrap().folder = outbox;
    let there = GraphMessage {
        server: ServerMessage { id: "A1".into(), folder: "F1".into(), change_key: "CK".into(), ..Default::default() },
        message_id: "A1@example.org".into(),
        subject: "Kickoff".into(),
        from: Address::new("Zoe", "zoe@example.org"),
        to: vec![Address::new("Ada", "ada@example.org")],
        sent: 900,
        received: 1_000,
        ..Default::default()
    };
    let page = EwsMessagePage { folder: "F1".into(), messages: vec![there], afresh: true, last: true, state: "S2".into(), ..Default::default() };
    apply_ews_mail(&mut s, EwsMailResult { pages: vec![page], partial: true, ..piece(account) }).unwrap();
    assert_eq!(s.mailbox.message(a).unwrap().folder, inbox);
}
