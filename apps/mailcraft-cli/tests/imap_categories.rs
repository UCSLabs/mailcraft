// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Categories and the forwarded mark of an IMAP account, both ways, as the server's keywords: the
//! engine's request and answer with `mailcraft_net::sync` in between, against the in-process fake
//! server.
#![cfg(not(target_arch = "wasm32"))]
#![allow(dead_code)]

#[path = "../../../crates/net/src/fake.rs"]
mod fake;

use fake::{Fake, FakeImap, FakeMailbox, FakeMessage, ImapWorld};
use mailcraft_engine::Session;
use mailcraft_engine::cmd::account::{apply_sync, sync_request, unpushed};
use mailcraft_model::{Id, Mailbox};
use serde_json::{Value, json};

const PASSWORD: &str = "hunter2";
const ANY: &str = "\\Seen \\Flagged \\Answered \\*";

fn message(uid: u32, flags: &str, subject: &str, header: &str) -> FakeMessage {
    let body = format!(
        "From: Bob <bob@example.org>\r\nTo: Ada <ada@example.org>\r\nSubject: {subject}\r\nDate: Tue, 01 Jul 2003 10:52:37 +0200\r\n\
         Message-ID: <{}@example.org>\r\n{header}\r\nThe body of {subject}.\r\n",
        subject.to_lowercase()
    );
    FakeMessage::new(uid, flags, body)
}

struct Rig {
    imap: FakeImap,
    s: Session,
    account: Id,
    /// What the last run had to tell.
    told: Vec<String>,
}

impl Rig {
    /// An account whose server says it keeps `permanent` with a message.
    fn new(permanent: &str) -> Rig {
        let imap = Fake::imap(ImapWorld {
            user: "ada@example.org".into(),
            password: PASSWORD.into(),
            can_move: true,
            uidplus: true,
            permanent_flags: permanent.into(),
            small_keywords: true,
            mailboxes: vec![
                FakeMailbox::new("INBOX", "\\HasNoChildren", 11, vec![message(1, "\\Seen", "One", ""), message(2, "", "Two", "Keywords: Sale\r\n")]),
                FakeMailbox::new("Archive", "\\HasNoChildren \\Archive", 21, Vec::new()),
                FakeMailbox::new("Trash", "\\HasNoChildren \\Trash", 41, Vec::new()),
            ],
            ..Default::default()
        });
        let mut s = Session::at(Mailbox::with_local_account("", ""), 1_800_000_000, 0);
        let server = json!({"host": "127.0.0.1", "port": imap.port, "security": "none"});
        let account = s.run("account.add", &json!({"email": "ada@example.org", "incoming": server, "outgoing": server})).unwrap()["id"].as_u64();
        let mut r = Rig { imap, s, account: account.unwrap(), told: Vec::new() };
        r.sync();
        r
    }

