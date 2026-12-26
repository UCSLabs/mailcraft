// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The opening generation a command may only move with the mailbox it really takes: hosts key
//! their pending work — a running folder browse among it — on `Session::openings`, so a refused
//! File Open must leave the number where it was, or their answer for the mailbox that still
//! stands is discarded (#1270 review).

use mailcraft_model::{Account, Folder, FolderKind, Mailbox, Message};
use serde_json::json;

use crate::Session;
use crate::agent::Class;

/// The bytes of a mailbox with one message waiting in its Outbox: an agent allowed the mailbox
/// but not the sending is refused over it, after the mailbox was already swapped in.
fn outbox_mailbox() -> String {
    let mut mb = Mailbox::default();
    let account = mb.alloc_id();
    mb.accounts.push(Account { id: account, email: "me@example.org".into(), ..Default::default() });
    let outbox = mb.alloc_id();
    mb.folders.push(Folder { id: outbox, account, kind: FolderKind::Outbox, ..Default::default() });
    mb.add_message(Message { account, folder: outbox, ..Default::default() }).unwrap();
    mailcraft_charset::base64::STANDARD.encode(crate::io::write_mailbox(&mb).unwrap())
}

#[test]
fn a_refused_file_open_leaves_the_opening_generation_alone() {
    let data = outbox_mailbox();
    let mut s = Session::empty();
    let openings = s.openings();
    s.agent = Some(vec![Class::Mailbox]);
    let refused = s.run("file.open", &json!({"name": "waiting.mailcraft", "data": data.clone()}));
    assert!(refused.as_ref().is_err_and(|e| e.to_string().contains("owner")), "{refused:?}");
    assert_eq!(s.openings(), openings, "the refused swap is no new opening for the mailbox that stands");
    // (A successful open does move it: results keyed to the mailbox before it are done with.)
    s.agent = None;
    s.run("file.open", &json!({"name": "waiting.mailcraft", "data": data})).unwrap();
    assert_ne!(s.openings(), openings, "the mailbox that came in is a new opening");
}
