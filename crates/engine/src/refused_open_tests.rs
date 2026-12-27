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

/// What the sync driver remembered of the mailbox that stands comes back with it: a run under way
/// that signed in with a password typed over since still says nothing of the newer one, and a turn
/// in line keeps its mark (CodeRabbit on #1270). A swap that is taken leaves none of it.
#[test]
fn a_refused_file_open_leaves_what_the_driver_remembers() {
    use crate::sync_driver::sign_in::SignInFor;
    let data = outbox_mailbox();
    let mut s = Session::empty();
    let account =
        s.run("account.add", &json!({"email": "ada@example.org", "incoming": {"host": "imap.example.org"}})).unwrap()["id"].as_u64().unwrap();
    s.sign_in_begins(account, SignInFor::Round);
    s.password_typed(account, false);
    s.driver.round.queue.push_back((account, true));
    s.driver.round.light_next.insert(account);
    assert!(!s.still_so(account, SignInFor::Round, false), "typed over since");
    s.agent = Some(vec![Class::Mailbox]);
    s.run("file.open", &json!({"name": "waiting.mailcraft", "data": data.clone()})).unwrap_err();
    assert!(!s.still_so(account, SignInFor::Round, false), "the older run's answer is still about the older password");
    assert!(s.driver.round.is_queued(account) && s.driver.round.light_next.contains(&account));
    s.agent = None;
    s.run("file.open", &json!({"name": "waiting.mailcraft", "data": data})).unwrap();
    assert!(!s.driver.round.is_queued(account) && s.driver.round.light_next.is_empty(), "another mailbox starts afresh");
    assert!(s.still_so(account, SignInFor::Round, false));
}
