// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The copy of a message sent as a shared address goes into that mailbox's Sent Items when the
//! account has them in its list, and into the sender's own when it hasn't, may not put it there,
//! or can't any more (#1660): once, whatever became of the run that sent it. The fake server
//! names others' mailboxes as a Stalwart server does (`Shared Folders/<address>/...`, no
//! special-use flags there). Fake servers and invented mail only.
#![cfg(not(target_arch = "wasm32"))]

#[allow(dead_code)]
#[path = "../../../crates/net/src/fake.rs"]
mod fake;

use std::sync::atomic::AtomicBool;

use fake::{Fake, FakeImap, FakeMailbox, FakeSmtp, ImapWorld, SmtpWorld};
use mailcraft_engine::Session;
use mailcraft_engine::cmd::account::{SyncTotals, apply_sync, apply_sync_part, sync_request};
use mailcraft_model::sync::SyncResult;
use mailcraft_model::{FolderKind, Id, Mailbox, Message, Queued};
use serde_json::json;

const PASSWORD: &str = "hunter2";
const TEAM_SENT: &str = "Shared Folders/team@example.org/Sent Items";
const OWN_SENT: &str = "Sent Items";

fn mailbox(raw: &str, flags: &str, uid_validity: u32) -> FakeMailbox {
    FakeMailbox { raw: raw.into(), flags: flags.into(), uid_validity, messages: Vec::new(), refuse_open: false, next_uid: 0 }
}

fn said(taken: &serde_json::Value) -> Vec<String> {
    taken["errors"].as_array().into_iter().flatten().filter_map(|e| e.as_str().map(str::to_string)).collect()
}

struct Rig {
    imap: FakeImap,
    smtp: FakeSmtp,
    s: Session,
    account: Id,
}

impl Rig {
    fn new() -> Rig {
        Rig::with(|_| {})
    }

    /// Grace, who may send as team@example.org, on a server as `change` makes it.
    fn with(change: impl FnOnce(&mut ImapWorld)) -> Rig {
        let mut world = ImapWorld {
            user: "grace@example.org".into(),
            password: PASSWORD.into(),
            uidplus: true,
            can_move: true,
            namespace: Some((String::new(), "/".into())),
            namespace_others: "((\"Shared Folders\" \"/\")) NIL".into(),
            mailboxes: vec![
                mailbox("INBOX", "\\HasNoChildren", 11),
                mailbox(OWN_SENT, "\\HasNoChildren \\Sent", 21),
                mailbox("Deleted Items", "\\HasNoChildren \\Trash", 22),
                mailbox("Shared Folders", "\\HasChildren \\Noselect", 30),
                mailbox("Shared Folders/team@example.org", "\\HasChildren \\Noselect", 31),
                mailbox("Shared Folders/team@example.org/INBOX", "\\HasNoChildren", 32),
                mailbox(TEAM_SENT, "\\HasNoChildren", 33),
                mailbox("Shared Folders/team@example.org/Deleted Items", "\\HasNoChildren", 34),
            ],
            ..Default::default()
        };
        change(&mut world);
        let imap = Fake::imap(world);
        let smtp = Fake::smtp(SmtpWorld { user: "grace@example.org".into(), password: PASSWORD.into(), auth: true, ..Default::default() });
        let (s, account) = session(&imap, &smtp);
        let mut rig = Rig { imap, smtp, s, account };
        rig.send_as("team@example.org", "sendAs");
        // The folders follow the server's mailboxes before anything is sent.
        assert_eq!(rig.sync(), Vec::<String>::new());
        rig
    }

    fn send_as(&mut self, address: &str, kind: &str) {
        let addresses = json!({"id": self.account, "addresses": [{"email": address, "displayName": "Sales team", "kind": kind}]});
        self.s.run("account.setSenderAddresses", &addresses).unwrap();
    }

    fn send_from(&mut self, from: &str, subject: &str) -> Id {
        self.send_with(json!({"from": from, "to": "kit@example.org", "subject": subject, "body": "Hello."}))
    }

