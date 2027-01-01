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

/// The standard folders that have a mailbox of their own made on the server, by their names here.
const STANDARD: [(FolderKind, &str); 5] = [
    (FolderKind::Archive, "Archive"),
    (FolderKind::Sent, "Sent Items"),
    (FolderKind::Drafts, "Drafts"),
    (FolderKind::Deleted, "Deleted Items"),
    (FolderKind::Junk, "Junk Email"),
];

/// A server with mail in the Inbox and a folder `2023` in a level `above` that it doesn't list,
/// whose own folders are in the namespace `prefix` (`None`: it doesn't say).
fn world_with_2023_in(above: &str, delimiter: char, prefix: Option<&str>) -> ImapWorld {
    ImapWorld {
        user: "ada@example.org".into(),
        password: PASSWORD.into(),
        delimiter: Some(delimiter),
        namespace: prefix.map(|prefix| (prefix.into(), delimiter.into())),
        mailboxes: vec![
            mailbox("INBOX", "\\HasChildren", &["One", "Two"]),
            mailbox(&format!("{above}{delimiter}2023"), "\\HasNoChildren", &["Older"]),
        ],
        ..Default::default()
    }
}

/// The folders here that hold a message of this subject.
fn holding(s: &Session, subject: &str) -> Vec<Id> {
    s.mailbox.messages.values().filter(|m| m.subject == subject).map(|m| m.folder).collect()
}

/// Move the message into the standard folder, and twice a Send/Receive: it is there once, here and
/// on the server, and the folder follows `remote`.
fn files_into(s: &mut Session, account: Id, imap: &FakeImap, kind: FolderKind, subject: &str, remote: &str) {
    let to = s.mailbox.folder_of_kind(account, kind).unwrap();
    let id = s.mailbox.messages.values().find(|m| m.subject == subject).unwrap().id;
    s.run("mail.move", &json!({"ids": [id], "folder": to})).unwrap();
    for _ in 0..2 {
        assert_eq!(sync_said(s, account), Vec::<String>::new(), "{remote}: {subject}");
        assert_eq!(holding(s, subject), [to], "{remote}: {subject}");
        assert_eq!(s.mailbox.folder(to).map(|f| f.remote.as_str()), Some(remote));
        // (One copied out of its mailbox is left there marked as deleted, by a server that can't move.)
        let is = |m: &FakeMessage| !m.flags.contains("\\Deleted") && String::from_utf8_lossy(&m.body).contains(&format!("Subject: {subject}\r"));
        let has = |m: &&FakeMailbox| m.messages.iter().any(is);
        assert_eq!(imap.world().mailboxes.iter().filter(has).map(|m| m.raw.clone()).collect::<Vec<_>>(), [remote]);
    }
}

/// `2023` lies in the standard folder, and no level stands beside or in place of that one.
fn holds_2023(s: &Session, account: Id, kind: FolderKind, above: &str, delimiter: char) {
    let standard = s.mailbox.folder_of_kind(account, kind).unwrap();
    let inside = folder(s, account, &format!("{above}{delimiter}2023"));
    assert_eq!((inside.parent, inside.name.as_str()), (Some(standard), "2023"), "{above}");
    assert_eq!(s.mailbox.folders.iter().filter(|f| f.account == account && f.holds_only).count(), 0, "{above}");
}

