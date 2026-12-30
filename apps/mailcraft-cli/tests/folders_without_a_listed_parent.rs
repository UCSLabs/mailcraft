// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! #2268 from end to end, against the in-process fake IMAP server: folders of the account's own
//! under levels the server doesn't list as folders to open (left out of its list, or listed as
//! closed) lie in a tree, as they do there, not side by side at the top under their whole names.
//! Those a version before kept that way go to their place with all that is kept of them here.
//! Nothing here leaves this machine; every message is invented.
#![cfg(not(target_arch = "wasm32"))]
#![allow(dead_code)]

#[path = "../../../crates/net/src/fake.rs"]
mod fake;

use std::sync::atomic::AtomicBool;

use fake::{Fake, FakeImap, FakeMailbox, FakeMessage, ImapWorld};
use mailcraft_engine::Session;
use mailcraft_engine::cmd::account::{SyncTotals, apply_sync_part, sync_request};
use mailcraft_model::{Action, Folder, FolderKind, Id, Mailbox, Rule};
use serde_json::json;

const PASSWORD: &str = "hunter2";
const IPTV: &str = "INBOX.Aktuell.Aktuell.__TV.IPTV";
/// The levels above it, which are no folders to open.
const LEVELS: [&str; 3] = ["INBOX.Aktuell", "INBOX.Aktuell.Aktuell", "INBOX.Aktuell.Aktuell.__TV"];

fn mailbox(raw: &str, flags: &str, subjects: &[&str]) -> FakeMailbox {
    let messages = subjects.iter().zip(1..).map(|(subject, uid)| message(uid, subject)).collect();
    FakeMailbox { raw: raw.into(), flags: flags.into(), uid_validity: 7, messages, refuse_open: false, next_uid: 0 }
}

fn message(uid: u32, subject: &str) -> FakeMessage {
    let body = format!(
        "From: Bob <bob@example.org>\r\nTo: Ada <ada@example.org>\r\nSubject: {subject}\r\nDate: Tue, 01 Jul 2003 10:52:37 +0200\r\n\
         Message-ID: <{subject}@example.org>\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nA note.\r\n"
    )
    .into_bytes();
    FakeMessage { uid, flags: String::new(), internal_date: " 1-Jul-2003 09:52:37 +0000".into(), body, claimed_size: None }
}

/// How a server speaks of the levels that are no folders to open.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Levels {
    /// Not at all.
    Unlisted,
    /// Each as one that can't be opened, or isn't there.
    Closed,
}

/// A server whose folders are all under `INBOX.`, as the reporter's.
fn world(levels: Levels) -> ImapWorld {
    let mut mailboxes = vec![
        mailbox("INBOX", "\\HasChildren", &[]),
        mailbox("INBOX.Sent", "\\HasNoChildren \\Sent", &[]),
        mailbox("INBOX.Trash", "\\HasNoChildren \\Trash", &[]),
        mailbox(IPTV, "\\HasChildren", &["Channels"]),
        mailbox("INBOX.Aktuell.Aktuell.__TV.IPTV.2023", "\\HasNoChildren", &["Old"]),
        mailbox("INBOX.Aktuell.Aktuell.Handy", "\\HasNoChildren", &["Phone"]),
    ];
    if levels == Levels::Closed {
        for (at, flags) in ["\\Noselect \\HasChildren", "\\NonExistent \\HasChildren", "\\HasChildren \\Noselect"].into_iter().enumerate() {
            mailboxes.insert(1 + at, mailbox(LEVELS[at], flags, &[]));
        }
    }
    ImapWorld {
        user: "ada@example.org".into(),
        password: PASSWORD.into(),
        delimiter: Some('.'),
        namespace: Some(("INBOX.".into(), ".".into())),
        mailboxes,
        ..Default::default()
    }
}