    fn send(&mut self, subject: &str) -> Id {
        self.send_from("team@example.org", subject)
    }

    fn send_with(&mut self, mut made: serde_json::Value) -> Id {
        made["account"] = json!(self.account);
        let subject = made["subject"].as_str().unwrap().to_string();
        self.s.run("mail.new", &made).unwrap();
        self.s.run("compose.send", &json!({})).unwrap();
        self.titled(&subject)
    }

    fn sync(&mut self) -> Vec<String> {
        sync(&mut self.s, self.account)
    }

    /// A run taken in piece by piece as it comes, as the window does.
    fn sync_in_pieces(&mut self) -> Vec<String> {
        let mut request = sync_request(&self.s, self.account).unwrap();
        request.password = PASSWORD.into();
        let (mut totals, mut told) = (SyncTotals::default(), Vec::new());
        mailcraft_net::sync_with(&request, &AtomicBool::new(false), &mut |piece| {
            told.extend(said(&apply_sync_part(&mut self.s, &mut totals, piece).unwrap()));
        });
        told
    }

    /// The next copy doesn't go up: the connection ends before the APPEND, or once it was made.
    fn cut(&mut self, went_up: bool) {
        let mut world = self.imap.world();
        let at = Some("APPEND".to_string());
        if went_up { world.hang_up_after = at } else { world.hang_up_on = at }
    }

    fn mend(&mut self) {
        let mut world = self.imap.world();
        (world.hang_up_after, world.hang_up_on) = (None, None);
    }

    /// A run whose pieces are taken in until `last` is, and no further.
    fn sync_cut_after(&mut self, last: impl Fn(&SyncResult) -> bool) {
        let mut request = sync_request(&self.s, self.account).unwrap();
        request.password = PASSWORD.into();
        let (mut totals, mut over) = (SyncTotals::default(), false);
        mailcraft_net::sync_with(&request, &AtomicBool::new(false), &mut |piece| {
            if over {
                return;
            }
            over = last(&piece);
            apply_sync_part(&mut self.s, &mut totals, piece).unwrap();
        });
        assert!(over, "the run never said that much");
    }

    fn titled(&self, subject: &str) -> Id {
        let ids: Vec<Id> = self.s.mailbox.messages.values().filter(|m| m.account == self.account && m.subject == subject).map(|m| m.id).collect();
        assert_eq!(ids.len(), 1, "{subject} here once");
        ids[0]
    }

    fn message(&self, id: Id) -> &Message {
        self.s.mailbox.message(id).unwrap()
    }

    /// The server's path of the folder the message is in here.
    fn lies_in(&self, id: Id) -> String {
        self.s.mailbox.folder(self.message(id).folder).unwrap().remote.clone()
    }

    fn waits(&self, id: Id) -> bool {
        self.s.mailbox.queued.iter().any(|q| matches!(q, Queued::PlaceMessage { message, .. } if *message == id))
    }

    /// The mailboxes of the server that have a copy of `subject`, one for each copy.
    fn copies(&self, subject: &str) -> Vec<String> {
        let needle = format!("Subject: {subject}\r\n");
        let has = |m: &&fake::FakeMessage| !m.has("\\Deleted") && String::from_utf8_lossy(&m.body).contains(&needle);
        self.imap.world().mailboxes.iter().flat_map(|b| b.messages.iter().filter(has).map(|_| b.raw.clone())).collect()
    }

    /// The one copy is in `raw`, the message here is that copy, and nothing waits.
    fn settled(&self, id: Id, subject: &str, raw: &str) {
        assert_eq!(self.copies(subject), [raw], "{subject}: one copy on the server");
        assert_eq!(self.lies_in(id), raw, "{subject}: shown where its copy is");
        let m = self.message(id);
        assert!(m.uid != 0 && m.synced.is_some_and(|s| s.uid == m.uid), "known by its UID there: {:?} {:?}", m.uid, m.synced);
        assert!(!self.waits(id) && m.placed.is_empty(), "nothing waits to go up");
        assert_eq!(self.titled(subject), id);
    }

