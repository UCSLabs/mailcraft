// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The count of changes waiting to go to a server is kept while the mailbox stands as it was,
//! and counted again when it is not ([`crate::unpushed_cache`]).

use std::cell::Cell;

use serde_json::json;

use crate::Session;
use crate::sync_driver::{waiting_to_go, waiting_to_go_looked};
use crate::unpushed_cache::{LONGEST_KEPT_SECS, Stamp, UnpushedCache};

const NOW: i64 = 1_791_993_600;

fn stamp() -> Stamp {
    Stamp { rev: 7, openings: 1, messages: 100, folders: 5, queued: 0, today: 20_000, saved: false }
}

#[test]
fn a_count_stands_while_the_mailbox_is_as_it_was_and_is_made_again_when_it_is_not() {
    let cache = UnpushedCache::default();
    let ran = Cell::new(false);
    let count = |n: usize| {
        ran.set(true);
        n
    };
    assert_eq!(cache.get_or(1, stamp(), NOW, || count(4)), 4);
    assert!(ran.take());
    assert_eq!(cache.get_or(1, stamp(), NOW + 1, || count(99)), 4, "as it was: the count kept");
    assert!(!ran.get());
    // Each of the things the count reads, changed: counted again.
    let changed = [
        Stamp { rev: 8, ..stamp() },
        Stamp { openings: 2, ..stamp() },
        Stamp { messages: 101, ..stamp() },
        Stamp { folders: 6, ..stamp() },
        Stamp { queued: 1, ..stamp() },
        Stamp { today: 20_001, ..stamp() },
        Stamp { saved: true, ..stamp() },
    ];
    for other in changed {
        assert_eq!(cache.get_or(1, other, NOW + 2, || count(10)), 10, "{other:?}");
        assert!(ran.take(), "{other:?}: counted again");
        // (Back as it was at the first count, which is not what was kept last: again.)
        assert_eq!(cache.get_or(1, stamp(), NOW + 2, || count(4)), 4);
        assert!(ran.take());
    }
}

#[test]
fn a_count_is_kept_for_half_a_minute_at_most_and_each_account_has_its_own() {
    let cache = UnpushedCache::default();
    assert_eq!(cache.get_or(1, stamp(), NOW, || 3), 3);
    assert_eq!(cache.get_or(2, stamp(), NOW, || 8), 8, "another account: its own count");
    assert_eq!(cache.get_or(1, stamp(), NOW + LONGEST_KEPT_SECS - 1, || 99), 3, "still kept");
    assert_eq!(cache.get_or(1, stamp(), NOW + LONGEST_KEPT_SECS, || 5), 5, "too old: counted again");
    assert_eq!(cache.get_or(2, stamp(), NOW + 1, || 99), 8);
    // A clock that went back is not trusted.
    assert_eq!(cache.get_or(1, stamp(), NOW - 1_000, || 6), 6);
}

/// What the looks of the window count is what `waiting_to_go` counts, before and after a change,
/// and a change made through a command is seen at once.
#[test]
fn the_looked_at_count_is_the_count_through_a_change() {
    let mut s = Session::at(crate::sample::mailbox(NOW, 0), NOW, 0);
    let accounts: Vec<_> = s.mailbox.accounts.iter().map(|a| a.id).collect();
    assert!(!accounts.is_empty());
    // (The folders' own lists of messages are up to date: the Outbox is read from them.)
    let _ = s.folder_counts();
    for a in &accounts {
        assert_eq!(waiting_to_go_looked(&s, *a), waiting_to_go(&s, *a));
    }
    let inbox = s.mailbox.inbox().unwrap();
    let id = s.mailbox.messages_in(inbox).find(|m| !m.read).map(|m| m.id).unwrap();
    s.run("mail.markRead", &json!({"id": id})).unwrap();
    let _ = s.folder_counts();
    for a in &accounts {
        assert_eq!(waiting_to_go_looked(&s, *a), waiting_to_go(&s, *a));
    }
    // The count is kept while nothing changes: asked again, the walk isn't made again. (An
    // account of its own, which the looks above have not counted.)
    let calls = Cell::new(0);
    let account = 9_999;
    let first = s.unpushed_kept(account, || {
        calls.set(calls.get() + 1);
        2
    });
    let again = s.unpushed_kept(account, || {
        calls.set(calls.get() + 1);
        3
    });
    assert_eq!((first, again, calls.get()), (2, 2, 1));
    // A command that changes the mailbox: counted again.
    s.run("mail.markUnread", &json!({"id": id})).unwrap();
    let after = s.unpushed_kept(account, || {
        calls.set(calls.get() + 1);
        5
    });
    assert_eq!((after, calls.get()), (5, 2));
}

