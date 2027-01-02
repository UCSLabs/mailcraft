// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What a run says of the folders it is still to read, with no request of its own for it: how
//! many messages the server counts in each, which one it is at, and which wouldn't open.

use mailcraft_model::{AccountKind, Server};

use super::*;
use crate::fake::{Fake, FakeImap, FakeMailbox, FakeMessage, ImapWorld};

const PASSWORD: &str = "hunter2";

fn mailbox(raw: &str, count: u32, refuse_open: bool) -> FakeMailbox {
    let message = |uid| FakeMessage {
        uid,
        flags: String::new(),
        internal_date: " 1-Jul-2003 09:52:37 +0000".into(),
        body: format!("From: Bob <bob@example.org>\r\nSubject: Hello {uid}\r\n\r\nHi.\r\n").into_bytes(),
        claimed_size: None,
    };
    FakeMailbox {
        raw: raw.into(),
        flags: "\\HasNoChildren".into(),
        uid_validity: 7,
        messages: (1..=count).map(message).collect(),
        refuse_open,
        next_uid: 0,
    }
}

fn run(imap: &FakeImap, folders: Vec<FolderState>) -> Vec<SyncResult> {
    let account = Account {
        id: 7,
        email: "ada@example.org".into(),
        kind: AccountKind::Imap,
        incoming: Some(Server { host: "127.0.0.1".into(), port: imap.port, security: Security::None }),
        username: "ada".into(),
        ..Default::default()
    };
    let request = SyncRequest { account, password: PASSWORD.into(), folders, ..Default::default() };
    let mut pieces = Vec::new();
    sync_as(&request, Limits::in_pieces(), Host::default(), &AtomicBool::new(false), &mut |piece| pieces.push(piece));
    pieces
}

fn imap(mailboxes: Vec<FakeMailbox>) -> FakeImap {
    Fake::imap(ImapWorld { user: "ada".into(), password: PASSWORD.into(), mailboxes, ..Default::default() })
}

#[test]
fn how_many_wait_in_each_folder_is_said_before_the_first_is_read() {
    let imap = imap(vec![mailbox("INBOX", 2, false), mailbox("Plans", 30, false), mailbox("Empty", 0, false)]);
    let pieces = run(&imap, Vec::new());
    let first = pieces.iter().position(|p| !p.at.is_empty()).unwrap();
    assert_eq!(pieces[first].at, "INBOX");
    assert!(
        pieces[first].counted.contains(&("Plans".into(), 30)) && pieces[first].counted.contains(&("Empty".into(), 0)),
        "{:?}",
        pieces[first].counted
    );
    // Each piece names the folder it is at, as the mailbox knows it.
    let reading = pieces.iter().find(|p| p.step.as_ref().is_some_and(|s| s.folder == "Plans")).unwrap();
    assert_eq!(reading.at, "Plans");
    assert_eq!(pieces.last().unwrap().at, "");
    // One STATUS of each folder but the Inbox, as before: nothing is asked for the counts.
    assert_eq!(imap.world().sent("STATUS"), 2);
}

#[test]
fn a_folder_with_mail_here_isnt_counted() {
    let imap = imap(vec![mailbox("INBOX", 2, false), mailbox("Plans", 3, false)]);
    let known = |id, remote: &str, uids: &[u32]| FolderState {
        id,
        remote: remote.into(),
        uid_validity: 7,
        uid_seen: 1,
        known_uids: uids.to_vec(),
        ..Default::default()
    };
    let pieces = run(&imap, vec![known(1, "INBOX", &[1]), known(2, "Plans", &[1])]);
    assert!(pieces.iter().all(|p| p.counted.is_empty()));
}

#[test]
fn a_folder_the_server_wont_open_is_named_and_the_others_are_read() {
    let imap = imap(vec![mailbox("INBOX", 1, false), mailbox("Gone", 1, true), mailbox("Pay", 4, true), mailbox("Plans", 3, false)]);
    imap.world().no_right.push("Pay".into());
    let pieces = run(&imap, Vec::new());
    let mut unopened: Vec<_> = pieces.iter().flat_map(|p| p.unopened.clone()).map(|u| (u.remote, u.no_right)).collect();
    unopened.sort();
    assert_eq!(unopened, [("Gone".into(), false), ("Pay".into(), true)]);
    assert!(pieces.iter().flat_map(|p| &p.folders).any(|f| f.remote == "Plans" && f.complete));
    assert!(pieces.iter().flat_map(|p| &p.errors).any(|e| e.contains("Pay")), "the run still tells it");
}