    /// Two more runs tell nothing and change nothing.
    fn at_rest(&mut self, id: Id, subject: &str, raw: &str) {
        for _ in 0..2 {
            assert_eq!(self.sync(), Vec::<String>::new());
            self.settled(id, subject, raw);
        }
    }
}

fn session(imap: &FakeImap, smtp: &FakeSmtp) -> (Session, Id) {
    let mut s = Session::at(Mailbox::with_local_account("", ""), 1_800_000_000, 0);
    let servers = json!({
        "email": "grace@example.org", "displayName": "Grace",
        "incoming": {"host": "127.0.0.1", "port": imap.port, "security": "none"},
        "outgoing": {"host": "127.0.0.1", "port": smtp.port, "security": "none"},
    });
    let account = s.run("account.add", &servers).unwrap()["id"].as_u64().unwrap();
    (s, account)
}

fn sync(s: &mut Session, account: Id) -> Vec<String> {
    let mut request = sync_request(s, account).unwrap();
    request.password = PASSWORD.into();
    let result = mailcraft_net::sync(&request);
    said(&apply_sync(s, result).unwrap())
}

#[test]
fn sent_as_a_shared_mailbox_the_copy_goes_into_its_sent_items() {
    let mut rig = Rig::new();
    let id = rig.send("Offer");
    assert_eq!(rig.sync(), Vec::<String>::new());
    assert_eq!(rig.smtp.world().delivered.len(), 1);
    rig.settled(id, "Offer", TEAM_SENT);
    assert!(rig.imap.world().mailbox(TEAM_SENT).messages[0].has("\\Seen"), "marked as read");
    rig.at_rest(id, "Offer", TEAM_SENT);
    assert_eq!(rig.smtp.world().delivered.len(), 1);
    // A colleague has it at the next Send/Receive.
    let (mut other, account) = session(&rig.imap, &rig.smtp);
    assert_eq!(sync(&mut other, account), Vec::<String>::new());
    let theirs = other.mailbox.messages.values().find(|m| m.subject == "Offer").unwrap();
    assert_eq!(other.mailbox.folder(theirs.folder).unwrap().remote, TEAM_SENT);
}

#[test]
fn an_address_without_a_mailbox_here_and_an_alias_keep_the_senders_own() {
    // An alias, though a mailbox of that name is shared too.
    let mut rig = Rig::new();
    rig.send_as("team@example.org", "alias");
    let id = rig.send("Alias");
    assert_eq!(rig.sync(), Vec::<String>::new());
    rig.at_rest(id, "Alias", OWN_SENT);
    // The owner's address is matched whole: none of these is team@example.org.
    for (n, address) in ["eam@example.org", "team@example.org.example", "sales-team@example.org"].into_iter().enumerate() {
        rig.send_as(address, "sendAs");
        let subject = format!("Near {n}");
        let id = rig.send_from(address, &subject);
        assert_eq!(rig.sync(), Vec::<String>::new(), "{address}");
        rig.settled(id, &subject, OWN_SENT);
    }
    // The letter case makes no difference.
    rig.send_as("Team@Example.ORG", "sendAs");
    let id = rig.send_from("Team@Example.ORG", "Case");
    assert_eq!(rig.sync(), Vec::<String>::new());
    rig.settled(id, "Case", TEAM_SENT);
}

#[test]
fn only_a_mailbox_in_the_other_users_namespace_is_the_addresss() {
    // A folder everyone shares, and a folder of Ivan's, called as the address is.
    let mut rig = Rig::with(|world| {
        world.namespace_others = "((\"Shared Folders\" \"/\")) ((\"Public\" \"/\"))".into();
        world.mailboxes.retain(|m| !m.raw.contains("team@example.org"));
        for (n, raw) in
            ["Public/team@example.org/Sent Items", "Shared Folders/ivan@example.org/team@example.org/Sent Items", "team@example.org/Sent Items"]
                .into_iter()
                .enumerate()
        {
            world.mailboxes.push(mailbox(raw, "\\HasNoChildren", 40 + n as u32));
        }
    });
    let id = rig.send("Elsewhere");
    assert_eq!(rig.sync(), Vec::<String>::new());
    rig.at_rest(id, "Elsewhere", OWN_SENT);
}

