// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! #2208: an IMAP account's folder that complete listings in a row leave out (renamed or deleted
//! on the server by another program). Nothing the owner has is lost: a folder whose mail all has
//! a copy elsewhere in the account goes, what is kept of that mail only here going to the copy;
//! one holding mail only this computer has is kept on this computer; anything still owed to the
//! server keeps it all as it is.

use mailcraft_model::sync::{ListedFolder, MovingOut, RemoteFlags, SyncResult};
use mailcraft_model::{FolderKind, Id, Mailbox, Message, Pending, Queued};
use serde_json::{Value, json};

use crate::Session;

const NOW: i64 = 1_800_000_000;

struct Rig {
    s: Session,
    account: Id,
    old: Id,
    new: Id,
}

/// An IMAP account whose server lists `INBOX` and `New`; this computer also has `Old`, which
/// the server has stopped listing.
fn rig() -> Rig {
    let mut s = Session::at(Mailbox::with_local_account("", ""), NOW, 0);
    let account =
        s.run("account.add", &json!({"email": "ada@mail.example", "incoming": {"host": "imap.mail.example"}})).unwrap()["id"].as_u64().unwrap();
    let inbox = s.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    s.mailbox.folder_mut(inbox).unwrap().remote = "INBOX".into();
    let follows = |s: &mut Session, parent: Option<Id>, name: &str, remote: &str| {
        let id = s.mailbox.add_folder(account, parent, name).unwrap();
        s.mailbox.folder_mut(id).unwrap().remote = remote.into();
        id
    };
    let old = follows(&mut s, None, "Old", "Old");
    let new = follows(&mut s, None, "New", "New");
    Rig { s, account, old, new }
}

impl Rig {
    /// A message of the server's in `folder`, as it was last synchronised.
    fn server_mail(&mut self, folder: Id, uid: u32, id: &str) -> Id {
        let mut m = Message {
            account: self.account,
            folder,
            uid,
            date: NOW - 1000,
            subject: format!("About {id}"),
            message_id: format!("<{id}@example.org>"),
            ..Default::default()
        };
        m.synced = Some(RemoteFlags::of(&m, uid));
        self.s.mailbox.add_message(m).unwrap()
    }

    /// A complete listing (or one cut short) of `names` and anything else the server has.
    fn listing(&mut self, names: &[&str], all: bool) -> Value {
        let mut listed: Vec<ListedFolder> =
            ["INBOX", "New"].iter().map(|n| ListedFolder { remote: (*n).into(), name: (*n).into(), ..Default::default() }).collect();
        listed.extend(names.iter().map(|n| ListedFolder { remote: (*n).into(), name: (*n).into(), ..Default::default() }));
        let result = SyncResult { account: self.account, email: "ada@mail.example".into(), listed, listed_all: all, ..Default::default() };
        super::account::apply_sync(&mut self.s, result).unwrap()
    }

    /// Two complete listings without `Old`; what the second said.
    fn gone_twice(&mut self) -> Vec<String> {
        let first = self.listing(&[], true);
        assert!(self.s.mailbox.folder(self.old).is_some_and(|f| f.account == self.account && f.unlisted), "one listing takes nothing away");
        assert!(!said(&first).iter().any(|l| l.contains("folder")), "{first}");
        said(&self.listing(&[], true))
    }

    /// `Old` is as it was: the account's, following its mailbox.
    fn untouched(&self) -> bool {
        self.s.mailbox.folder(self.old).is_some_and(|f| f.account == self.account && f.remote == "Old")
    }

    fn kept_here(&self) -> bool {
        let local = self.s.mailbox.accounts.iter().find(|a| a.kind == mailcraft_model::AccountKind::Local).unwrap().id;
        self.s.mailbox.folder(self.old).is_some_and(|f| f.account == local && f.remote.is_empty() && !f.unlisted)
    }
}

