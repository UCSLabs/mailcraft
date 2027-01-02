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

/// What the mail servers were said and asked of the mailbox a swap took goes back with it: a run
/// under way whose piece a server refused still says so at its end, though a refused File Open sat
/// between the two — without this, the last answer says the folders are up to date over a refusal
/// the run had already heard of (CodeRabbit on #1270). A swap that is taken lets all of it go.
#[test]
fn a_refused_file_open_leaves_what_the_servers_were_said() {
    let data = outbox_mailbox();
    let mut s = Session::empty();
    let account =
        s.run("account.add", &json!({"email": "ada@example.org", "incoming": {"host": "imap.example.org"}})).unwrap()["id"].as_u64().unwrap();
    s.graph_said.insert(account, vec!["The server refused the change.".into()]);
    s.run_had.insert(account, std::iter::once("<ada-before-run@example.org>".to_string()).collect());
    s.jmap_calendars_read.insert(account, 1_700_000_000_000);
    // (A run read only in part: its last piece must not take the windows for the whole.)
    s.jmap_cut.insert(account);
    s.agent = Some(vec![Class::Mailbox]);
    s.run("file.open", &json!({"name": "waiting.mailcraft", "data": data.clone()})).unwrap_err();
    assert_eq!(s.graph_said.get(&account), Some(&vec!["The server refused the change.".to_string()]), "the refused swap keeps what the run was told");
    assert!(s.run_had.contains_key(&account), "and what the Inbox held before it brought mail in");
    assert_eq!(s.jmap_calendars_read.get(&account).copied(), Some(1_700_000_000_000));
    assert!(s.jmap_cut.contains(&account), "and that its windows were cut short");
    s.agent = None;
    s.run("file.open", &json!({"name": "waiting.mailcraft", "data": data})).unwrap();
    assert!(
        s.graph_said.is_empty() && s.run_had.is_empty() && s.jmap_calendars_read.is_empty() && s.jmap_cut.is_empty(),
        "the mailbox that came in starts afresh"
    );
}
