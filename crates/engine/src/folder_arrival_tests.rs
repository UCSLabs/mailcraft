// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Why a folder with no mail here has none, told by what the pieces of a run say.

use mailcraft_model::sync::{
    EwsFolderDeltas, EwsMailResult, EwsMessagePage, FolderDelta, GraphFolder, GraphProgress, ListedFolder, SyncResult, SyncStage, SyncStep, Unopened,
};
use mailcraft_model::{FolderKind, Id, Message};
use serde_json::json;

use crate::folder_arrival::FolderArrival::{self, NotYet, Receiving, Refused, Settled, Waiting};
use crate::*;

const NOW: i64 = 1_791_993_600;
const PLANS: &str = "Shared/Plans";
const ME: &str = "noor@corp.example";
const URL: &str = "https://mail.corp.example/EWS/Exchange.asmx";

fn session() -> (Session, Id) {
    let mut s = Session::at(sample::mailbox(NOW, 0), NOW, 0);
    let a = s.run("account.add", &json!({"email": "avery@mail.example", "incoming": {"host": "imap.mail.example"}})).unwrap()["id"].as_u64().unwrap();
    (s, a)
}

fn listed(remote: &str) -> ListedFolder {
    let kind = if remote == "INBOX" { FolderKind::Inbox } else { FolderKind::Custom };
    let (parent, name) = remote.rsplit_once('/').unwrap_or(("", remote));
    ListedFolder { remote: remote.into(), kind, parent: parent.into(), name: name.into(), ..Default::default() }
}

fn piece(account: Id, step: SyncStep, at: &str) -> SyncResult {
    SyncResult { account, partial: true, step: Some(step), at: at.into(), ..Default::default() }
}

fn folder(s: &Session, remote: &str) -> Id {
    s.mailbox.folders.iter().find(|f| f.remote == remote).unwrap().id
}

/// The run a front end's Send/Receive is: one state in it from piece to piece.
fn apply(s: &mut Session, run: &mut cmd::account::SyncTotals, result: SyncResult) {
    cmd::account::apply_sync_part(s, run, result).unwrap();
}

#[test]
fn a_shared_folder_waits_its_turn_comes_down_and_is_here() {
    let (mut s, a) = session();
    let mut run = cmd::account::SyncTotals::default();
    s.sync_progress.begin(&[a]);
    let start = SyncResult {
        listed: vec![listed("INBOX"), listed("Shared"), listed(PLANS), listed("Shared/Empty")],
        ..piece(a, SyncStep::new(SyncStage::Listed, "", 0, 4), "")
    };
    apply(&mut s, &mut run, start);
    let (plans, empty) = (folder(&s, PLANS), folder(&s, "Shared/Empty"));
    assert_eq!(s.folder_arrival(plans), Waiting { on_server: 0 }, "the server hasn't said how many it has");

    // The run says how many the folders have before it reads the first of them.
    let first = SyncResult {
        counted: vec![(PLANS.into(), 3478), ("Shared/Empty".into(), 0)],
        ..piece(a, SyncStep::new(SyncStage::Checking, "Inbox", 1, 4), "INBOX")
    };
    apply(&mut s, &mut run, first);
    assert_eq!(s.folder_arrival(plans), Waiting { on_server: 3478 });
    assert_eq!(s.folder_arrival(empty), Settled, "the server counts none in it");

    apply(&mut s, &mut run, piece(a, SyncStep::new(SyncStage::Checking, PLANS, 3, 4), PLANS));
    assert_eq!(s.folder_arrival(plans), Receiving { done: 0, total: 0, on_server: 3478 });
    apply(&mut s, &mut run, piece(a, SyncStep::new(SyncStage::Reading, PLANS, 40, 3478), PLANS));
    assert_eq!(s.folder_arrival(plans), Receiving { done: 40, total: 3478, on_server: 3478 });

    // Its mail is here: the list shows that.
    let new = vec![Message { uid: 9, ..Default::default() }];
    let delta = FolderDelta { id: Some(plans), remote: PLANS.into(), uid_validity: 7, uid_seen: 8, new, ..Default::default() };
    apply(&mut s, &mut run, SyncResult { folders: vec![delta], ..piece(a, SyncStep::new(SyncStage::Reading, PLANS, 41, 3478), PLANS) });
    assert_eq!(s.folder_arrival(plans), Settled);
}