fn said(v: &Value) -> Vec<String> {
    v["errors"].as_array().map(|a| a.iter().filter_map(|e| e.as_str().map(String::from)).collect()).unwrap_or_default()
}

#[test]
fn a_folder_whose_mail_has_a_copy_elsewhere_goes_and_its_categories_go_to_the_copy() {
    let mut r = rig();
    let old_mail = r.server_mail(r.old, 1, "a");
    r.s.mailbox.message_mut(old_mail).unwrap().categories = vec!["Red".into()];
    r.s.mailbox.message_mut(old_mail).unwrap().pinned = true;
    let copy = r.server_mail(r.new, 5, "a");
    let said = r.gone_twice();
    assert!(r.s.mailbox.folder(r.old).is_none() && r.s.mailbox.message(old_mail).is_none());
    let c = r.s.mailbox.message(copy).unwrap();
    assert_eq!((c.categories.clone(), c.pinned), (vec!["Red".to_string()], true));
    assert!(said.iter().any(|l| l.contains("removed") && l.contains("\"Old\"")), "{said:?}");
}

#[test]
fn a_gmail_copy_in_all_mail_is_found_by_gmails_id() {
    let mut r = rig();
    let old_mail = r.server_mail(r.old, 1, "a");
    let copy = r.server_mail(r.new, 5, "b");
    for id in [old_mail, copy] {
        let m = r.s.mailbox.message_mut(id).unwrap();
        (m.gmail_id, m.message_id) = (42, String::new());
    }
    r.s.mailbox.message_mut(old_mail).unwrap().categories = vec!["Blue".into()];
    r.gone_twice();
    assert!(r.s.mailbox.folder(r.old).is_none());
    assert_eq!(r.s.mailbox.message(copy).unwrap().categories, ["Blue"]);
}

#[test]
fn an_empty_folder_goes() {
    let mut r = rig();
    r.gone_twice();
    assert!(r.s.mailbox.folder(r.old).is_none());
}

#[test]
fn mail_with_no_copy_elsewhere_is_kept_on_this_computer() {
    let mut r = rig();
    let only = r.server_mail(r.old, 1, "only");
    // A look-alike with the same Message-ID is not its copy.
    let lookalike = r.server_mail(r.new, 5, "only");
    r.s.mailbox.message_mut(lookalike).unwrap().subject = "Something else".into();
    let said = r.gone_twice();
    assert!(r.kept_here(), "{said:?}");
    let m = r.s.mailbox.message(only).unwrap();
    assert_eq!((m.folder, m.uid, m.synced), (r.old, 0, None));
    assert!(said.iter().any(|l| l.contains("kept on this computer") && l.contains("Kept from") && l.contains("\"Old\"")), "{said:?}");
    // Nothing more happens to it.
    r.listing(&[], true);
    assert!(r.kept_here() && r.s.mailbox.message(only).is_some());
}

#[test]
fn mail_changed_here_that_the_server_wasnt_told_of_is_kept() {
    for change in 0..4 {
        let mut r = rig();
        let changed = r.server_mail(r.old, 1, "a");
        r.server_mail(r.new, 5, "a");
        let m = r.s.mailbox.message_mut(changed).unwrap();
        match change {
            0 => m.read = !m.read,
            1 => m.attachments_changed_here = Some(false),
            2 => m.returned = 2,
            _ => (m.uid, m.synced) = (0, None),
        }
        r.gone_twice();
        assert!(r.kept_here(), "change {change}");
        assert!(r.s.mailbox.message(changed).is_some_and(|m| m.folder == r.old), "change {change}");
    }
}