/// A standard folder that follows no mailbox yet, where the server has a folder in the one it will
/// be made as: what is filed in it is there once, the first time and the next, also when another
/// program made the mailbox, before or after the first is filed here.
#[test]
fn a_standard_folder_has_its_mailbox_though_the_server_lists_only_a_folder_in_it() {
    for (kind, name) in STANDARD {
        for (prefix, delimiter) in [(Some(""), '/'), (None, '/'), (Some("INBOX."), '.')] {
            // By another program: not at all, before anything is filed here, or just before that goes up.
            for (made_by_another, seen) in [(false, false), (true, true), (true, false)] {
                let above = format!("{}{name}", prefix.unwrap_or_default());
                let imap = Fake::imap(world_with_2023_in(&above, delimiter, prefix));
                let (mut s, account) = session(&imap);
                sync(&mut s, account);
                if made_by_another {
                    imap.world().mailboxes.push(mailbox(&above, "\\HasChildren", &["Theirs"]));
                }
                if seen {
                    sync(&mut s, account);
                }
                files_into(&mut s, account, &imap, kind, "One", &above);
                files_into(&mut s, account, &imap, kind, "Two", &above);
                if made_by_another {
                    assert_eq!(holding(&s, "Theirs"), [s.mailbox.folder_of_kind(account, kind).unwrap()]);
                }
                holds_2023(&s, account, kind, &above, delimiter);
            }
        }
    }
}

/// A mailbox made later under another name for the job (`Trash`, above a listed `Trash/2023`) is
/// the standard folder's too, and the level that stood for it goes.
#[test]
fn a_level_gives_way_to_the_standard_folder_when_its_mailbox_is_listed() {
    for (above, kind) in [("Trash", FolderKind::Deleted), ("Sent", FolderKind::Sent), ("Spam", FolderKind::Junk), ("Archives", FolderKind::Archive)] {
        let imap = Fake::imap(world_with_2023_in(above, '/', Some("")));
        let (mut s, account) = session(&imap);
        sync(&mut s, account);
        let level = folder(&s, account, above);
        assert!(level.holds_only);
        let level = level.id;
        s.run("folder.favorite", &json!({"id": level, "value": true})).unwrap();
        imap.world().mailboxes.push(mailbox(above, "\\HasChildren", &["Theirs"]));
        sync(&mut s, account);
        let standard = s.mailbox.folder_of_kind(account, kind).unwrap();
        assert_eq!(holding(&s, "Theirs"), [standard], "{above}");
        assert!(s.mailbox.folder(level).is_none() && s.mailbox.folder(standard).is_some_and(|f| f.favorite));
        holds_2023(&s, account, kind, above, '/');
        // Nothing done before brings the level back.
        for _ in 0..3 {
            let _ = s.run("edit.undo", &json!({}));
        }
        sync(&mut s, account);
        holds_2023(&s, account, kind, above, '/');
        files_into(&mut s, account, &imap, kind, "One", above);
        files_into(&mut s, account, &imap, kind, "Two", above);
    }
}

/// A mailbox file that has the level already, as an earlier version made it beside the Archive.
#[test]
fn a_level_kept_beside_the_standard_folder_it_stands_for_gives_way() {
    for (prefix, delimiter) in [("", '/'), ("INBOX.", '.')] {
        let above = format!("{prefix}Archive");
        for archived_first in [false, true] {
            let imap = Fake::imap(world_with_2023_in(&above, delimiter, Some(prefix)));
            let (mut s, account) = session(&imap);
            sync(&mut s, account);
            let inside = folder(&s, account, &format!("{above}{delimiter}2023")).id;
            s.mailbox.folders.retain(|f| f.account != account || !f.holds_only);
            let parent = s.mailbox.folder_of_kind(account, FolderKind::Inbox).filter(|_| !prefix.is_empty());
            let level = s.mailbox.add_folder(account, parent, "Archive (2)").unwrap();
            let f = s.mailbox.folder_mut(level).unwrap();
            (f.remote, f.holds_only, f.theirs) = (above.clone(), true, Some(false));
            s.mailbox.folder_mut(inside).unwrap().parent = Some(level);
            // (And one the version before that kept at the top under its whole name.)
            let flat = format!("{above}{delimiter}2024");
            imap.world().mailboxes.push(mailbox(&flat, "\\HasNoChildren", &[]));
            let id = s.mailbox.add_folder(account, None, &flat.replace('/', " \u{203a} ")).unwrap();
            s.mailbox.folder_mut(id).unwrap().remote.clone_from(&flat);
            if !archived_first {
                sync(&mut s, account);
                holds_2023(&s, account, FolderKind::Archive, &above, delimiter);
            }
            files_into(&mut s, account, &imap, FolderKind::Archive, "One", &above);
            files_into(&mut s, account, &imap, FolderKind::Archive, "Two", &above);
            holds_2023(&s, account, FolderKind::Archive, &above, delimiter);
            assert!(s.mailbox.folder(level).is_none());
            let f = folder(&s, account, &flat);
            assert_eq!((f.id, f.parent, f.name.as_str()), (id, s.mailbox.folder_of_kind(account, FolderKind::Archive), "2024"));
        }
    }
}