#[test]
fn a_folder_found_empty_says_so_and_one_not_come_to_doesnt() {
    let (mut s, a) = session();
    let mut run = cmd::account::SyncTotals::default();
    s.sync_progress.begin(&[a]);
    let start = SyncResult {
        listed: vec![listed("INBOX"), listed("One"), listed("Two")],
        counted: vec![("Two".into(), 12)],
        ..piece(a, SyncStep::new(SyncStage::Checking, "One", 2, 3), "One")
    };
    apply(&mut s, &mut run, start);
    let (one, two) = (folder(&s, "One"), folder(&s, "Two"));
    assert_eq!(s.folder_arrival(one), Receiving { done: 0, total: 0, on_server: 0 });
    let read = FolderDelta { id: Some(one), remote: "One".into(), uid_validity: 7, complete: true, ..Default::default() };
    apply(&mut s, &mut run, SyncResult { folders: vec![read], ..piece(a, SyncStep::new(SyncStage::Checking, "Two", 3, 3), "Two") });
    assert_eq!(s.folder_arrival(one), Settled);
    // Stopped before the other came: it isn't here, and nothing is under way to bring it.
    apply(&mut s, &mut run, SyncResult { account: a, stopped: true, ..Default::default() });
    assert_eq!((s.folder_arrival(one), s.folder_arrival(two)), (Settled, NotYet { on_server: 12 }));
    // One that was empty, and has mail to come in the next run, waits for it again.
    s.sync_progress.begin(&[a]);
    let mut run = cmd::account::SyncTotals::default();
    apply(&mut s, &mut run, SyncResult { counted: vec![("One".into(), 5)], ..piece(a, SyncStep::new(SyncStage::Checking, "Inbox", 1, 3), "INBOX") });
    assert_eq!(s.folder_arrival(one), Waiting { on_server: 5 });
}

#[test]
fn a_refused_folder_says_so_until_the_server_opens_it() {
    let (mut s, a) = session();
    let mut run = cmd::account::SyncTotals::default();
    s.sync_progress.begin(&[a]);
    let refused = |no_right| vec![Unopened { remote: PLANS.into(), no_right }];
    let start = SyncResult {
        listed: vec![listed("INBOX"), listed(PLANS)],
        unopened: refused(true),
        ..piece(a, SyncStep::new(SyncStage::Checking, "Inbox", 1, 2), "INBOX")
    };
    apply(&mut s, &mut run, start);
    let plans = folder(&s, PLANS);
    assert_eq!(s.folder_arrival(plans), Refused { no_right: true });
    apply(&mut s, &mut run, SyncResult { account: a, unopened: refused(false), ..Default::default() });
    assert_eq!(s.folder_arrival(plans), Refused { no_right: false }, "and after the run");

    let read = FolderDelta { id: Some(plans), remote: PLANS.into(), uid_validity: 7, complete: true, ..Default::default() };
    cmd::account::apply_sync(&mut s, SyncResult { account: a, folders: vec![read], ..Default::default() }).unwrap();
    assert_eq!(s.folder_arrival(plans), Settled);
}

#[test]
fn a_folder_on_this_computer_alone_has_nothing_to_wait_for() {
    let (mut s, a) = session();
    s.sync_progress.begin(&[a]);
    let local = s.mailbox.accounts[0].id;
    let ids: Vec<Id> = s.mailbox.folders.iter().filter(|f| f.account == local).map(|f| f.id).collect();
    assert!(ids.into_iter().chain([0, 424_242]).all(|id| s.folder_arrival(id) == Settled));
}

#[test]
fn an_exchange_folder_says_how_many_wait_and_that_it_may_not_be_read() {
    let (mut s, _) = session();
    let added = s.run("account.add", &json!({"kind": "exchange", "email": ME, "ews": {"url": URL}}));
    let a = added.unwrap()["id"].as_u64().unwrap();
    let named =
        |id: &str, name: &str, kind, total| GraphFolder { id: id.into(), name: name.into(), kind, total, counted: true, ..Default::default() };
    let changed = vec![
        named("in", "Inbox", FolderKind::Inbox, 0),
        named("plans", "Plans", FolderKind::Custom, 3478),
        named("pay", "Pay", FolderKind::Custom, 9),
    ];
    let base = || EwsMailResult { account: a, email: ME.into(), url: URL.into(), partial: true, ..Default::default() };
    s.sync_progress.begin(&[a]);
    let take = |s: &mut Session, result: EwsMailResult| {
        s.run("sync.applyEws", &json!({"result": result})).unwrap();
    };
    take(&mut s, EwsMailResult { folders: Some(EwsFolderDeltas { changed, afresh: true, ..Default::default() }), hierarchy: "h1".into(), ..base() });
    let id = |s: &Session, server: &str| s.mailbox.folder_by_server(a, server).unwrap();
    let (inbox, plans, pay) = (id(&s, "in"), id(&s, "plans"), id(&s, "pay"));
    let all = |s: &mut Session| -> Vec<FolderArrival> { [inbox, plans, pay].map(|f| s.folder_arrival(f)).to_vec() };
    // (An Exchange server's 0 is not taken for a count: the folder is known to be empty once it is read.)
    assert_eq!(all(&mut s), [Waiting { on_server: 0 }, Waiting { on_server: 3478 }, Waiting { on_server: 9 }]);

    let page = EwsMessagePage { folder: "plans".into(), state: "p1".into(), afresh: true, ..Default::default() };
    let progress = Some(GraphProgress { folder: "plans".into(), read: 0, total: 0, number: 2, folders: 3 });
    take(&mut s, EwsMailResult { pages: vec![page], progress, ..base() });
    assert_eq!(s.folder_arrival(plans), Receiving { done: 0, total: 0, on_server: 3478 });

    take(&mut s, EwsMailResult { denied: vec!["pay".into()], partial: false, ..base() });
    assert_eq!(s.folder_arrival(pay), Refused { no_right: true });
    assert_eq!(s.folder_arrival(plans), NotYet { on_server: 3478 });
}