#[test]
fn a_flag_says_which_folder_is_for_sent_mail_before_its_name_does() {
    let flagged = "Shared Folders/team@example.org/Gesendet";
    let mut rig = Rig::with(|world| world.mailboxes.push(mailbox(flagged, "\\HasNoChildren \\Sent", 41)));
    let id = rig.send("Flagged");
    assert_eq!(rig.sync(), Vec::<String>::new());
    rig.at_rest(id, "Flagged", flagged);
}

#[test]
fn a_shared_sent_items_that_refuses_the_copy_gives_it_to_the_senders_own() {
    for uidplus in [true, false] {
        let mut rig = Rig::with(|world| {
            world.uidplus = uidplus;
            world.no_right = vec![TEAM_SENT.into()];
        });
        let id = rig.send("Refused");
        let first = rig.sync();
        assert_eq!(first.len(), 1, "told once: {first:?}");
        assert!(first[0].contains("your own Sent Items") && !first[0].contains("won't be tried again"), "{first:?}");
        assert_eq!(rig.lies_in(id), OWN_SENT, "shown there at once");
        assert_eq!(rig.sync(), Vec::<String>::new());
        rig.sync();
        rig.settled(id, "Refused", OWN_SENT);
        rig.at_rest(id, "Refused", OWN_SENT);
        assert_eq!(rig.smtp.world().delivered.len(), 1);
    }
}

#[test]
fn a_shared_mailbox_without_sent_items_here_keeps_the_senders_own() {
    let mut rig = Rig::with(|world| world.mailboxes.retain(|m| m.raw != TEAM_SENT));
    let id = rig.send("Not shared");
    assert_eq!(rig.sync(), Vec::<String>::new());
    rig.at_rest(id, "Not shared", OWN_SENT);
}

#[test]
fn a_connection_cut_before_the_copy_went_up_leaves_it_waiting_for_the_shared_folder() {
    let mut rig = Rig::new();
    let id = rig.send("Cut before");
    rig.imap.world().hang_up_on = Some("APPEND".into());
    assert_eq!(rig.sync().len(), 1);
    assert_eq!(rig.copies("Cut before"), Vec::<String>::new());
    assert!(rig.waits(id));
    assert_eq!(rig.lies_in(id), TEAM_SENT, "shown where it will go");
    rig.imap.world().hang_up_on = None;
    assert_eq!(rig.sync(), Vec::<String>::new());
    rig.at_rest(id, "Cut before", TEAM_SENT);
    assert_eq!(rig.smtp.world().delivered.len(), 1);
}

#[test]
fn a_connection_cut_after_the_copy_went_up_makes_no_second_one() {
    // Also on a server whose searches find nothing by a Message-ID, as a Stalwart one's (#3021).
    for (uidplus, blind) in [(true, false), (false, false), (true, true), (false, true)] {
        let mut rig = Rig::with(|world| {
            world.uidplus = uidplus;
            world.search_blind_to = if blind { vec!["Message-ID".into()] } else { Vec::new() };
        });
        let id = rig.send("Cut after");
        rig.imap.world().hang_up_after = Some("APPEND".into());
        rig.sync();
        assert_eq!(rig.copies("Cut after"), [TEAM_SENT]);
        rig.sync();
        rig.at_rest(id, "Cut after", TEAM_SENT);
        assert_eq!(rig.smtp.world().delivered.len(), 1);
    }
}