fn session(imap: &FakeImap) -> (Session, Id) {
    let mut s = Session::at(Mailbox::with_local_account("", ""), 1_800_000_000, 0);
    let servers = json!({
        "email": "ada@example.org", "displayName": "Ada",
        "incoming": {"host": "127.0.0.1", "port": imap.port, "security": "none"},
        "outgoing": {"host": "127.0.0.1", "port": 1, "security": "none"},
    });
    let account = s.run("account.add", &servers).unwrap()["id"].as_u64().unwrap();
    (s, account)
}

/// One Send/Receive, taken in piece by piece as the app takes it.
fn sync(s: &mut Session, account: Id) {
    let said = sync_said(s, account);
    assert!(said.is_empty(), "{said:?}");
}

/// The same, and what it told the owner.
fn sync_said(s: &mut Session, account: Id) -> Vec<String> {
    let mut request = sync_request(s, account).unwrap();
    request.password = PASSWORD.into();
    let mut totals = SyncTotals::default();
    mailcraft_net::sync_with(&request, &AtomicBool::new(false), &mut |piece| {
        apply_sync_part(s, &mut totals, piece).unwrap();
    });
    assert!(s.mailbox.clone().repair().is_empty(), "{:?}", s.mailbox.clone().repair());
    totals.errors
}

fn folder<'a>(s: &'a Session, account: Id, remote: &str) -> &'a Folder {
    s.mailbox.folders.iter().find(|f| f.account == account && f.remote == remote).unwrap_or_else(|| panic!("no folder follows {remote}"))
}

/// The ordinary folders of the account as the folder pane shows them: the names from the top down.
fn tree(s: &Session, account: Id) -> Vec<String> {
    let mut out: Vec<String> = s
        .mailbox
        .folders
        .iter()
        .filter(|f| f.account == account && f.kind == FolderKind::Custom)
        .map(|f| {
            let (mut path, mut up) = (f.name.clone(), f.parent);
            while let Some(above) = up.and_then(|id| s.mailbox.folder(id)) {
                (path, up) = (format!("{} > {path}", above.name), above.parent);
            }
            path
        })
        .collect();
    out.sort();
    out
}

const TREE: [&str; 6] = [
    "Inbox > Aktuell",
    "Inbox > Aktuell > Aktuell",
    "Inbox > Aktuell > Aktuell > Handy",
    "Inbox > Aktuell > Aktuell > __TV",
    "Inbox > Aktuell > Aktuell > __TV > IPTV",
    "Inbox > Aktuell > Aktuell > __TV > IPTV > 2023",
];

/// Put the account's folders as a version before kept them: none for the levels, and what lies
/// right under one at the top under its whole name.
fn as_before(s: &mut Session, account: Id) {
    let levels: Vec<Id> = s.mailbox.folders.iter().filter(|f| f.account == account && f.holds_only).map(|f| f.id).collect();
    for f in s.mailbox.folders.iter_mut().filter(|f| !levels.contains(&f.id) && f.parent.is_some_and(|p| levels.contains(&p))) {
        (f.parent, f.name) = (None, f.remote.clone());
    }
    s.mailbox.folders.retain(|f| !levels.contains(&f.id));
    let flat = ["INBOX.Aktuell.Aktuell.Handy", IPTV, "INBOX.Aktuell.Aktuell.__TV.IPTV > 2023"];
    assert_eq!(tree(s, account), flat);
}

#[test]
fn folders_under_levels_that_are_no_folders_lie_in_a_tree() {
    for levels in [Levels::Unlisted, Levels::Closed] {
        for namespace in [true, false] {
            let mut world = world(levels);
            if !namespace {
                world.namespace = None;
            }
            let imap = Fake::imap(world);
            let (mut s, account) = session(&imap);
            sync(&mut s, account);
            assert_eq!(tree(&s, account), TREE, "{levels:?}, namespace {namespace}");
            for level in LEVELS {
                assert!(folder(&s, account, level).holds_only, "{level}");
            }
            let iptv = folder(&s, account, IPTV);
            assert!(!iptv.holds_only);
            assert_eq!(s.mailbox.messages_in(iptv.id).map(|m| m.subject.as_str()).collect::<Vec<_>>(), ["Channels"]);

            // Said again, as every run says it: the tree stays as it is.
            let folders: Vec<_> = s.mailbox.folders.iter().map(|f| (f.id, f.parent, f.name.clone(), f.holds_only)).collect();
            sync(&mut s, account);
            assert_eq!(s.mailbox.folders.iter().map(|f| (f.id, f.parent, f.name.clone(), f.holds_only)).collect::<Vec<_>>(), folders);

            // No level is ever opened, asked after, made or taken for a folder with mail.
            for level in LEVELS {
                let named = |line: &&String| line.ends_with(level) || line.contains(&format!("{level}\"")) || line.contains(&format!("{level} "));
                assert_eq!(imap.world().log.iter().find(named), None, "{level}");
            }
        }
    }
}

