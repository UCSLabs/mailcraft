// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! #2208 from end to end, against the in-process fake IMAP server: a folder renamed or deleted
//! on the server by another program (Gmail's web page, say) goes from the folder pane once two
//! complete listings in a row have left it out, with what is under it, and the renamed folder
//! is there under its new name with its mail. One listing alone takes nothing away, and a
//! folder holding mail that is only here stays. Nothing here leaves this machine; every message
//! is invented.
#![cfg(not(target_arch = "wasm32"))]
#![allow(dead_code)]

#[path = "../../../crates/net/src/fake.rs"]
mod fake;

use std::sync::atomic::AtomicBool;

use fake::{Fake, FakeImap, FakeMailbox, FakeMessage, ImapWorld};
use mailcraft_engine::Session;
use mailcraft_engine::cmd::account::{SyncTotals, apply_sync_part, sync_request};
use mailcraft_model::{Id, Mailbox, Message};
use serde_json::json;

const PASSWORD: &str = "hunter2";

fn eml(subject: &str, id: &str) -> Vec<u8> {
    format!(
        "From: Bob <bob@example.org>\r\nTo: Ada <ada@example.org>\r\nSubject: {subject}\r\nDate: Tue, 01 Jul 2003 10:52:37 +0200\r\n\
         Message-ID: <{id}@example.org>\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nA note.\r\n"
    )
    .into_bytes()
}

fn message(uid: u32, subject: &str) -> FakeMessage {
    FakeMessage { uid, flags: String::new(), internal_date: " 1-Jul-2003 09:52:37 +0000".into(), body: eml(subject, subject), claimed_size: None }
}

fn mailbox(raw: &str, uid_validity: u32, messages: Vec<FakeMessage>) -> FakeMailbox {
    FakeMailbox { raw: raw.into(), flags: String::new(), uid_validity, messages, refuse_open: false, next_uid: 0 }
}

struct Rig {
    imap: FakeImap,
    s: Session,
    account: Id,
}

impl Rig {
    fn new() -> Rig {
        let world = ImapWorld {
            user: "ada@example.org".into(),
            password: PASSWORD.into(),
            can_move: true,
            uidplus: true,
            mailboxes: vec![
                mailbox("INBOX", 11, vec![message(1, "Hello")]),
                mailbox("Home", 12, Vec::new()),
                mailbox("Home/Shops", 13, Vec::new()),
                mailbox("Home/Shops/Cars", 14, vec![message(1, "Car insurance"), message(2, "Tyres")]),
                mailbox("Home/Trips", 15, Vec::new()),
                mailbox("Home/Trips/Refunds", 16, vec![message(1, "Refund")]),
                mailbox("Home/Trips/Refunds/2003", 17, vec![message(1, "Old refund")]),
            ],
            ..Default::default()
        };
        let imap = Fake::imap(world);
        let mut s = Session::at(Mailbox::with_local_account("", ""), 1_800_000_000, 0);
        let servers = json!({
            "email": "ada@example.org", "displayName": "Ada",
            "incoming": {"host": "127.0.0.1", "port": imap.port, "security": "none"},
            "outgoing": {"host": "127.0.0.1", "port": 1, "security": "none"},
        });
        let account = s.run("account.add", &servers).unwrap()["id"].as_u64().unwrap();
        let mut rig = Rig { imap, s, account };
        rig.sync();
        rig
    }

    /// One Send/Receive, taken in piece by piece as the desktop app does it.
    fn sync(&mut self) -> Vec<String> {
        let mut request = sync_request(&self.s, self.account).unwrap();
        request.password = PASSWORD.into();
        let mut totals = SyncTotals::default();
        let s = &mut self.s;
        mailcraft_net::sync_with(&request, &AtomicBool::new(false), &mut |piece| {
            apply_sync_part(s, &mut totals, piece).unwrap();
            assert!(s.mailbox.clone().repair().is_empty(), "{:?}", s.mailbox.clone().repair());
        });
        totals.errors
    }