/// Archiving undone, before the mailbox is made and after: the message is in the Inbox once, and
/// archives again.
#[test]
fn archiving_beside_a_folder_in_the_archive_is_undone() {
    for went_up in [false, true] {
        let imap = Fake::imap(world_with_2023_in("Archive", '/', Some("")));
        let (mut s, account) = session(&imap);
        sync(&mut s, account);
        let inbox = s.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
        let one = s.mailbox.messages.values().find(|m| m.subject == "One").unwrap().id;
        s.run("mail.archive", &json!({"ids": [one]})).unwrap();
        if went_up {
            sync(&mut s, account);
        }
        s.run("edit.undo", &json!({})).unwrap();
        for _ in 0..2 {
            sync(&mut s, account);
            assert_eq!(holding(&s, "One"), [inbox], "went up: {went_up}");
        }
        holds_2023(&s, account, FolderKind::Archive, "Archive", '/');
        files_into(&mut s, account, &imap, FolderKind::Archive, "One", "Archive");
    }
}

/// An `Archive` of others' is no place for the account's own Archive: its folders lie in a level.
#[test]
fn a_level_of_others_is_never_the_accounts_archive() {
    for top in ["Archive", "shared/Archive"] {
        let mut world = world_with_2023_in(top, '/', Some(""));
        world.namespace_others = format!("NIL ((\"{}/\" \"/\"))", top.split('/').next().unwrap_or_default());
        let imap = Fake::imap(world);
        let (mut s, account) = session(&imap);
        for _ in 0..2 {
            sync(&mut s, account);
            let archive = s.mailbox.folder_of_kind(account, FolderKind::Archive).and_then(|id| s.mailbox.folder(id)).unwrap();
            assert!(archive.remote.is_empty());
            let level = folder(&s, account, top);
            assert!(level.holds_only && level.id != archive.id);
            assert_eq!(folder(&s, account, &format!("{top}/2023")).parent, Some(level.id));
        }
    }
}

/// A mailbox listed for a standard folder that follows none yet is that folder's, at the top: no
/// empty level is made above it when the folders beside it lie elsewhere here.
#[test]
fn no_empty_level_is_made_above_a_standard_folders_mailbox() {
    let mut world = world_with_2023_in("A", '/', Some(""));
    world.mailboxes[1].raw = "A/Work".into();
    let imap = Fake::imap(world);
    let (mut s, account) = session(&imap);
    sync(&mut s, account);
    let mine = s.run("folder.new", &json!({"parent": null, "account": account, "name": "Mine"})).unwrap()["id"].as_u64().unwrap();
    let work = folder(&s, account, "A/Work").id;
    s.run("folder.move", &json!({"id": work, "parent": mine})).unwrap();
    s.mailbox.folders.retain(|f| f.remote != "A");
    imap.world().mailboxes.push(mailbox("A/Sent", "\\HasNoChildren \\Sent", &[]));
    for _ in 0..2 {
        sync(&mut s, account);
        assert_eq!(
            s.mailbox.folder_of_kind(account, FolderKind::Sent).and_then(|id| s.mailbox.folder(id)).map(|f| f.remote.as_str()),
            Some("A/Sent")
        );
        assert_eq!(tree(&s, account), ["Mine", "Mine > Work"]);
    }
}