#[test]
fn folders_kept_flat_go_to_their_place_with_all_that_is_kept_of_them() {
    for levels in [Levels::Unlisted, Levels::Closed] {
        let imap = Fake::imap(world(levels));
        let (mut s, account) = session(&imap);
        sync(&mut s, account);
        as_before(&mut s, account);
        let iptv = folder(&s, account, IPTV).id;
        s.run("folder.favorite", &json!({"id": iptv, "value": true})).unwrap();
        s.mailbox.rules.push(Rule {
            id: 9_000,
            name: "TV".into(),
            enabled: true,
            actions: vec![Action::MoveTo(iptv)],
            account,
            ..Default::default()
        });
        let kept = |s: &Session| {
            let f = folder(s, account, IPTV);
            let mail: Vec<_> = s.mailbox.messages.values().map(|m| (m.id, m.folder, m.uid)).collect();
            (f.id, f.favorite, f.uid_validity, f.uid_seen, f.whole, mail, s.mailbox.rules.clone())
        };
        let before = kept(&s);
        imap.world().log.clear();
        sync(&mut s, account);
        assert_eq!(tree(&s, account), TREE, "{levels:?}");
        assert_eq!(kept(&s), before, "{levels:?}");
        let log = imap.world().log.clone();
        assert!(!log.iter().any(|line| line.contains("BODY")), "nothing is downloaded again: {log:?}");
    }
}

#[test]
fn a_level_takes_no_mail_and_no_new_folder() {
    let imap = Fake::imap(world(Levels::Unlisted));
    let (mut s, account) = session(&imap);
    sync(&mut s, account);
    let (level, handy) = (folder(&s, account, LEVELS[2]).id, folder(&s, account, "INBOX.Aktuell.Aktuell.Handy").id);
    let phone = s.mailbox.messages_in(handy).next().unwrap().id;
    assert!(s.run("mail.move", &json!({"ids": [phone], "folder": level})).is_err());
    assert!(s.run("mail.copy", &json!({"ids": [phone], "folder": level})).is_err());
    assert!(s.run("folder.new", &json!({"parent": level, "name": "Radio"})).is_err());
    assert_eq!(s.mailbox.message(phone).map(|m| m.folder), Some(handy));
}

/// A level that turns out to be a folder of mail is one from then on, the same folder here; and
/// one that has mail here and is then closed there keeps it.
#[test]
fn a_level_becomes_a_folder_of_mail_and_the_other_way_round() {
    let imap = Fake::imap(world(Levels::Unlisted));
    let (mut s, account) = session(&imap);
    sync(&mut s, account);
    let level = folder(&s, account, LEVELS[2]).id;
    imap.world().mailboxes.push(mailbox(LEVELS[2], "\\HasChildren", &["Guide"]));
    sync(&mut s, account);
    let f = folder(&s, account, LEVELS[2]);
    assert_eq!((f.id, f.holds_only), (level, false));
    assert_eq!(s.mailbox.messages_in(level).count(), 1);
    assert_eq!(tree(&s, account), TREE);

    imap.world().mailboxes.last_mut().unwrap().flags = "\\Noselect \\HasChildren".into();
    for _ in 0..3 {
        sync(&mut s, account);
    }
    let f = folder(&s, account, LEVELS[2]);
    assert_eq!((f.id, f.holds_only), (level, false));
    assert_eq!(s.mailbox.messages_in(level).count(), 1);
    assert_eq!(tree(&s, account), TREE);
}