    /// The account's folder following server mailbox `remote`.
    fn following(&self, remote: &str) -> Option<Id> {
        self.s.mailbox.folders.iter().find(|f| f.account == self.account && f.remote == remote).map(|f| f.id)
    }

    fn named(&self, name: &str) -> Vec<Id> {
        self.s.mailbox.folders.iter().filter(|f| f.account == self.account && f.name == name).map(|f| f.id).collect()
    }

    fn subjects_in(&self, folder: Id) -> Vec<String> {
        let mut out: Vec<String> = self.s.mailbox.messages_in(folder).map(|m| m.subject.clone()).collect();
        out.sort();
        out
    }

    /// On the server: `Home/Shops/Cars` renamed to `Shops/Cars` (mail and UIDs with it), and
    /// `Home/Trips` deleted with everything under it.
    fn tidy_on_server(&mut self) {
        let mut world = self.imap.world();
        if let Some(cars) = world.mailboxes.iter_mut().find(|m| m.raw == "Home/Shops/Cars") {
            cars.raw = "Shops/Cars".into();
        }
        world.mailboxes.retain(|m| !m.raw.starts_with("Home/Trips") && m.raw != "Home/Shops");
        world.mailboxes.push(mailbox("Shops", 18, Vec::new()));
    }
}

#[test]
fn folders_renamed_or_deleted_on_the_server_go_after_two_listings() {
    let mut r = Rig::new();
    let cars = r.following("Home/Shops/Cars").unwrap();
    let refunds = r.following("Home/Trips/Refunds").unwrap();
    let older = r.following("Home/Trips/Refunds/2003").unwrap();
    assert_eq!(r.subjects_in(cars), ["Car insurance", "Tyres"]);
    r.tidy_on_server();

    // One listing without them: a listing may be wrong once; they stay, marked as not listed.
    let errors = r.sync();
    for gone in [cars, refunds, older] {
        assert!(r.s.mailbox.folder(gone).is_some_and(|f| f.unlisted), "{gone}: {errors:?}");
    }
    let new_cars = r.following("Shops/Cars").expect("the renamed folder is there under its new name");
    assert_eq!(r.subjects_in(new_cars), ["Car insurance", "Tyres"]);

    // Left out again: gone here too, with what is under them; nothing else is.
    let errors = r.sync();
    for gone in [cars, refunds, older] {
        assert!(r.s.mailbox.folder(gone).is_none(), "{gone} stays: {errors:?}");
    }
    assert!(r.following("Home/Shops").is_none() && r.following("Home/Trips").is_none(), "{errors:?}");
    assert_eq!(r.named("Cars"), [new_cars]);
    assert_eq!(r.subjects_in(new_cars), ["Car insurance", "Tyres"]);
    assert!(r.following("Home").is_some() && r.following("Shops").is_some() && r.following("INBOX").is_some());
    assert!(r.s.mailbox.messages.values().all(|m| m.subject != "Refund" && m.subject != "Old refund"));
    assert!(r.s.mailbox.folders.iter().all(|f| !f.unlisted));
}

#[test]
fn a_folder_gone_on_the_server_that_holds_mail_only_here_stays() {
    let mut r = Rig::new();
    let refunds = r.following("Home/Trips/Refunds").unwrap();
    let trips = r.following("Home/Trips").unwrap();
    // A message made here, that the server never had.
    let own = Message { account: r.account, folder: refunds, subject: "My own note".into(), ..Default::default() };
    let own = r.s.mailbox.add_message(own).unwrap();
    r.tidy_on_server();
    r.sync();
    let errors = r.sync();
    // It and the folders it lies in stay; a folder beside it that held only the server's goes.
    assert!(r.s.mailbox.message(own).is_some_and(|m| m.folder == refunds), "{errors:?}");
    assert!(r.s.mailbox.folder(refunds).is_some() && r.s.mailbox.folder(trips).is_some());
    assert!(r.following("Home/Trips/Refunds/2003").is_none());
}
