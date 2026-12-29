// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! #2127: File › Options can have every new message, reply and forward ask for a delivery receipt
//! and a read receipt; a draft and a message sent again keep what they had.

use mailcraft_model::FolderKind;
use mailcraft_time::{Date, DateTime};
use serde_json::{Value, json};

use crate::{Prefs, Session, sample};

fn session() -> Session {
    let now = DateTime::new(Date::new(2026, 10, 14).unwrap(), 16, 0, 0).unwrap().to_timestamp(0);
    Session::at(sample::mailbox(now, 0), now, 0)
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.run(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// Whether the message being written asks for a delivery receipt, and for a read receipt.
fn asked(s: &Session) -> (bool, bool) {
    let c = s.compose.as_ref().unwrap();
    (c.delivery_receipt, c.read_receipt)
}

fn in_folder(s: &Session, kind: FolderKind) -> u64 {
    let folder = s.mailbox.folder_of_kind(s.mailbox.accounts[0].id, kind).unwrap();
    s.mailbox.messages.values().find(|m| m.folder == folder).unwrap().id
}

#[test]
fn every_message_begun_starts_with_what_the_options_say() {
    let mut s = session();
    let id = in_folder(&s, FolderKind::Inbox);
    let starts = [
        ("mail.new", json!({})),
        ("mail.new", json!({"mailto": "mailto:ada@example.org"})),
        ("mail.reply", json!({"id": id})),
        ("mail.replyAll", json!({"id": id})),
        ("mail.forward", json!({"id": id})),
        ("mail.forwardAsAttachment", json!({"id": id})),
        ("mail.replyAndDelete", json!({"id": id})),
    ];
    for (delivery, read) in [(false, false), (true, false), (false, true), (true, true)] {
        run(&mut s, "file.options", json!({"requestDeliveryReceipt": delivery, "requestReadReceipt": read}));
        for (command, params) in &starts {
            run(&mut s, command, params.clone());
            assert_eq!(asked(&s), (delivery, read), "{command}");
            assert!(!s.compose.as_ref().unwrap().dirty, "{command}: nothing the owner wrote");
            run(&mut s, "compose.close", json!({}));
        }
    }
}

#[test]
fn one_message_goes_without_them_and_the_next_asks_again() {
    let mut s = session();
    run(&mut s, "file.options", json!({"requestDeliveryReceipt": true, "requestReadReceipt": true}));
    run(&mut s, "mail.new", json!({"to": "ada@example.org", "subject": "Plans"}));
    run(&mut s, "compose.deliveryReceipt", json!({"value": false}));
    run(&mut s, "compose.readReceipt", json!({"value": false}));
    let id = run(&mut s, "compose.send", json!({}))["id"].as_u64().unwrap();
    let sent = s.loaded_message(id).unwrap();
    assert!(!sent.delivery_receipt && !sent.read_receipt);
    run(&mut s, "mail.new", json!({"to": "ada@example.org", "subject": "Plans"}));
    let id = run(&mut s, "compose.send", json!({}))["id"].as_u64().unwrap();
    let sent = s.loaded_message(id).unwrap();
    assert!(sent.delivery_receipt && sent.read_receipt);
}

#[test]
fn a_draft_and_a_message_sent_again_keep_what_they_had() {
    let mut s = session();
    run(&mut s, "mail.new", json!({"to": "ada@example.org", "subject": "Plans"}));
    run(&mut s, "compose.saveDraft", json!({}));
    let draft = s.compose.as_ref().unwrap().draft.unwrap();
    run(&mut s, "compose.close", json!({}));
    let sent = in_folder(&s, FolderKind::Sent);
    let options = |on: bool| json!({"requestDeliveryReceipt": on, "requestReadReceipt": on});
    let again = |s: &mut Session, wanted: (bool, bool)| {
        for (command, id) in [("mail.editDraft", draft), ("mail.resend", sent)] {
            run(s, command, json!({"id": id}));
            assert_eq!(asked(s), wanted, "{command}");
            run(s, "compose.close", json!({"discard": true}));
        }
    };
    run(&mut s, "file.options", options(true));
    again(&mut s, (false, false));
    for id in [draft, sent] {
        let m = s.mailbox.message_mut(id).unwrap();
        (m.delivery_receipt, m.read_receipt) = (true, true);
    }
    run(&mut s, "file.options", options(false));
    again(&mut s, (true, true));
}

#[test]
fn a_reaction_never_asks_for_one() {
    let mut s = session();
    run(&mut s, "file.options", json!({"requestDeliveryReceipt": true, "requestReadReceipt": true}));
    let id = in_folder(&s, FolderKind::Inbox);
    let before: Vec<u64> = s.mailbox.messages.keys().copied().collect();
    run(&mut s, "mail.react", json!({"id": id, "emoji": "👍"}));
    let new: Vec<_> = s.mailbox.messages.values().filter(|m| !before.contains(&m.id)).collect();
    assert!(!new.is_empty() && new.iter().all(|m| !m.delivery_receipt && !m.read_receipt));
}

#[test]
fn the_options_take_only_true_or_false_and_are_off_until_chosen() {
    let mut s = session();
    assert!(!s.prefs.request_delivery_receipt && !s.prefs.request_read_receipt);
    let off = serde_json::to_value(&s.prefs).unwrap();
    assert!(off.get("requestDeliveryReceipt").is_none() && off.get("requestReadReceipt").is_none());
    run(&mut s, "file.options", json!({"requestDeliveryReceipt": true}));
    for key in ["requestDeliveryReceipt", "requestReadReceipt"] {
        for wrong in [json!("yes"), json!(1), Value::Null] {
            assert!(s.run("file.options", &json!({"previewLines": 3, key: wrong})).is_err(), "{key} {wrong}");
        }
    }
    assert!(s.prefs.request_delivery_receipt && !s.prefs.request_read_receipt);
    assert_ne!(s.prefs.preview_lines, 3, "nothing of a refused call is taken");
    let kept: Prefs = serde_json::from_value(serde_json::to_value(&s.prefs).unwrap()).unwrap();
    assert_eq!(kept, s.prefs);
}