/// The levels go with the last folder in them, as that folder alone did before (#2208); kept on
/// this computer with mail only it has, they are folders like any other there.
#[test]
fn a_level_goes_with_the_last_folder_in_it() {
    let imap = Fake::imap(world(Levels::Unlisted));
    let (mut s, account) = session(&imap);
    sync(&mut s, account);
    let level = folder(&s, account, LEVELS[0]).id;
    let handy = folder(&s, account, "INBOX.Aktuell.Aktuell.Handy").id;
    imap.world().mailboxes.retain(|m| !m.raw.starts_with(LEVELS[2]));
    for _ in 0..3 {
        sync_said(&mut s, account);
    }
    assert_eq!(tree(&s, account), ["Inbox > Aktuell", "Inbox > Aktuell > Aktuell", "Inbox > Aktuell > Aktuell > Handy"]);
    imap.world().mailboxes.retain(|m| !m.raw.starts_with(LEVELS[0]));
    for _ in 0..3 {
        sync_said(&mut s, account);
    }
    assert_eq!(tree(&s, account), Vec::<String>::new());
    let kept = s.mailbox.folder(level).unwrap();
    assert!(kept.account != account && kept.remote.is_empty() && !kept.holds_only, "{kept:?}");
    let phone = s.mailbox.messages_in(handy).next().map(|m| m.id).unwrap();
    s.run("mail.move", &json!({"ids": [phone], "folder": level})).unwrap();
}

/// A folder the owner has put elsewhere stays there, with no empty level made beside it.
#[test]
fn a_folder_the_owner_moved_stays_and_no_empty_level_is_made() {
    let imap = Fake::imap(world(Levels::Unlisted));
    let (mut s, account) = session(&imap);
    sync(&mut s, account);
    as_before(&mut s, account);
    let mine = s.run("folder.new", &json!({"parent": null, "account": account, "name": "Mine"})).unwrap()["id"].as_u64().unwrap();
    for remote in [IPTV, "INBOX.Aktuell.Aktuell.Handy"] {
        let id = folder(&s, account, remote).id;
        s.run("folder.move", &json!({"id": id, "parent": mine})).unwrap();
    }
    let parents = |s: &Session| s.mailbox.folders.iter().map(|f| (f.id, f.parent)).collect::<Vec<_>>();
    let before = parents(&s);
    sync(&mut s, account);
    assert_eq!(parents(&s), before);
}

/// A standard folder here whose mailbox the server closes keeps its job, also on a server that
/// doesn't say whose folders are whose, and holds the folders under it.
#[test]
fn a_standard_folder_whose_mailbox_is_closed_keeps_its_job() {
    for namespace in [None, Some(("INBOX.".to_string(), ".".to_string()))] {
        let mut world = world(Levels::Unlisted);
        world.namespace = namespace.clone();
        world.mailboxes.push(mailbox("INBOX.Archive", "\\HasNoChildren", &["Kept"]));
        let imap = Fake::imap(world);
        let (mut s, account) = session(&imap);
        sync(&mut s, account);
        let archive = s.mailbox.folder_of_kind(account, FolderKind::Archive).unwrap();
        assert_eq!(s.mailbox.folder(archive).map(|f| f.remote.as_str()), Some("INBOX.Archive"));
        {
            let mut world = imap.world();
            world.mailboxes.last_mut().unwrap().flags = "\\Noselect \\HasChildren".into();
            world.mailboxes.push(mailbox("INBOX.Archive.2023", "\\HasNoChildren", &["Older"]));
        }
        sync(&mut s, account);
        assert_eq!(s.mailbox.folder_of_kind(account, FolderKind::Archive), Some(archive), "{namespace:?}");
        assert_eq!(folder(&s, account, "INBOX.Archive.2023").parent, Some(archive), "{namespace:?}");
        assert!(!folder(&s, account, "INBOX.Archive").holds_only);
        assert_eq!(s.mailbox.messages_in(archive).count(), 1);
    }
}
