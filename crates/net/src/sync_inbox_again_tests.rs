// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! #1119: within an account, what somebody waits for comes first. The Inbox is read before the
//! other folders are asked about, also after changes were pushed; the folder on screen is next;
//! and a run that is long over the rest looks at the Inbox again between two of them.

use std::cell::Cell;

use mailcraft_model::sync::RemoteOp;
use mailcraft_model::{AccountKind, Server};

use super::*;
use crate::fake::{Fake, FakeImap, FakeMailbox, FakeMessage, ImapWorld};

const PASSWORD: &str = "hunter2";
const FOLDERS: usize = 5;

thread_local! {
    /// How far the runs' clock is ahead of when the test began. (A run calls `emit` and reads its
    /// clock on the thread it was started on: the test's.)
    static AHEAD: Cell<Duration> = const { Cell::new(Duration::ZERO) };
    static BEGAN: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// The clock the runs go by: it stands still but for what a test puts it ahead.
fn clock() -> Instant {
    let began = BEGAN.get().unwrap_or_else(Instant::now);
    BEGAN.set(Some(began));
    began + AHEAD.get()
}

fn a_minute_goes_by() {
    AHEAD.set(AHEAD.get() + Duration::from_secs(60));
}

fn message(uid: u32) -> FakeMessage {
    FakeMessage {
        uid,
        flags: String::new(),
        internal_date: " 1-Jul-2003 09:52:37 +0000".into(),
        body: format!("From: Bob <bob@example.org>\r\nSubject: Hello {uid}\r\nMessage-ID: <m{uid}@example.org>\r\n\r\nHi.\r\n").into_bytes(),
        claimed_size: None,
    }
}

fn mailbox(raw: &str) -> FakeMailbox {
    let messages = [1, 2].map(message).to_vec();
    FakeMailbox { raw: raw.into(), flags: "\\HasNoChildren".into(), uid_validity: 7, messages, refuse_open: false, next_uid: 0 }
}

/// An Inbox and the folders `Label0` to `Label4`, with two messages in each.
fn server() -> FakeImap {
    let mut mailboxes = vec![mailbox("INBOX")];
    mailboxes.extend((0..FOLDERS).map(|n| mailbox(&format!("Label{n}"))));
    Fake::imap(ImapWorld { user: "ada".into(), password: PASSWORD.into(), mailboxes, ..Default::default() })
}

fn request(imap: &FakeImap) -> SyncRequest {
    let account = Account {
        id: 7,
        email: "ada@example.org".into(),
        kind: AccountKind::Imap,
        incoming: Some(Server { host: "127.0.0.1".into(), port: imap.port, security: Security::None }),
        username: "ada".into(),
        ..Default::default()
    };
    SyncRequest { account, password: PASSWORD.into(), ..Default::default() }
}

/// What a run brings, `meanwhile` called for each piece as it is handed over.
fn run(request: &SyncRequest, mut meanwhile: impl FnMut(&SyncResult)) -> SyncResult {
    let limits = Limits { clock, ..Limits::in_pieces() };
    let mut whole = SyncResult::default();
    sync_as(request, limits, Host::default(), &AtomicBool::new(false), &mut |piece| {
        meanwhile(&piece);
        whole.absorb(piece);
    });
    whole
}

/// The request of the run after one that brought `result`.
fn next(imap: &FakeImap, result: &SyncResult) -> SyncRequest {
    let folder = |(n, remote): (usize, String)| {
        let known: Vec<u32> = result.folders.iter().filter(|f| f.remote == remote).flat_map(|f| f.new.iter().map(|m| m.uid)).collect();
        FolderState {
            id: 100 + n as Id,
            kind: if remote == "INBOX" { FolderKind::Inbox } else { FolderKind::Custom },
            remote,
            uid_validity: 7,
            uid_seen: known.iter().copied().max().unwrap_or(0),
            uid_from: 1,
            known_uids: known,
            ..Default::default()
        }
    };
    let remotes: BTreeSet<String> = result.folders.iter().map(|f| f.remote.clone()).collect();
    SyncRequest { folders: remotes.into_iter().enumerate().map(folder).collect(), ..request(imap) }
}

/// The mailboxes opened, in order.
fn opened(imap: &FakeImap) -> Vec<String> {
    let name = |line: &String| line.split_once(" EXAMINE ").map(|(_, name)| name.trim().trim_matches('"').to_string());
    imap.world().log.iter().filter_map(name).collect()
}

fn begins(piece: &SyncResult, folder: &str) -> bool {
    piece.step.as_ref().is_some_and(|step| step.stage == SyncStage::Checking && step.folder == folder)
}

/// The UIDs `result` brings of `remote`, in the order they came.
fn brought(result: &SyncResult, remote: &str) -> Vec<u32> {
    result.folders.iter().filter(|f| f.remote == remote).flat_map(|f| f.new.iter().map(|m| m.uid)).collect()
}

#[test]
fn after_a_push_the_inbox_is_read_before_the_other_folders_are_asked_about() {
    let imap = server();
    let mut request = next(&imap, &run(&request(&imap), |_| {}));
    request.ops = vec![RemoteOp::Flags { folder: "INBOX".into(), uid: 1, read: Some(true), flagged: None, answered: None }];
    imap.world().mailbox("INBOX").messages.push(message(3));
    imap.world().log.clear();
    let result = run(&request, |_| {});
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    assert_eq!(brought(&result, "INBOX"), [3]);
    let log = imap.world().log.clone();
    let at = |text: &str| log.iter().position(|line| line.contains(text)).unwrap_or(usize::MAX);
    assert!(at(" UID STORE ") < at(" EXAMINE \"INBOX\"") && at(" EXAMINE \"INBOX\"") < at(" STATUS "), "{log:?}");
    assert_eq!(opened(&imap).iter().filter(|name| *name == "INBOX").count(), 1, "not again in its turn");
}

#[test]
fn the_folder_on_screen_comes_right_after_the_inbox() {
    let imap = server();
    let request = SyncRequest { on_screen: "Label3".into(), ..request(&imap) };
    let result = run(&request, |_| {});
    assert_eq!(opened(&imap), ["INBOX", "Label3", "Label0", "Label1", "Label2", "Label4"]);
    // The list of the folders keeps the server's order.
    let listed: Vec<&str> = result.listed.iter().map(|f| f.remote.as_str()).collect();
    assert_eq!(listed, ["INBOX", "Label0", "Label1", "Label2", "Label3", "Label4"]);
    // One the server hasn't is no reason to leave any out.
    imap.world().log.clear();
    run(&SyncRequest { on_screen: "Gone".into(), ..self::request(&imap) }, |_| {});
    assert_eq!(opened(&imap).len(), FOLDERS + 1);
}

#[test]
fn mail_that_comes_during_a_long_run_is_read_before_the_next_folder() {
    let imap = server();
    // A first download: the mailbox has no folder of the server's yet.
    let mut mail_came_before = Vec::new();
    let result = run(&request(&imap), |piece| {
        if begins(piece, "Label1") {
            imap.world().mailbox("INBOX").messages.push(message(3));
            a_minute_goes_by();
        }
        if piece.folders.iter().any(|f| f.remote == "INBOX" && f.new.iter().any(|m| m.uid == 3)) {
            mail_came_before = opened(&imap);
        }
    });
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    assert_eq!(opened(&imap), ["INBOX", "Label0", "Label1", "INBOX", "Label2", "Label3", "Label4"]);
    assert_eq!(mail_came_before, ["INBOX", "Label0", "Label1", "INBOX"], "on screen before the next folder");
    assert_eq!(brought(&result, "INBOX"), [1, 2, 3], "nothing comes twice");
    assert!(result.read_through);
    // No folder of the mailbox is named that it hasn't got.
    assert!(result.folders.iter().all(|f| f.id.is_none()), "{:?}", result.folders);

    // And in a run that goes on from there: what left the Inbox meanwhile is said as well.
    let request = next(&imap, &result);
    for n in 0..FOLDERS {
        imap.world().mailbox(&format!("Label{n}")).messages.push(message(3));
    }
    let inbox = request.folders.iter().find(|f| f.remote == "INBOX").map(|f| f.id);
    imap.world().log.clear();
    let result = run(&request, |piece| {
        if begins(piece, "Label0") {
            let mut world = imap.world();
            world.mailbox("INBOX").messages.retain(|m| m.uid != 2);
            world.mailbox("INBOX").messages.push(message(4));
            drop(world);
            a_minute_goes_by();
        }
    });
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    assert_eq!(opened(&imap), ["INBOX", "Label0", "INBOX", "Label1", "Label2", "Label3", "Label4"]);
    assert_eq!(brought(&result, "INBOX"), [4]);
    assert!(result.folders.iter().filter(|f| f.remote == "INBOX").all(|f| f.id == inbox));
    assert_eq!(result.folders.iter().flat_map(|f| f.removed.iter().copied()).collect::<Vec<_>>(), [2]);
}

#[test]
fn the_inbox_is_let_be_until_a_while_has_gone_by_and_while_nothing_came() {
    let imap = server();
    run(&request(&imap), |piece| {
        if begins(piece, "Label1") {
            imap.world().mailbox("INBOX").messages.push(message(3));
        }
    });
    assert_eq!(opened(&imap).iter().filter(|name| *name == "INBOX").count(), 1, "no time has gone by");
    assert_eq!(imap.world().log.iter().filter(|line| line.contains(" STATUS \"INBOX\"")).count(), 0);

    // Asked each minute, and opened only for new mail.
    imap.world().log.clear();
    run(&request(&imap), |piece| {
        if begins(piece, "Label1") || begins(piece, "Label3") {
            a_minute_goes_by();
        }
    });
    assert_eq!(imap.world().log.iter().filter(|line| line.contains(" STATUS \"INBOX\"")).count(), 2);
    assert_eq!(opened(&imap).iter().filter(|name| *name == "INBOX").count(), 1);
}

#[test]
fn a_server_that_refuses_the_look_has_every_other_folder_read_and_nothing_said() {
    for refusal in [" STATUS \"INBOX\"", " EXAMINE \"INBOX\"", " UID FETCH 1:*"] {
        let imap = server();
        let result = run(&request(&imap), |piece| {
            if begins(piece, "Label1") {
                imap.world().mailbox("INBOX").messages.push(message(3));
                a_minute_goes_by();
            }
            if refusal.contains("INBOX") && begins(piece, "Label0") {
                imap.world().refuse = vec![refusal.into()];
            }
            // (Every folder is listed so: refused while the Inbox is, and not after.)
            if refusal.contains("FETCH") && (begins(piece, "Inbox") || begins(piece, "Label2")) {
                let again = opened(&imap).contains(&"Label1".to_string()) && begins(piece, "Inbox");
                imap.world().refuse = if again { vec![refusal.into()] } else { Vec::new() };
            }
        });
        assert!(result.errors.is_empty(), "{refusal}: {:?}", result.errors);
        assert!(result.not_opened.is_empty(), "{refusal}: the Inbox opened before");
        assert_eq!(brought(&result, "INBOX"), [1, 2], "{refusal}: left to the next run");
        for n in 0..FOLDERS {
            assert_eq!(brought(&result, &format!("Label{n}")), [1, 2], "{refusal}: Label{n}");
        }
        assert!(result.read_through, "{refusal}");
    }
}

/// Gmail's tabs are looked up for the whole Inbox once in a run: what that came to is known when
/// the Inbox is read again, and is forgotten with the numbers it was for.
#[test]
fn an_inbox_sorted_whole_in_this_run_isnt_sorted_whole_again() {
    let inbox = Mailbox { raw: "INBOX".into(), ..Default::default() };
    let state = FolderState { remote: "INBOX".into(), uid_validity: 7, ..Default::default() };
    let mut followed = inbox_again::Followed::new(&inbox, "INBOX", Some(&state), &[], clock());
    let said = |gmail_sorted, uid_validity| FolderDelta { remote: "INBOX".into(), uid_validity, gmail_sorted, ..Default::default() };
    let mut sorted = Vec::new();
    for delta in [said(None, 7), said(Some(true), 7), said(None, 7), said(Some(false), 7), said(Some(true), 7), said(None, 8)] {
        followed.handed_over(&delta);
        sorted.push(followed.sorted());
    }
    assert_eq!(sorted, [false, true, true, false, true, false]);
}