#[test]
fn a_run_that_ends_once_the_message_went_leaves_the_copy_to_the_next() {
    let mut rig = Rig::new();
    let id = rig.send("Closed");
    rig.sync_cut_after(|piece| !piece.sent.is_empty());
    assert_eq!(rig.lies_in(id), TEAM_SENT);
    // The run went on, unheard: the copy is there.
    assert_eq!(rig.copies("Closed"), [TEAM_SENT]);
    // Kept in the file and read again.
    let kept = serde_json::to_string(&rig.s.mailbox).unwrap();
    rig.s.mailbox = serde_json::from_str(&kept).unwrap();
    assert_eq!(rig.sync(), Vec::<String>::new());
    rig.at_rest(id, "Closed", TEAM_SENT);
}

#[test]
fn a_copy_that_went_up_unheard_is_found_though_the_right_is_taken_away_since() {
    let mut rig = Rig::new();
    let id = rig.send("Found");
    rig.imap.world().hang_up_after = Some("APPEND".into());
    rig.sync();
    rig.imap.world().no_right = vec![TEAM_SENT.into()];
    assert_eq!(rig.sync(), Vec::<String>::new());
    rig.at_rest(id, "Found", TEAM_SENT);
}

#[test]
fn a_waiting_copy_whose_right_or_folder_is_taken_away_goes_to_the_senders_own() {
    for gone in [false, true] {
        let mut rig = Rig::new();
        let id = rig.send("Taken away");
        rig.imap.world().hang_up_on = Some("APPEND".into());
        rig.sync();
        {
            let mut world = rig.imap.world();
            world.hang_up_on = None;
            if gone {
                world.mailboxes.retain(|m| m.raw != TEAM_SENT);
            } else {
                world.no_right = vec![TEAM_SENT.into()];
            }
        }
        let first = rig.sync();
        assert_eq!(first.len(), 1, "gone {gone}: told once: {first:?}");
        assert!(first[0].contains("your own Sent Items"), "{first:?}");
        assert_eq!(rig.lies_in(id), OWN_SENT);
        rig.sync();
        rig.at_rest(id, "Taken away", OWN_SENT);
        assert_eq!(rig.smtp.world().delivered.len(), 1);
    }
}

#[test]
fn a_server_that_cant_take_it_for_now_is_asked_again() {
    let mut rig = Rig::new();
    let id = rig.send("Full");
    rig.imap.world().answers = vec![(format!("APPEND \"{TEAM_SENT}\""), "{tag} NO [OVERQUOTA] full just now\r\n".into())];
    assert_eq!(rig.sync().len(), 1);
    assert!(rig.waits(id));
    assert_eq!(rig.lies_in(id), TEAM_SENT);
    // Never taken: after its last try it goes to the sender's own.
    let mut told = Vec::new();
    for _ in 0..5 {
        told.extend(rig.sync());
    }
    assert!(told.iter().filter(|t| t.contains("your own Sent Items")).count() == 1, "{told:?}");
    rig.at_rest(id, "Full", OWN_SENT);
}

#[test]
fn an_account_that_keeps_no_copy_keeps_none_in_the_shared_mailbox_either() {
    let mut rig = Rig::new();
    rig.s.run("account.edit", &json!({"id": rig.account, "skipSentAppend": true})).unwrap();
    let id = rig.send("No copy");
    assert_eq!(rig.sync(), Vec::<String>::new());
    assert_eq!(rig.sync(), Vec::<String>::new());
    assert_eq!(rig.copies("No copy"), Vec::<String>::new());
    assert_eq!(rig.lies_in(id), OWN_SENT);
    assert!(!rig.waits(id));
}

#[test]
fn the_shared_copy_says_who_got_a_blind_copy_and_the_message_sent_does_not() {
    let mut rig = Rig::new();
    let made = json!({"from": "team@example.org", "to": "kit@example.org", "bcc": "hidden@example.org", "subject": "Quiet", "body": "Hello."});
    let id = rig.send_with(made);
    assert_eq!(rig.sync(), Vec::<String>::new());
    rig.settled(id, "Quiet", TEAM_SENT);
    let copy = String::from_utf8_lossy(&rig.imap.world().mailbox(TEAM_SENT).messages[0].body).into_owned();
    assert!(copy.contains("Bcc: hidden@example.org"), "{copy}");
    assert!(rig.smtp.world().delivered.iter().all(|d| !d.data.contains("Bcc:")), "nobody it went to is told");
}

