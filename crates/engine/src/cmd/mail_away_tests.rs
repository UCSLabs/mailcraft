// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What a download and a run ask of all the mail, of every kind of account, is answered by what is
//! known of the mail put away as by the mail itself, and leaves it put away (#2883).

use std::collections::HashSet;

use mailcraft_model::messages::Trait;
use mailcraft_model::sync::{EwsMessagePage, RemoteFlags, ServerMessage};
use mailcraft_model::{Account, AccountKind, FolderKind, Id, KeepOffline, Mailbox, Message, ServerFolder};

use crate::Session;
use crate::cmd::{ews_down, graph_down, imap_fetch, jmap_down, thread_ids};

const NOW: i64 = 1_791_993_600;
const DAY: i64 = 86_400;
const EACH: usize = 1_500;

/// An account of each kind with a server, and mail in each: whole and not, large, gone, old, drafts.
fn session() -> (Session, Vec<(AccountKind, Id, Id)>) {
    let mut mb = Mailbox::with_local_account("Avery Quinn", "avery@lumen-works.example");
    let mut accounts = Vec::new();
    for kind in [AccountKind::Exchange, AccountKind::Microsoft, AccountKind::Imap, AccountKind::Jmap] {
        let email = format!("{kind:?}@lumen-works.example").to_lowercase();
        let account = mb.add_account(Account { email, kind, keep_offline: KeepOffline::Months12, ..Account::default() });
        let inbox = mb.folder_of_kind(account, FolderKind::Inbox).unwrap();
        let f = mb.folder_mut(inbox).unwrap();
        (f.remote, f.uid_validity) = ("INBOX".into(), 9);
        f.server = Some(ServerFolder { id: "F1".into(), sync_state: "S1".into(), caught_up: true, ..Default::default() });
        accounts.push((kind, account, inbox));
    }
    for i in 0..EACH * accounts.len() {
        let (kind, account, inbox) = accounts[i % accounts.len()];
        let server = ServerMessage {
            id: format!("M{i}"),
            folder: "F1".into(),
            size: if i % 23 == 0 { 40_000_000 } else { 900 },
            gone: i % 97 == 0,
            thread: if i % 5 == 0 { String::new() } else { "T".into() },
            ..Default::default()
        };
        let imap = kind == AccountKind::Imap;
        let m = Message {
            account,
            folder: inbox,
            subject: format!("Message {i}"),
            message_id: format!("m{i}@example.org"),
            received: if i % 31 == 0 { 0 } else { NOW - (i as i64 % 700) * DAY },
            date: NOW - (i as i64 % 700) * DAY,
            unfetched: i % 3 == 0,
            draft: i % 89 == 0,
            uid: if imap && i % 53 != 0 { i as u32 + 1 } else { 0 },
            synced: (imap && i % 53 == 0).then(RemoteFlags::default),
            server: (!imap && i % 41 != 0).then_some(server),
            ..Message::default()
        };
        mb.add_message(m).unwrap();
    }
    (Session::at(mb, NOW, 0), accounts)
}

fn put_all_away(s: &mut Session) {
    s.look_at_mail(1);
    s.look_at_mail(1);
    while s.put_mail_away(usize::MAX) {}
    assert_eq!(open(s), 0);
}

fn open(s: &Session) -> usize {
    s.mailbox.messages.chunks().values().filter(|c| !c.is_away()).count()
}

fn queue(s: &Session, (kind, account, _): (AccountKind, Id, Id), most: usize, passed: &HashSet<(Id, String)>) -> Vec<String> {
    match kind {
        AccountKind::Imap => imap_fetch::fetch_queue(&s.mailbox, account, most, NOW, passed, None),
        AccountKind::Jmap => jmap_down::fetch_queue(&s.mailbox, account, most, passed),
        _ => graph_down::fetch_queue_passing_over(&s.mailbox, account, most, NOW, passed, None),
    }
}

fn counts(s: &Session, (kind, account, _): (AccountKind, Id, Id)) -> graph_down::FullCounts {
    match kind {
        AccountKind::Imap => imap_fetch::full_counts(&s.mailbox, account, NOW),
        _ => graph_down::full_counts(&s.mailbox, account, NOW),
    }
}