/// The count made again every half a minute, for any kind of account, doesn't unpack the mail put
/// away in memory: it would never stay so (#2883).
#[test]
fn counting_again_leaves_the_mail_put_away() {
    use mailcraft_model::sync::RemoteFlags;
    use mailcraft_model::{AccountKind, Mailbox, Message};
    for kind in [AccountKind::Imap, AccountKind::Exchange, AccountKind::Microsoft] {
        let mut mailbox = Mailbox::with_local_account("Avery Quinn", "avery@lumen-works.example");
        let (account, inbox) = (mailbox.accounts[0].id, mailbox.inbox().unwrap());
        mailbox.accounts[0].kind = kind;
        for i in 1..=3_000u32 {
            let mut m = Message { folder: inbox, subject: format!("Message {i}"), uid: i, read: i % 2 == 0, ..Message::default() };
            m.synced = Some(RemoteFlags::of(&m, i));
            mailbox.add_message(m).unwrap();
        }
        let mut s = Session::at(mailbox, NOW, 0);
        let put_away = |s: &mut Session| {
            s.look_at_mail(1);
            s.look_at_mail(1);
            while s.put_mail_away(usize::MAX) {}
        };
        let open = |s: &Session| s.mailbox.messages.chunks().values().filter(|c| !c.is_away()).count();
        put_away(&mut s);
        assert_eq!(open(&s), 0, "{kind:?}");
        // (The first count of a server's changes reads each chunk once and keeps what it found.)
        let first = waiting_to_go(&s, account);
        put_away(&mut s);
        for _ in 0..3 {
            assert_eq!(waiting_to_go(&s, account), first, "{kind:?}");
        }
        assert_eq!(open(&s), 0, "{kind:?}: counted without unpacking the mail");
    }
}

/// A window left alone asks every second and a half what waits to go from each account, and draws:
/// its mail is put away within a minute all the same, and stays so (#2883).
#[test]
fn a_window_left_alone_has_its_mail_put_away() {
    use mailcraft_model::{Account, AccountKind, Mailbox, Message};
    let mut mailbox = Mailbox::with_local_account("Avery Quinn", "avery@lumen-works.example");
    let (first, inbox) = (mailbox.accounts[0].id, mailbox.inbox().unwrap());
    mailbox.accounts[0].kind = AccountKind::Exchange;
    let other = mailbox.add_account(Account {
        name: "Blake Reyes".into(),
        email: "blake@lumen-works.example".into(),
        kind: AccountKind::Imap,
        ..Account::default()
    });
    let kept = mailbox.add_folder(first, None, "Kept").unwrap();
    for i in 1..=5_000i64 {
        let folder = if i < 20 { inbox } else { kept };
        mailbox.add_message(Message { folder, subject: format!("Message {i}"), date: NOW - i, read: true, ..Message::default() }).unwrap();
    }
    let mut s = Session::at(mailbox, NOW, 0);
    s.view.folder = inbox;
    let open = |s: &Session| s.mailbox.messages.chunks().values().filter(|c| !c.is_away()).count();
    let idle = |s: &mut Session, seconds: i64| {
        for t in 0..seconds {
            // (The count kept is made again: as after half a minute.)
            let _ = (waiting_to_go(s, first), waiting_to_go(s, other), waiting_to_go_looked(s, first), waiting_to_go_looked(s, other));
            s.rows();
            s.folder_counts();
            if t % 5 == 0 {
                s.look_at_mail(1);
            }
            s.put_mail_away(1);
        }
    };
    idle(&mut s, 120);
    let all = s.mailbox.messages.chunks().len();
    assert!(all >= 5 && open(&s) <= 1, "{} of {all} in memory whole", open(&s));
    idle(&mut s, 30);
    assert!(open(&s) <= 1, "{} of {all}", open(&s));
}