#[test]
fn a_message_deleted_or_moved_on_before_its_copy_went_up_leaves_one_copy_where_it_is() {
    let mut rig = Rig::new();
    let id = rig.send("Moved on");
    rig.imap.world().hang_up_on = Some("APPEND".into());
    rig.sync();
    rig.imap.world().hang_up_on = None;
    let inbox = rig.s.mailbox.folder_of_kind(rig.account, FolderKind::Inbox).unwrap();
    rig.s.run("mail.move", &json!({"id": id, "folder": inbox})).unwrap();
    for _ in 0..3 {
        rig.sync();
    }
    assert_eq!(rig.copies("Moved on"), ["INBOX"]);
    // Deleted for good while an earlier run may have put it there: it goes from there.
    let id = rig.send("Never mind");
    rig.imap.world().hang_up_after = Some("APPEND".into());
    rig.sync();
    rig.s.run("mail.deletePermanently", &json!({"id": id})).unwrap();
    for _ in 0..3 {
        rig.sync();
    }
    assert_eq!(rig.copies("Never mind"), Vec::<String>::new());
    assert!(!rig.s.mailbox.messages.values().any(|m| m.subject == "Never mind"));
}

#[test]
fn mail_sent_as_the_team_to_oneself_arrives_as_new() {
    let mut rig = Rig::new();
    let id = rig.send_with(json!({"from": "team@example.org", "to": "grace@example.org", "subject": "To me", "body": "Hello."}));
    rig.sync();
    rig.settled(id, "To me", TEAM_SENT);
    let body = rig.imap.world().mailbox(TEAM_SENT).messages[0].body.clone();
    {
        let mut world = rig.imap.world();
        let inbox = world.mailbox("INBOX");
        let uid = 1;
        inbox.messages.push(fake::FakeMessage {
            uid,
            flags: String::new(),
            internal_date: " 1-Jul-2003 09:52:37 +0000".into(),
            body,
            claimed_size: None,
        });
    }
    let mut request = sync_request(&rig.s, rig.account).unwrap();
    request.password = PASSWORD.into();
    let taken = apply_sync(&mut rig.s, mailcraft_net::sync(&request)).unwrap();
    assert_eq!(taken["new"], json!(1), "{taken}");
    assert_eq!(rig.copies("To me").len(), 2);
}

#[test]
fn a_reply_to_ones_own_copy_in_the_shared_sent_items_goes_to_whom_it_went() {
    let mut rig = Rig::new();
    let id = rig.send("Mine");
    rig.sync();
    rig.settled(id, "Mine", TEAM_SENT);
    rig.s.run("mail.reply", &json!({"id": id})).unwrap();
    let open = rig.s.compose.as_ref().unwrap();
    assert_eq!((open.to.trim_end_matches([';', ' ']), open.from.as_str()), ("kit@example.org", "team@example.org"));
    rig.s.run("mail.resend", &json!({"id": id})).unwrap();
}

/// The server says that another folder is for sent mail now: a copy that waits stays with the one
/// it was put into, or may have been, and the next goes into the new one.
#[test]
fn a_waiting_copy_stays_with_the_folder_it_was_for_when_another_becomes_the_sent_items() {
    let flagged = "Shared Folders/team@example.org/Gesendet";
    for went_up in [false, true] {
        let mut rig = Rig::new();
        let id = rig.send("Before");
        // The run that hears of it is the one whose answer about the copy is lost.
        rig.imap.world().mailboxes.push(mailbox(flagged, "\\HasNoChildren \\Sent", 41));
        rig.cut(went_up);
        rig.sync();
        rig.mend();
        // (Sent while the first still waits.)
        let after = rig.send("After");
        assert_eq!(rig.sync(), Vec::<String>::new(), "went up {went_up}");
        rig.sync();
        rig.at_rest(id, "Before", TEAM_SENT);
        rig.at_rest(after, "After", flagged);
    }
}