#[test]
fn what_is_to_be_fetched_is_the_same_of_mail_put_away() {
    let (mut s, accounts) = session();
    let none = HashSet::new();
    let whole: Vec<_> = accounts
        .iter()
        .map(|a| {
            let all = queue(&s, *a, usize::MAX, &none);
            assert!(all.len() > 5, "{:?}: {}", a.0, all.len());
            let passed: HashSet<(Id, String)> = all.iter().take(5).map(|id| (a.1, id.clone())).collect();
            (queue(&s, *a, 25, &none), queue(&s, *a, 25, &passed), passed, all, counts(&s, *a), thread_ids::to_ask(&s.mailbox, a.1))
        })
        .collect();
    for (a, (first, next, passed, all, counted, asked)) in accounts.iter().zip(whole) {
        put_all_away(&mut s);
        assert_eq!(counts(&s, *a), counted, "{:?}", a.0);
        assert_eq!(open(&s), 0, "{:?}: a count opens nothing", a.0);
        assert_eq!(queue(&s, *a, 25, &none), first, "{:?}", a.0);
        assert_eq!(queue(&s, *a, 25, &passed), next, "{:?}", a.0);
        assert_eq!(queue(&s, *a, usize::MAX, &none), all, "{:?}", a.0);
        assert_eq!(thread_ids::to_ask(&s.mailbox, a.1), asked, "{:?}", a.0);
    }
}

/// With nothing left to fetch, asking again and again opens nothing.
#[test]
fn nothing_to_fetch_opens_nothing() {
    let (mut s, accounts) = session();
    let ids: Vec<Id> = s.mailbox.messages.ids().collect();
    for id in ids {
        s.mailbox.message_mut(id).unwrap().unfetched = false;
    }
    put_all_away(&mut s);
    for a in &accounts {
        assert!(queue(&s, *a, 25, &HashSet::new()).is_empty());
        counts(&s, *a);
    }
    let _ = s.send_later_note();
    assert_eq!(open(&s), 0);
}

/// The end of a run takes away what is gone, and what isn't there stays as it was, put away.
#[test]
fn the_end_of_a_run_leaves_alone_what_it_does_not_change() {
    let (mut s, accounts) = session();
    let (mut plain, _) = session();
    for (kind, account, _) in accounts {
        put_all_away(&mut s);
        for mb in [&mut s.mailbox, &mut plain.mailbox] {
            let mut down = graph_down::Down::default();
            match kind {
                AccountKind::Jmap => jmap_down::sweep(mb, account, &HashSet::from(["F1".to_string()]), &mut down),
                _ => graph_down::sweep(mb, account, None, &mut down),
            }
        }
        assert!(s.mailbox.messages == plain.mailbox.messages, "{kind:?}");
        assert!(!s.mailbox.messages.with(Trait::Gone).any(|m| m.account == account), "{kind:?}");
        put_all_away(&mut s);
        let stamps: Vec<_> = s.mailbox.messages.chunks().values().map(|c| c.stamp()).collect();
        graph_down::sweep(&mut s.mailbox, account, None, &mut graph_down::Down::default());
        let same = s.mailbox.messages.chunks().values().zip(&stamps).filter(|(c, was)| was.is(c)).count();
        // (Those that hold another account's gone mail may be another state.)
        assert!(kind != AccountKind::Jmap || same == stamps.len(), "{same} of {}", stamps.len());
    }
}

/// A folder listed afresh marks its mail gone, put away or not.
#[test]
fn a_folder_listed_afresh_is_taken_alike() {
    let (mut s, accounts) = session();
    let (mut plain, _) = session();
    let account = accounts[0].1;
    put_all_away(&mut s);
    let page = EwsMessagePage { folder: "F1".into(), afresh: true, last: true, state: "S2".into(), ..Default::default() };
    for mb in [&mut s.mailbox, &mut plain.mailbox] {
        let mut index = graph_down::ServerIndex::default();
        assert!(ews_down::take_page(mb, &mut index, account, &page, &mut graph_down::Down::default()));
    }
    assert!(s.mailbox.messages == plain.mailbox.messages);
    assert!(s.mailbox.messages.values().filter(|m| m.account == account).all(|m| m.server.as_ref().is_none_or(|s| s.gone)));
}

/// Undo and Redo leave the mail put away but for what they change (#3548 review).
#[test]
fn undo_and_redo_leave_the_mail_put_away() {
    let (mut s, accounts) = session();
    let id = s.mailbox.messages.keys().copied().nth(10).unwrap();
    let was = s.mailbox.message(id).unwrap().flag;
    s.run("mail.flag", &serde_json::json!({"id": id})).unwrap();
    let flagged = s.mailbox.message(id).unwrap().flag;
    assert_ne!(was, flagged);
    for (command, now) in [("edit.undo", was), ("edit.redo", flagged)] {
        put_all_away(&mut s);
        s.run(command, &serde_json::json!({})).unwrap();
        assert!(open(&s) <= 1, "{command}: {} of {} unpacked", open(&s), s.mailbox.messages.chunks().len());
        assert_eq!(s.mailbox.message(id).unwrap().flag, now, "{command}");
    }
    assert_eq!(s.mailbox.messages.len(), EACH * accounts.len());
}