#[test]
fn anything_still_owed_to_the_server_keeps_the_folder_as_it_is() {
    for owed in 0..5 {
        let mut r = rig();
        let m = r.server_mail(r.old, 1, "a");
        r.server_mail(r.new, 5, "a");
        let account = r.account;
        match owed {
            // A move into it, waiting to go up.
            0 => r.s.mailbox.pending.push(Pending::Move { account, message: m, from: "INBOX".into(), uid: 9, synced: None, to: r.old }),
            // A message put there from elsewhere, waiting to go up.
            1 => r.s.mailbox.queued.push(Queued::PlaceMessage { account, message: m, marker: "x".into(), copy: false, from: None }),
            // A copy made there, waiting to go up.
            2 => r.s.mailbox.queued.push(Queued::CopyMessage { account, id: "x".into(), to: "Old".into(), copy: m, marker: "x".into() }),
            // Being moved out of its account.
            3 => r.s.mailbox.message_mut(m).unwrap().moving_out = Some(MovingOut { account, id: "x".into(), ..Default::default() }),
            // A deletion out of its mailbox, waiting to go up.
            _ => r.s.mailbox.pending.push(Pending::Delete { account, from: "Old".into(), uid: 7, message_id: String::new(), seen: None }),
        }
        r.gone_twice();
        assert!(r.untouched(), "owed {owed}");
        assert!(r.s.mailbox.message(m).is_some(), "owed {owed}");
    }
}

#[test]
fn a_standard_folder_never_goes() {
    let mut r = rig();
    r.s.mailbox.folder_mut(r.old).unwrap().kind = FolderKind::Archive;
    r.gone_twice();
    assert!(r.untouched());
}

#[test]
fn a_folder_under_it_that_stays_keeps_it() {
    for listed in [true, false] {
        let mut r = rig();
        let sub = r.s.mailbox.add_folder(r.account, Some(r.old), "Sub").unwrap();
        // Still listed, or made here and not on the server yet.
        r.s.mailbox.folder_mut(sub).unwrap().remote = if listed { "Old/Sub".into() } else { String::new() };
        let subs: &[&str] = if listed { &["Old/Sub"] } else { &[] };
        r.listing(subs, true);
        r.listing(subs, true);
        assert!(r.untouched() && r.s.mailbox.folder(sub).is_some(), "listed {listed}");
    }
}

#[test]
fn a_gone_folder_goes_with_what_is_under_it() {
    let mut r = rig();
    let sub = r.s.mailbox.add_folder(r.account, Some(r.old), "Sub").unwrap();
    r.s.mailbox.folder_mut(sub).unwrap().remote = "Old/Sub".into();
    let only = r.server_mail(sub, 1, "only");
    r.gone_twice();
    // Kept on this computer whole, the tree as it was.
    assert!(r.kept_here());
    assert_eq!(r.s.mailbox.folder(sub).map(|f| (f.parent, f.remote.is_empty())), Some((Some(r.old), true)));
    assert_eq!(r.s.mailbox.message(only).map(|m| m.folder), Some(sub));
}

#[test]
fn a_listing_cut_short_counts_for_nothing() {
    let mut r = rig();
    r.listing(&[], true);
    r.listing(&[], false);
    assert!(r.untouched());
    // Named again: counted from the start.
    r.listing(&["Old"], false);
    r.listing(&[], true);
    assert!(r.untouched());
}

#[test]
fn a_folder_marked_unlisted_by_an_older_version_waits_for_two_listings_of_its_own() {
    let mut r = rig();
    r.s.mailbox.folder_mut(r.old).unwrap().unlisted = true;
    r.listing(&[], true);
    assert!(r.untouched());
    r.listing(&[], true);
    assert!(r.s.mailbox.folder(r.old).is_none());
}

#[test]
fn a_copy_in_another_gone_folder_is_no_copy() {
    let mut r = rig();
    let a = r.server_mail(r.old, 1, "a");
    let other = r.s.mailbox.add_folder(r.account, None, "Other").unwrap();
    r.s.mailbox.folder_mut(other).unwrap().remote = "Other".into();
    r.server_mail(other, 1, "a");
    // `Other` is gone too: not a copy to go to.
    r.listing(&[], true);
    r.listing(&[], true);
    assert!(r.kept_here());
    assert!(r.s.mailbox.message(a).is_some());
}