#[test]
fn a_waiting_copy_follows_a_shared_sent_items_renamed_on_the_server() {
    let renamed = "Shared Folders/team@example.org/Sent Mail";
    for went_up in [false, true] {
        let mut rig = Rig::new();
        let id = rig.send("Renamed");
        rig.cut(went_up);
        rig.sync();
        rig.mend();
        rig.imap.world().mailbox(TEAM_SENT).raw = renamed.into();
        rig.sync();
        rig.sync();
        rig.at_rest(id, "Renamed", renamed);
    }
}

/// An answer that doesn't say whose folders are whose, once, changes nothing of a copy that waits.
#[test]
fn a_waiting_copy_isnt_put_elsewhere_for_one_bad_answer_about_the_namespaces() {
    let answers = [
        "{tag} NO try again later\r\n",
        "* NAMESPACE ((\"\" \"/\")) NOTHING NIL\r\n{tag} OK done\r\n",
        "* NAMESPACE NIL NIL NIL\r\n{tag} OK done\r\n",
    ];
    for answer in answers {
        for went_up in [false, true] {
            let mut rig = Rig::new();
            let id = rig.send("Unsaid");
            rig.cut(went_up);
            rig.imap.world().answers = vec![("NAMESPACE".into(), answer.into())];
            rig.sync();
            rig.mend();
            rig.imap.world().answers.clear();
            assert_eq!(rig.sync(), Vec::<String>::new(), "{answer}");
            rig.at_rest(id, "Unsaid", TEAM_SENT);
        }
    }
}

/// Moved on here while its copy may be up, and the shared Sent Items renamed there meanwhile: the
/// copy is known where it lies now and goes to where the message is, not up a second time.
#[test]
fn a_message_moved_on_finds_its_copy_in_a_renamed_shared_sent_items() {
    let renamed = "Shared Folders/team@example.org/Sent Mail";
    for went_up in [false, true] {
        let mut rig = Rig::new();
        let id = rig.send("Moved and renamed");
        rig.cut(went_up);
        rig.sync();
        rig.mend();
        let inbox = rig.s.mailbox.folder_of_kind(rig.account, FolderKind::Inbox).unwrap();
        rig.s.run("mail.move", &json!({"id": id, "folder": inbox})).unwrap();
        rig.imap.world().mailbox(TEAM_SENT).raw = renamed.into();
        for _ in 0..3 {
            rig.sync();
            assert_eq!(rig.titled("Moved and renamed"), id, "went up {went_up}: here once");
            assert_eq!(rig.lies_in(id), "INBOX");
        }
        rig.at_rest(id, "Moved and renamed", "INBOX");
    }
}

/// The copy is up, its answer lost, and another program moved it into the sender's own Sent Items
/// before the shared ones went from the list: it is known there in the run that says so.
#[test]
fn a_copy_moved_into_ones_own_sent_items_is_known_as_the_shared_ones_go() {
    let mut rig = Rig::new();
    let id = rig.send("Moved home");
    rig.cut(true);
    rig.sync();
    rig.mend();
    {
        let mut world = rig.imap.world();
        let copies = std::mem::take(&mut world.mailbox(TEAM_SENT).messages);
        assert_eq!(copies.len(), 1);
        world.mailbox(OWN_SENT).messages.extend(copies);
        world.mailboxes.retain(|b| b.raw != TEAM_SENT);
    }
    rig.sync();
    assert_eq!(rig.titled("Moved home"), id, "here once");
    rig.sync();
    rig.at_rest(id, "Moved home", OWN_SENT);
}