    fn run(&mut self, id: &str, params: Value) {
        self.s.run(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"));
    }

    fn sync(&mut self) -> Value {
        let mut request = sync_request(&self.s, self.account).unwrap();
        request.password = PASSWORD.into();
        // (The answer crosses as JSON too, from a host that isn't this process.)
        let result = mailcraft_net::sync(&request);
        let result = serde_json::from_value(serde_json::to_value(&result).unwrap()).unwrap();
        let applied = apply_sync(&mut self.s, result).unwrap();
        self.told = serde_json::from_value(applied["errors"].clone()).unwrap_or_default();
        assert!(self.s.mailbox.clone().repair().is_empty(), "{:?}", self.s.mailbox.clone().repair());
        applied
    }

    fn id(&self, subject: &str) -> Id {
        self.s.mailbox.messages.values().find(|m| m.subject == subject).map(|m| m.id).unwrap()
    }

    fn categorize(&mut self, subject: &str, category: &str, on: bool) {
        let id = self.id(subject);
        self.run("mail.categorize", json!({"id": id, "category": category, "value": on}));
    }

    fn categories(&self, subject: &str) -> Vec<String> {
        self.s.mailbox.message(self.id(subject)).unwrap().categories.clone()
    }

    fn there(&self, raw: &str, uid: u32) -> String {
        self.imap.world().mailbox(raw).messages.iter().find(|m| m.uid == uid).unwrap().flags.clone()
    }

    fn set_there(&self, raw: &str, uid: u32, flags: &str) {
        self.imap.world().mailbox(raw).messages.iter_mut().find(|m| m.uid == uid).unwrap().flags = flags.into();
    }

    fn sent(&self, text: &str) -> usize {
        self.imap.world().sent(text)
    }
}

#[test]
fn a_category_goes_up_and_only_the_difference_is_sent() {
    let mut r = Rig::new(ANY);
    r.set_there("INBOX", 1, "\\Seen $label1 other");
    r.categorize("One", "Project Red", true);
    assert_eq!(unpushed(&r.s, r.account), 1);
    r.sync();
    assert_eq!(r.there("INBOX", 1), "\\Seen $label1 other project&20red");
    // The capitals are the list's, whatever the server made of them; the other program's comes down.
    assert_eq!(r.categories("One"), ["Project Red", "other"]);
    assert_eq!((unpushed(&r.s, r.account), r.told.len()), (0, 0));

    r.categorize("One", "Project Red", false);
    r.sync();
    assert_eq!(r.there("INBOX", 1), "\\Seen $label1 other");
    assert_eq!(r.categories("One"), ["other"]);
    let stores = r.sent("UID STORE");
    assert_eq!(r.sync()["updated"], 0);
    assert_eq!((stores, r.sent("UID STORE")), (2, 2));
}

#[test]
fn what_another_program_changes_comes_down_and_a_change_waiting_here_wins() {
    let mut r = Rig::new(ANY);
    r.categorize("One", "Work", true);
    r.categorize("One", "Home", true);
    r.sync();
    // There: Home goes, Later comes. Here, not sent yet: Work goes, Red comes.
    r.set_there("INBOX", 1, "\\Seen work later junk $mdnsent");
    r.categorize("One", "Work", false);
    r.categorize("One", "Red", true);
    r.sync();
    assert_eq!(r.categories("One"), ["Red", "later"]);
    assert_eq!(r.there("INBOX", 1), "\\Seen later junk $mdnsent red");
}

#[test]
fn a_new_message_has_the_categories_its_server_has() {
    let mut r = Rig::new(ANY);
    r.run("category.set", json!({"name": "Caf\u{e9}", "color": "#ff0000"}));
    let hostile = format!("caf&c3&a9 a&0d&0ab &ff {} $junk", "x".repeat(200));
    r.imap.world().mailbox("INBOX").messages.push(message(3, &hostile, "Three", "Keywords: Work\r\n"));
    r.sync();
    assert_eq!(r.categories("Three"), ["Work", "Caf\u{e9}", "a  b", "&ff"]);
    // Not even one of the list is sent for the sender, who wrote it into the message.
    r.categorize("One", "Work", true);
    r.sync();
    assert!(!r.there("INBOX", 3).contains("work"));
    // The owner's own hand is another matter.
    r.categorize("Three", "Work", true);
    r.sync();
    assert!(r.there("INBOX", 3).contains("work"));
}

#[test]
fn a_server_that_keeps_no_keywords_is_sent_none_and_the_owner_is_told_once() {
    for permanent in ["", "\\Seen \\Flagged"] {
        let mut r = Rig::new(permanent);
        r.categorize("One", "Work", true);
        r.sync();
        assert_eq!((r.sent("UID STORE"), r.categories("One")), (0, vec!["Work".to_string()]));
        assert!(r.told.len() == 1 && r.told[0].contains("Inbox") && r.told[0].contains("this computer"), "{:?}", r.told);
        r.categorize("Two", "Work", true);
        r.sync();
        assert_eq!((r.told.len(), unpushed(&r.s, r.account), r.categories("One").len()), (0, 0, 1));
        // The marks it does keep still go.
        let two = r.id("Two");
        r.run("mail.markRead", json!({"id": two}));
        r.sync();
        assert_eq!(r.there("INBOX", 2), "\\Seen");
    }
}

#[test]
fn a_category_the_server_drops_or_refuses_is_not_lost() {
    let mut r = Rig::new(ANY);
    r.imap.world().drops = vec!["dropped".into()];
    r.imap.world().refuse = vec!["(Refused)".into()];
    for name in ["Dropped", "Refused", "Good"] {
        r.categorize("One", name, true);
    }
    r.sync();
    assert_eq!(r.there("INBOX", 1), "\\Seen good");
    assert_eq!((r.told.len(), unpushed(&r.s, r.account)), (1, 0));
    r.sync();
    assert_eq!(r.categories("One"), ["Dropped", "Refused", "Good"]);
}

#[test]
fn a_category_goes_with_a_message_moved_before_it_was_sent() {
    let mut r = Rig::new(ANY);
    r.categorize("One", "Work", true);
    let one = r.id("One");
    r.run("mail.archive", json!({"id": one}));
    r.sync();
    r.sync();
    let there = r.imap.world().mailbox("Archive").messages.iter().map(|m| m.flags.clone()).collect::<Vec<_>>();
    assert_eq!((there, r.categories("One")), (vec!["\\Seen work".to_string()], vec!["Work".to_string()]));
    assert_eq!(unpushed(&r.s, r.account), 0);
}

#[test]
fn a_category_changed_here_survives_the_server_numbering_its_mail_anew() {
    let mut r = Rig::new(ANY);
    r.categorize("One", "Work", true);
    {
        let mut world = r.imap.world();
        let inbox = world.mailbox("INBOX");
        inbox.uid_validity = 12;
        inbox.messages.iter_mut().for_each(|m| m.uid += 50);
    }
    r.sync();
    r.sync();
    assert_eq!((r.categories("One"), r.there("INBOX", 51)), (vec!["Work".to_string()], "\\Seen work".to_string()));
}

#[test]
fn undo_takes_back_what_went_up_and_nothing_the_server_added() {
    let mut r = Rig::new(ANY);
    r.categorize("One", "Work", true);
    r.sync();
    r.set_there("INBOX", 1, "\\Seen work later");
    r.sync();
    r.run("edit.undo", json!({}));
    assert_eq!(r.categories("One"), ["later"]);
    r.sync();
    assert_eq!((r.there("INBOX", 1), r.categories("One")), ("\\Seen later".to_string(), vec!["later".to_string()]));
    r.run("edit.redo", json!({}));
    r.sync();
    assert_eq!(r.there("INBOX", 1), "\\Seen later work");
    // An undo of something else leaves the categories alone.
    let one = r.id("One");
    r.run("mail.pin", json!({"id": one}));
    r.set_there("INBOX", 1, "\\Seen work");
    r.sync();
    r.run("edit.undo", json!({}));
    r.sync();
    assert_eq!((r.there("INBOX", 1), r.categories("One")), ("\\Seen work".to_string(), vec!["Work".to_string()]));
}

#[test]
fn the_forwarded_mark_goes_both_ways() {
    let mut r = Rig::new(ANY);
    let (one, two) = (r.id("One"), r.id("Two"));
    r.s.mailbox.message_mut(one).unwrap().forwarded = true;
    r.set_there("INBOX", 2, "$Forwarded");
    r.sync();
    assert_eq!(r.there("INBOX", 1), "\\Seen $forwarded");
    assert!(r.s.mailbox.message(two).unwrap().forwarded && r.categories("Two") == ["Sale"]);
    r.set_there("INBOX", 2, "");
    r.sync();
    assert!(!r.s.mailbox.message(two).unwrap().forwarded);
}

#[test]
fn what_the_server_said_is_kept_in_the_mailbox_file() {
    let mut r = Rig::new(ANY);
    r.categorize("One", "Work", true);
    r.sync();
    let one = r.id("One");
    let kept: Mailbox = serde_json::from_value(serde_json::to_value(&r.s.mailbox).unwrap()).unwrap();
    assert_eq!(kept.message(one).unwrap().keywords.words, r.s.mailbox.message(one).unwrap().keywords.words);
    assert!(!kept.message(one).unwrap().keywords.is_empty());
}