/// A new message is matched to the mail already here without unpacking it (#2883).
#[test]
fn new_mail_is_matched_to_mail_put_away() {
    use crate::cmd::graph_down::ServerIndex;
    use mailcraft_model::sync::ServerMessage;
    use mailcraft_model::{Mailbox, Message};
    let mut mailbox = Mailbox::with_local_account("Avery Quinn", "avery@lumen-works.example");
    let (account, inbox) = (mailbox.accounts[0].id, mailbox.inbox().unwrap());
    let mut last = 0;
    for i in 1..=3_000 {
        let server = Some(ServerMessage { id: format!("S{i}"), ..Default::default() });
        last = mailbox.add_message(Message { folder: inbox, message_id: format!("m{i}@example.org"), server, ..Message::default() }).unwrap();
    }
    let mut s = Session::at(mailbox, NOW, 0);
    s.look_at_mail(1);
    s.look_at_mail(1);
    while s.put_mail_away(usize::MAX) {}
    let open = |s: &Session| s.mailbox.messages.chunks().values().filter(|c| !c.is_away()).count();
    let mut index = ServerIndex::default();
    assert_eq!(index.find(&s.mailbox, account, "new"), None);
    let ids = crate::cmd::account::message_ids(&s.mailbox, account);
    assert!(ids.len() == 3_000 && ids.contains(&mailcraft_model::messages::name_hash("m7@example.org")));
    assert_eq!(open(&s), 0, "none unpacked");
    assert_eq!(index.find(&s.mailbox, account, "S3000"), Some(last));
    assert_eq!(open(&s), 0, "the one looked at is read by itself");
}

/// The first count, too, unpacks only the mail that may have a change to send, and says the same
/// (#3548 review); so do the rules that wait.
#[test]
fn the_first_count_unpacks_only_mail_with_something_to_send() {
    use mailcraft_model::sync::ServerMessage;
    use mailcraft_model::{AccountKind, FlagStatus, Importance, Mailbox, Message, ServerFolder};
    type Change = fn(&mut Message);
    let changes: [(Change, usize); 6] = [
        (|_| (), 0),
        (|m| m.read = false, 1),
        (|m| m.flag = FlagStatus::Flagged, 1),
        (|m| m.categories = vec!["Travel".to_string()].into(), 1),
        (|m| m.importance = Importance::High, 1),
        (|m| m.folder = 0, 1),
    ];
    for kind in [AccountKind::Exchange, AccountKind::Microsoft] {
        for (n, (change, waiting)) in changes.iter().enumerate() {
            let mut mailbox = Mailbox::with_local_account("Avery Quinn", "avery@lumen-works.example");
            let (account, inbox) = (mailbox.accounts[0].id, mailbox.inbox().unwrap());
            mailbox.accounts[0].kind = kind;
            mailbox.folder_mut(inbox).unwrap().server = Some(ServerFolder { id: "F1".into(), ..Default::default() });
            let other = mailbox.add_folder(account, None, "Kept").unwrap();
            mailbox.folder_mut(other).unwrap().server = Some(ServerFolder { id: "F2".into(), ..Default::default() });
            for i in 1..=3_000u32 {
                let server = Some(ServerMessage { id: format!("S{i}"), folder: "F1".into(), read: Some(true), ..Default::default() });
                let mut m = Message { folder: inbox, read: true, server, subject: format!("Message {i}"), ..Message::default() };
                if i == 2_500 {
                    change(&mut m);
                    m.folder = if m.folder == 0 { other } else { inbox };
                }
                mailbox.add_message(m).unwrap();
            }
            let mut s = Session::at(mailbox, NOW, 0);
            let whole = crate::cmd::graph_up::message_changes(&s, account, usize::MAX);
            assert_eq!(whole.1, *waiting, "{kind:?}, change {n}");
            s.walk_memo = Default::default();
            s.look_at_mail(1);
            s.look_at_mail(1);
            while s.put_mail_away(usize::MAX) {}
            let open = |s: &Session| s.mailbox.messages.chunks().values().filter(|c| !c.is_away()).count();
            assert_eq!(open(&s), 0);
            assert_eq!(crate::cmd::graph_up::message_changes(&s, account, usize::MAX), whole, "{kind:?}, change {n}");
            assert_eq!(open(&s), *waiting, "{kind:?}, change {n}: the others stay packed");
            assert!(crate::rules_due::RulesDue::default().of(&s.mailbox.messages).is_empty());
            assert_eq!(open(&s), *waiting);
        }
    }
}