/// The server's namespaces change, and with them whose mailbox a shared Sent Items is in, before
/// the copy goes up, at first or once more: it never goes into somebody else's, but into the one
/// that is the address's now, or else the sender's own.
#[test]
fn a_copy_never_goes_into_a_sent_items_that_became_somebody_elses() {
    let teams = "Shared Folders/region@example.org/team@example.org/Sent Items";
    let regions = "Shared Folders/region@example.org/region@example.org/Sent Items";
    let longer = "((\"Shared Folders\" \"/\") (\"Shared Folders/region@example.org\" \"/\")) NIL";
    for (again, has_own) in [(false, false), (false, true), (true, false), (true, true)] {
        for in_pieces in [false, true] {
            let case = format!("again {again}, has its own {has_own}, in pieces {in_pieces}");
            let mut rig = Rig::with(|world| {
                world.mailboxes.push(mailbox(teams, "\\HasNoChildren \\Sent", 51));
                if has_own {
                    world.mailboxes.push(mailbox(regions, "\\HasNoChildren", 52));
                }
            });
            rig.send_as("region@example.org", "sendAs");
            let id = rig.send_from("region@example.org", "Report");
            if again {
                rig.cut(false);
                rig.sync();
                rig.mend();
                assert_eq!((rig.waits(id), rig.lies_in(id).as_str()), (true, teams), "one owner's, as the server said: {case}");
            }
            rig.imap.world().namespace_others = longer.into();
            let said = if in_pieces { rig.sync_in_pieces() } else { rig.sync() };
            let goes = if has_own { regions } else { OWN_SENT };
            assert_eq!(rig.copies("Report"), Vec::<String>::new(), "{case}");
            assert_eq!((said.len(), rig.lies_in(id).as_str()), (usize::from(!has_own), goes), "{case}: {said:?}");
            assert!(said.iter().all(|line| line.contains("your own Sent Items")), "{case}: {said:?}");
            assert_eq!(rig.sync(), Vec::<String>::new(), "{case}");
            rig.at_rest(id, "Report", goes);
            assert_eq!(rig.smtp.world().delivered.len(), 1);
        }
    }
}

/// The server says that the mailbox is everyone's now, in an answer that also names a namespace
/// with a letter beyond ASCII: whose the folder is was said, and the copy doesn't go into it.
#[test]
fn a_copy_never_goes_into_a_sent_items_that_became_everyones() {
    let everyones = "((\"Shared Folders\" \"/\")) ((\"Shared Folders/team@example.org\" \"/\") (\"Public/&AOQ-/\" \"/\"))";
    for again in [false, true] {
        for in_pieces in [false, true] {
            let case = format!("again {again}, in pieces {in_pieces}");
            let mut rig = Rig::new();
            let id = rig.send("Report");
            if again {
                rig.cut(false);
                rig.sync();
                rig.mend();
            }
            rig.imap.world().namespace_others = everyones.into();
            let said = if in_pieces { rig.sync_in_pieces() } else { rig.sync() };
            assert!(said.len() == 1 && said[0].contains("your own Sent Items"), "{case}: {said:?}");
            assert_eq!(rig.copies("Report"), Vec::<String>::new(), "{case}");
            rig.sync();
            rig.at_rest(id, "Report", OWN_SENT);
        }
    }
}

/// The account's own namespace lies inside the other users', and its Sent Items there: the copy of
/// what is sent goes into them.
#[test]
fn a_copy_goes_into_ones_own_sent_items_inside_the_others_namespace() {
    let own = "Shared Folders/grace/Gesendet";
    let answer = "* NAMESPACE ((\"\" \"/\") (\"Shared Folders/grace/\" \"/\")) ((\"Shared Folders\" \"/\")) NIL\r\n{tag} OK done\r\n";
    let mut rig = Rig::with(|world| {
        world.answers = vec![("NAMESPACE".into(), answer.into())];
        world.mailbox(OWN_SENT).raw = own.into();
    });
    let id = rig.send_from("grace@example.org", "Mine");
    assert_eq!(rig.sync(), Vec::<String>::new());
    rig.at_rest(id, "Mine", own);
}
