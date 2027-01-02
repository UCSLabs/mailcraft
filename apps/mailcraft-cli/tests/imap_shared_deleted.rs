// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Mail deleted in a mailbox shared with an account over IMAP goes into that mailbox's Deleted
//! Items (#1660), never the account's own, and never for good because it can't go there: it is
//! refused in words. The fake server names others' mailboxes as a Stalwart server does. Fake servers and invented mail only.
#![cfg(not(target_arch = "wasm32"))]

#[allow(dead_code)]
#[path = "../../../crates/net/src/fake.rs"]
mod fake;

use fake::{Fake, FakeImap, FakeMailbox, FakeMessage, ImapWorld};
use mailcraft_engine::Session;
use mailcraft_engine::cmd::account::{SyncTotals, apply_sync, apply_sync_part, sync_request};
use mailcraft_model::{FolderKind, Id, Mailbox, NO_SHARED_DELETED_ITEMS, Pending, WHOSE_FOLDER_UNKNOWN};
use serde_json::{Value, json};

const PASSWORD: &str = "hunter2";
const INBOX: &str = "Shared Folders/team@example.org/INBOX";
const ORDERS: &str = "Shared Folders/team@example.org/Orders";
const BIN: &str = "Shared Folders/team@example.org/Deleted Items";
const OWN_BIN: &str = "Deleted Items";

fn mail(uid: u32, subject: &str) -> FakeMessage {
    let body =
        format!("From: kit@example.org\r\nTo: team@example.org\r\nMessage-ID: <{subject}@example.org>\r\nSubject: {subject}\r\n\r\nHello.\r\n");
    FakeMessage { uid, flags: String::new(), internal_date: "23-Dec-2026 10:00:00 +0000".into(), body: body.into_bytes(), claimed_size: None }
}

fn mailbox(raw: &str, flags: &str, uid_validity: u32, subjects: &[&str]) -> FakeMailbox {
    let messages = (1..).zip(subjects).map(|(uid, subject)| mail(uid, subject)).collect();
    FakeMailbox { raw: raw.into(), flags: flags.into(), uid_validity, messages, refuse_open: false, next_uid: 0 }
}

struct Rig {
    imap: FakeImap,
    s: Session,
    account: Id,
}

impl Rig {
    fn new() -> Rig {
        Rig::with(|_| {})
    }

    fn with(change: impl FnOnce(&mut ImapWorld)) -> Rig {
        let mut world = ImapWorld {
            user: "grace@example.org".into(),
            password: PASSWORD.into(),
            uidplus: true,
            can_move: true,
            namespace: Some((String::new(), "/".into())),
            namespace_others: "((\"Shared Folders\" \"/\")) NIL".into(),
            mailboxes: vec![
                mailbox("INBOX", "\\HasNoChildren", 11, &["Mine"]),
                mailbox("Sent Items", "\\HasNoChildren \\Sent", 21, &[]),
                mailbox(OWN_BIN, "\\HasNoChildren \\Trash", 22, &["Old"]),
                mailbox("Shared Folders", "\\HasChildren \\Noselect", 30, &[]),
                mailbox("Shared Folders/team@example.org", "\\HasChildren \\Noselect", 31, &[]),
                mailbox(INBOX, "\\HasNoChildren", 32, &["One", "Two", "Three"]),
                mailbox(ORDERS, "\\HasNoChildren", 33, &["Order"]),
                mailbox(BIN, "\\HasNoChildren", 34, &["Gone"]),
                mailbox("Shared Folders/ivan@example.org/INBOX", "\\HasNoChildren", 35, &["Ivan"]),
            ],
            ..Default::default()
        };
        change(&mut world);
        let imap = Fake::imap(world);
        let (s, account) = session(&imap);
        let mut rig = Rig { imap, s, account };
        assert_eq!(rig.sync(), Vec::<String>::new());
        rig
    }

    fn sync(&mut self) -> Vec<String> {
        sync(&mut self.s, self.account)
    }

    /// A run taken in piece by piece as it comes, as the window does: the list before anything is
    /// told to the server.
    fn sync_in_pieces(&mut self) -> Vec<String> {
        let mut request = sync_request(&self.s, self.account).unwrap();
        request.password = PASSWORD.into();
        let (mut totals, mut said) = (SyncTotals::default(), Vec::new());
        mailcraft_net::sync_with(&request, &std::sync::atomic::AtomicBool::new(false), &mut |piece| {
            let taken = apply_sync_part(&mut self.s, &mut totals, piece).unwrap();
            said.extend(taken["errors"].as_array().into_iter().flatten().filter_map(|e| e.as_str().map(str::to_string)));
        });
        said
    }

    fn id(&self, subject: &str) -> Id {
        titled(&self.s, subject).unwrap_or_else(|| panic!("{subject} is here"))
    }

    fn folder(&self, raw: &str) -> Id {
        self.s.mailbox.folders.iter().find(|f| f.account == self.account && f.remote == raw).unwrap().id
    }

    /// The server's path of the folder the message is in here; none when it isn't here.
    fn here(&self, subject: &str) -> Option<String> {
        let m = self.s.mailbox.message(titled(&self.s, subject)?)?;
        self.s.mailbox.folder(m.folder).map(|f| f.remote.clone())
    }

    /// The mailboxes of the server that have it, one for each copy.
    fn there(&self, subject: &str) -> Vec<String> {
        let needle = format!("Subject: {subject}\r\n");
        let has = |m: &&FakeMessage| !m.has("\\Deleted") && String::from_utf8_lossy(&m.body).contains(&needle);
        self.imap.world().mailboxes.iter().flat_map(|b| b.messages.iter().filter(has).map(|_| b.raw.clone())).collect()
    }

    fn run(&mut self, command: &str, params: Value) -> Result<Value, String> {
        self.s.run(command, &params).map_err(|e| e.to_string())
    }

    /// Here and there alike in `raw`, nothing waits, and two more runs say and change nothing.
    fn at_rest(&mut self, subject: &str, raw: &str) {
        for _ in 0..2 {
            assert_eq!((self.here(subject).as_deref(), self.there(subject)), (Some(raw), vec![raw.to_string()]), "{subject}");
            assert_eq!(self.s.mailbox.pending, [], "{subject}: nothing waits");
            assert_eq!(self.sync(), Vec::<String>::new(), "{subject}");
        }
    }
}

fn titled(s: &Session, subject: &str) -> Option<Id> {
    let ids: Vec<Id> = s.mailbox.messages.values().filter(|m| m.subject == subject).map(|m| m.id).collect();
    assert!(ids.len() < 2, "{subject} is here {} times", ids.len());
    ids.first().copied()
}

fn session(imap: &FakeImap) -> (Session, Id) {
    let mut s = Session::at(Mailbox::with_local_account("", ""), 1_800_000_000, 0);
    let servers = json!({
        "email": "grace@example.org", "displayName": "Grace",
        "incoming": {"host": "127.0.0.1", "port": imap.port, "security": "none"},
        "outgoing": {"host": "127.0.0.1", "port": 1, "security": "none"},
    });
    let account = s.run("account.add", &servers).unwrap()["id"].as_u64().unwrap();
    (s, account)
}

fn sync(s: &mut Session, account: Id) -> Vec<String> {
    let mut request = sync_request(s, account).unwrap();
    request.password = PASSWORD.into();
    let result = mailcraft_net::sync(&request);
    let taken = apply_sync(s, result).unwrap();
    taken["errors"].as_array().into_iter().flatten().filter_map(|e| e.as_str().map(str::to_string)).collect()
}

#[test]
fn deleted_in_a_shared_mailbox_it_goes_into_that_mailboxs_deleted_items() {
    // (Without UIDPLUS or MOVE too: copied there, then taken away here.)
    for (can_move, uidplus) in [(true, true), (true, false), (false, true), (false, false)] {
        let mut rig = Rig::with(|world| (world.can_move, world.uidplus) = (can_move, uidplus));
        let ids = [rig.id("One"), rig.id("Order"), rig.id("Mine")];
        let done = rig.run("mail.delete", json!({"ids": ids})).unwrap();
        assert_eq!(done["permanently"], 0);
        for (subject, raw) in [("One", BIN), ("Order", BIN), ("Mine", OWN_BIN)] {
            assert_eq!(rig.here(subject).as_deref(), Some(raw), "at once");
        }
        assert_eq!(rig.sync(), Vec::<String>::new());
        for (subject, raw) in [("One", BIN), ("Order", BIN), ("Mine", OWN_BIN)] {
            rig.at_rest(subject, raw);
        }
        // Someone else who has the mailbox has them there at the next Send/Receive.
        let (mut other, account) = session(&rig.imap);
        assert_eq!(sync(&mut other, account), Vec::<String>::new());
        let m = other.mailbox.message(titled(&other, "One").unwrap()).unwrap();
        assert_eq!(other.mailbox.folder(m.folder).unwrap().remote, BIN);
    }
}

#[test]
fn deleted_from_there_it_goes_for_good() {
    let mut rig = Rig::new();
    let done = rig.run("mail.delete", json!({"ids": [rig.id("Gone")]})).unwrap();
    assert_eq!(done["permanently"], 1);
    assert_eq!(rig.sync(), Vec::<String>::new());
    assert_eq!((rig.here("Gone"), rig.there("Gone")), (None, vec![]));
}

#[test]
fn emptying_ones_own_deleted_items_leaves_the_shared_ones() {
    let mut rig = Rig::new();
    rig.run("mail.delete", json!({"ids": [rig.id("One")]})).unwrap();
    let own = rig.folder(OWN_BIN);
    assert_eq!(rig.run("folder.empty", json!({"id": own})).unwrap()["removed"], 1);
    assert_eq!(rig.sync(), Vec::<String>::new());
    assert_eq!(rig.there("Old"), Vec::<String>::new());
    rig.at_rest("One", BIN);
    rig.at_rest("Gone", BIN);
}

#[test]
fn emptying_a_shared_folder_goes_into_its_deleted_items_and_emptying_those_is_for_good() {
    let mut rig = Rig::new();
    let orders = rig.folder(ORDERS);
    rig.run("folder.empty", json!({"id": orders})).unwrap();
    assert_eq!(rig.sync(), Vec::<String>::new());
    rig.at_rest("Order", BIN);
    let bin = rig.folder(BIN);
    rig.run("folder.empty", json!({"id": bin})).unwrap();
    assert_eq!(rig.sync(), Vec::<String>::new());
    assert_eq!((rig.there("Order"), rig.there("Gone"), rig.there("Old")), (vec![], vec![], vec![OWN_BIN.to_string()]));
}

/// Without a Deleted Items to put it in, it isn't deleted: not into the owner's own, nor for good.
#[test]
fn a_shared_mailbox_without_deleted_items_here_keeps_its_mail() {
    let mut rig = Rig::new();
    let (ivan, one) = (rig.id("Ivan"), rig.id("One"));
    for ids in [vec![ivan], vec![one, ivan]] {
        assert!(rig.run("mail.delete", json!({"ids": ids})).unwrap_err().contains(NO_SHARED_DELETED_ITEMS));
    }
    // All of it or none: nothing went of the second either.
    assert_eq!(rig.s.mailbox.pending, []);
    rig.at_rest("Ivan", "Shared Folders/ivan@example.org/INBOX");
    rig.at_rest("One", INBOX);
    // Deleting it for good, when asked to, is another thing.
    rig.run("mail.deletePermanently", json!({"ids": [ivan]})).unwrap();
    assert_eq!(rig.sync(), Vec::<String>::new());
    assert_eq!(rig.there("Ivan"), Vec::<String>::new());
}

#[test]
fn the_connection_cut_between_the_steps_leaves_it_somewhere_and_ends_with_one() {
    for (can_move, command) in [(true, "MOVE"), (false, "COPY"), (false, "STORE"), (false, "EXPUNGE")] {
        for after in [false, true] {
            // (A copy the server made and couldn't say so is made again, as in any move.)
            if after && command == "COPY" {
                continue;
            }
            let mut rig = Rig::with(|world| world.can_move = can_move);
            rig.run("mail.delete", json!({"ids": [rig.id("One")]})).unwrap();
            {
                let mut world = rig.imap.world();
                let at = Some(command.to_string());
                if after { world.hang_up_after = at } else { world.hang_up_on = at }
            }
            rig.sync();
            assert!(!rig.there("One").is_empty(), "{command} {after}: it is somewhere");
            {
                let mut world = rig.imap.world();
                (world.hang_up_after, world.hang_up_on) = (None, None);
            }
            rig.sync();
            rig.sync();
            rig.at_rest("One", BIN);
        }
    }
}

#[test]
fn two_people_who_delete_it_at_once_leave_one() {
    for can_move in [true, false] {
        let mut rig = Rig::with(|world| world.can_move = can_move);
        let (mut other, account) = session(&rig.imap);
        assert_eq!(sync(&mut other, account), Vec::<String>::new());
        rig.run("mail.delete", json!({"ids": [rig.id("One")]})).unwrap();
        other.run("mail.delete", &json!({"ids": [titled(&other, "One").unwrap()]})).unwrap();
        assert_eq!(rig.sync(), Vec::<String>::new());
        for _ in 0..2 {
            assert_eq!(sync(&mut other, account), Vec::<String>::new());
            assert_eq!(other.mailbox.pending, []);
            let m = other.mailbox.message(titled(&other, "One").unwrap()).unwrap();
            assert_eq!(other.mailbox.folder(m.folder).unwrap().remote, BIN);
        }
        rig.at_rest("One", BIN);
    }
}

#[test]
fn undone_and_done_again_it_goes_back_and_forth() {
    // Before a run heard of it, and after one did.
    for told in [false, true] {
        let mut rig = Rig::new();
        rig.run("mail.delete", json!({"ids": [rig.id("One")]})).unwrap();
        if told {
            rig.sync();
        }
        rig.run("edit.undo", json!({})).unwrap();
        assert_eq!(rig.here("One").as_deref(), Some(INBOX));
        assert_eq!(rig.sync(), Vec::<String>::new());
        rig.at_rest("One", INBOX);
        rig.run("edit.redo", json!({})).unwrap();
        assert_eq!(rig.here("One").as_deref(), Some(BIN));
        assert_eq!(rig.sync(), Vec::<String>::new());
        rig.at_rest("One", BIN);
    }
}

/// Dropped on the owner's own Deleted Items, a shared mailbox's mail is deleted as well: into
/// the shared ones.
#[test]
fn dropped_on_ones_own_deleted_items_it_goes_into_the_shared_ones() {
    let mut rig = Rig::new();
    let own = rig.folder(OWN_BIN);
    rig.run("mail.move", json!({"ids": [rig.id("One"), rig.id("Mine"), rig.id("Gone")], "folder": own})).unwrap();
    assert_eq!(rig.sync(), Vec::<String>::new());
    rig.at_rest("One", BIN);
    rig.at_rest("Mine", OWN_BIN);
    rig.at_rest("Gone", BIN);
    let ivan = rig.id("Ivan");
    assert!(rig.run("mail.move", json!({"ids": [ivan], "folder": own})).unwrap_err().contains(NO_SHARED_DELETED_ITEMS));
}

#[test]
fn a_rule_deletes_into_the_shared_ones_or_not_at_all() {
    let mut rig = Rig::new();
    let account = rig.account;
    let rule =
        json!({"name": "Away", "account": account, "conditions": [{"type": "from", "value": "kit@example.org"}], "actions": [{"type": "delete"}]});
    rig.run("rules.add", rule).unwrap();
    for raw in [INBOX, BIN, "Shared Folders/ivan@example.org/INBOX"] {
        let folder = rig.folder(raw);
        rig.run("rules.run", json!({"folder": folder})).unwrap();
    }
    assert_eq!(rig.sync(), Vec::<String>::new());
    for subject in ["One", "Two", "Three", "Gone"] {
        rig.at_rest(subject, BIN);
    }
    rig.at_rest("Ivan", "Shared Folders/ivan@example.org/INBOX");
}

/// A mailbox file from before says that a folder is another's, not whose: nothing there is
/// deleted until the next Send/Receive has said.
#[test]
fn a_file_from_before_waits_for_the_next_list() {
    let mut rig = Rig::new();
    for f in &mut rig.s.mailbox.folders {
        f.shared_place = None;
    }
    let one = rig.id("One");
    rig.run("mail.delete", json!({"ids": [one]})).unwrap_err();
    rig.at_rest("One", INBOX);
    rig.run("mail.delete", json!({"ids": [one]})).unwrap();
    rig.at_rest_after_sync("One", BIN);
}

impl Rig {
    fn at_rest_after_sync(&mut self, subject: &str, raw: &str) {
        assert!(self.s.mailbox.pending.iter().any(|p| matches!(p, Pending::Move { .. })));
        assert_eq!(self.sync(), Vec::<String>::new());
        self.at_rest(subject, raw);
    }
}

#[test]
fn a_deleted_message_stays_out_of_its_conversation_and_of_a_search_of_the_mailbox() {
    let rig = Rig::new();
    let bin = rig.folder(BIN);
    assert!(rig.s.mailbox.conversation_skips(rig.account, rig.folder(INBOX)).contains(&bin));
    assert!(!rig.s.mailbox.conversation_skips(rig.account, bin).contains(&bin));
    assert_eq!(rig.s.mailbox.folder(bin).unwrap().kind, FolderKind::Custom);
}

/// After an answer that doesn't say whose folders are whose, what is deleted goes where it went
/// before: never into the account's own Deleted Items.
#[test]
fn one_bad_answer_about_the_namespaces_sends_no_deleted_mail_elsewhere() {
    let answers = [
        "{tag} NO try again later\r\n",
        "* NAMESPACE ((\"\" \"/\")) NOTHING NIL\r\n{tag} OK done\r\n",
        "* NAMESPACE NIL NIL NIL\r\n{tag} OK done\r\n",
    ];
    for answer in answers {
        let mut rig = Rig::new();
        rig.imap.world().answers = vec![("NAMESPACE".into(), answer.into())];
        assert_eq!(rig.sync(), Vec::<String>::new(), "{answer}");
        rig.run("mail.delete", json!({"ids": [rig.id("One"), rig.id("Mine")]})).unwrap();
        assert!(rig.run("mail.delete", json!({"ids": [rig.id("Ivan")]})).unwrap_err().contains(NO_SHARED_DELETED_ITEMS));
        assert_eq!((rig.here("One").as_deref(), rig.here("Mine").as_deref()), (Some(BIN), Some(OWN_BIN)), "{answer}");
        // (While the server still answers so.)
        assert_eq!(rig.sync(), Vec::<String>::new());
        rig.at_rest("One", BIN);
        rig.imap.world().answers.clear();
        assert_eq!(rig.sync(), Vec::<String>::new());
        rig.at_rest("One", BIN);
        rig.at_rest("Mine", OWN_BIN);
    }
}

/// Another folder became that mailbox's Deleted Items while a deletion waited: nothing goes into
/// the one that was, and the message goes into the one that is.
#[test]
fn a_waiting_deletion_goes_where_deleted_mail_goes_now() {
    let flagged = "Shared Folders/team@example.org/Papierkorb";
    for in_pieces in [false, true] {
        for can_move in [true, false] {
            let mut rig = Rig::with(|world| world.can_move = can_move);
            rig.run("mail.delete", json!({"ids": [rig.id("One"), rig.id("Mine")]})).unwrap();
            rig.imap.world().mailboxes.push(mailbox(flagged, "\\HasNoChildren \\Trash", 41, &[]));
            let said = if in_pieces { rig.sync_in_pieces() } else { rig.sync() };
            assert_eq!(said, Vec::<String>::new());
            assert_eq!((rig.here("One").as_deref(), rig.there("One")), (Some(flagged), vec![INBOX.to_string()]), "in pieces {in_pieces}");
            assert_eq!(rig.sync(), Vec::<String>::new());
            rig.at_rest("One", flagged);
            rig.at_rest("Mine", OWN_BIN);
            rig.at_rest("Gone", BIN);
        }
    }
}

/// The folder is for something else now and no other is for deleted mail: the message is back
/// where it was, as it can't be deleted there, and the owner is told once.
#[test]
fn a_waiting_deletion_is_called_off_when_the_mailbox_has_no_deleted_items_any_more() {
    for in_pieces in [false, true] {
        let mut rig = Rig::new();
        rig.run("mail.delete", json!({"ids": [rig.id("One"), rig.id("Two")]})).unwrap();
        rig.imap.world().mailbox(BIN).flags = "\\HasNoChildren \\Archive".into();
        let said = if in_pieces { rig.sync_in_pieces() } else { rig.sync() };
        assert_eq!(said, [format!("team@example.org: {NO_SHARED_DELETED_ITEMS}")], "in pieces {in_pieces}");
        for subject in ["One", "Two"] {
            rig.at_rest(subject, INBOX);
        }
    }
}

#[test]
fn a_deletion_that_waited_goes_into_a_renamed_deleted_items() {
    let renamed = "Shared Folders/team@example.org/Trash";
    let mut rig = Rig::new();
    rig.run("mail.delete", json!({"ids": [rig.id("One")]})).unwrap();
    rig.imap.world().mailbox(BIN).raw = renamed.into();
    rig.sync();
    rig.sync();
    rig.at_rest("One", renamed);
}

/// Run Rules Now says which rule couldn't delete what, and why.
#[test]
fn rules_run_now_say_why_they_couldnt_delete() {
    let mut rig = Rig::new();
    let from = json!([{"type": "from", "value": "kit@example.org"}]);
    let rule = json!({"name": "Away", "account": rig.account, "conditions": from, "actions": [{"type": "delete"}]});
    let id = rig.run("rules.add", rule).unwrap()["id"].clone();
    let ivan = rig.folder("Shared Folders/ivan@example.org/INBOX");
    for params in [json!({"folder": ivan}), json!({"folder": ivan, "id": id})] {
        let answer = rig.run("rules.run", params).unwrap();
        let line = format!("The rule \"Away\" couldn't move 1 message: {NO_SHARED_DELETED_ITEMS}");
        assert_eq!(answer, json!({"matched": 0, "refused": [line]}));
    }
    // Where it can, nothing more is said.
    let inbox = rig.folder(INBOX);
    assert_eq!(rig.run("rules.run", json!({"folder": inbox})).unwrap(), json!({"matched": 3}));
}

/// Its Deleted Items went from the server's list and none came in its place: the deletion waits
/// for one more list, which may have been wrong once, and is then called off, told once.
#[test]
fn a_waiting_deletion_is_called_off_once_the_deleted_items_are_gone() {
    for in_pieces in [false, true] {
        let mut rig = Rig::new();
        rig.run("mail.delete", json!({"ids": [rig.id("One"), rig.id("Two")]})).unwrap();
        rig.imap.world().mailboxes.retain(|b| b.raw != BIN);
        let run = |rig: &mut Rig| if in_pieces { rig.sync_in_pieces() } else { rig.sync() };
        assert_eq!(run(&mut rig), Vec::<String>::new(), "in pieces {in_pieces}");
        assert_eq!((rig.here("One").as_deref(), rig.there("One")), (Some(BIN), vec![INBOX.to_string()]));
        assert_eq!(run(&mut rig), [format!("team@example.org: {NO_SHARED_DELETED_ITEMS}")], "in pieces {in_pieces}");
        for subject in ["One", "Two"] {
            rig.at_rest(subject, INBOX);
        }
    }
}

/// Another came in its place only with a later list, or the folder itself came back.
#[test]
fn a_waiting_deletion_goes_into_deleted_items_that_show_in_a_later_run() {
    for raw in ["Shared Folders/team@example.org/Trash", BIN] {
        let mut rig = Rig::new();
        rig.run("mail.delete", json!({"ids": [rig.id("One")]})).unwrap();
        rig.imap.world().mailboxes.retain(|b| b.raw != BIN);
        assert_eq!(rig.sync(), Vec::<String>::new(), "{raw}");
        rig.imap.world().mailboxes.push(mailbox(raw, "\\HasNoChildren", 42, &[]));
        assert_eq!(rig.sync(), Vec::<String>::new(), "{raw}");
        rig.sync();
        rig.at_rest("One", raw);
    }
}

/// Whose folders are whose was never said in full: nothing of a shared mailbox is deleted, least
/// of all into the account's own Deleted Items, until the server says.
#[test]
fn mail_of_a_mailbox_whose_owner_was_never_said_isnt_deleted() {
    let answers = [
        "{tag} NO try again later\r\n",
        "{tag} OK done\r\n",
        "* NAMESPACE ((\"\" \"/\")) NOTHING NIL\r\n{tag} OK done\r\n",
        "* NAMESPACE ((\"\" \"/\")) ((\"Shared Folders\" \"/\") 7) NIL\r\n{tag} OK done\r\n",
    ];
    for answer in answers {
        let mut rig = Rig::with(|world| world.answers = vec![("NAMESPACE".into(), answer.into())]);
        let one = rig.id("One");
        let refused = rig.run("mail.delete", json!({"ids": [one]}));
        assert!(refused.as_ref().is_err_and(|e| e.contains(WHOSE_FOLDER_UNKNOWN)), "{answer}: {refused:?}");
        rig.at_rest("One", INBOX);
        rig.imap.world().answers.clear();
        assert_eq!(rig.sync(), Vec::<String>::new());
        rig.run("mail.delete", json!({"ids": [one]})).unwrap();
        rig.at_rest_after_sync("One", BIN);
    }
}

/// The account's own folder with an address for a name stays its own through a bad answer.
#[test]
fn one_bad_answer_about_the_namespaces_keeps_ones_own_folders_ones_own() {
    for answer in ["{tag} NO try again later\r\n", "* NAMESPACE ((\"\" \"/\")) NOTHING NIL\r\n{tag} OK done\r\n"] {
        let mut rig = Rig::with(|world| world.mailboxes.push(mailbox("news@example.org", "\\HasNoChildren", 36, &["News"])));
        rig.imap.world().answers = vec![("NAMESPACE".into(), answer.into())];
        for _ in 0..2 {
            assert_eq!(rig.sync(), Vec::<String>::new(), "{answer}");
        }
        rig.run("mail.delete", json!({"ids": [rig.id("News")]})).unwrap();
        rig.at_rest_after_sync("News", OWN_BIN);
    }
}

/// Two rules of one name are two: each says how many it couldn't move.
#[test]
fn two_rules_of_one_name_are_counted_apart() {
    let mut rig = Rig::new();
    for _ in 0..2 {
        let from = json!([{"type": "from", "value": "kit@example.org"}]);
        rig.run("rules.add", json!({"name": "Away", "account": rig.account, "conditions": from, "actions": [{"type": "delete"}]})).unwrap();
    }
    let ivan = rig.folder("Shared Folders/ivan@example.org/INBOX");
    let answer = rig.run("rules.run", json!({"folder": ivan})).unwrap();
    let line = format!("The rule \"Away\" couldn't move 1 message: {NO_SHARED_DELETED_ITEMS}");
    assert_eq!(answer, json!({"matched": 0, "refused": [line, line]}));
}

/// A deletion waits while the server's namespaces change, and with them whose mailbox each folder is
/// in: it never goes into the Deleted Items of somebody else, but where what is deleted there goes now.
#[test]
fn a_waiting_deletion_never_goes_into_somebody_elses_deleted_items() {
    let (alpha, beta) = ("Shared Folders/region/alpha/INBOX", "Shared Folders/region/beta/Trash");
    let alphas_bin = "Shared Folders/region/alpha/Deleted Items";
    let longer = "((\"Shared Folders\" \"/\") (\"Shared Folders/region\" \"/\")) NIL";
    let public = "((\"Shared Folders\" \"/\")) ((\"Shared Folders/region/alpha\" \"/\"))";
    let refused = format!("alpha: {NO_SHARED_DELETED_ITEMS}");
    let cases = [(longer, true, alphas_bin, None), (longer, false, alpha, Some(refused)), (public, false, OWN_BIN, None)];
    for in_pieces in [false, true] {
        for (now, has_bin, goes, says) in &cases {
            let mut rig = Rig::with(|world| {
                world.mailboxes.push(mailbox(alpha, "\\HasNoChildren", 51, &["Alpha"]));
                world.mailboxes.push(mailbox(beta, "\\HasNoChildren \\Trash", 52, &[]));
                if *has_bin {
                    world.mailboxes.push(mailbox(alphas_bin, "\\HasNoChildren", 53, &[]));
                }
            });
            rig.run("mail.delete", json!({"ids": [rig.id("Alpha")]})).unwrap();
            assert_eq!(rig.here("Alpha").as_deref(), Some(beta), "one owner's, as the server said");
            rig.imap.world().namespace_others = now.to_string();
            let said = if in_pieces { rig.sync_in_pieces() } else { rig.sync() };
            assert_eq!(said, says.iter().cloned().collect::<Vec<_>>(), "{goes}");
            assert_eq!((rig.here("Alpha").as_deref(), rig.there("Alpha")), (Some(*goes), vec![alpha.to_string()]), "in pieces {in_pieces}");
            assert_eq!(rig.sync(), Vec::<String>::new());
            rig.at_rest("Alpha", goes);
        }
    }
}

/// The folder it was deleted from only holds others by the time the deletion is called off: it can't
/// go back there, stays where it is on this computer, and the owner is told once.
#[test]
fn a_deletion_that_cant_go_back_is_kept_here_and_told_once() {
    let mut rig = Rig::new();
    rig.run("mail.delete", json!({"ids": [rig.id("Order")]})).unwrap();
    {
        let mut world = rig.imap.world();
        world.mailboxes.retain(|b| b.raw != BIN && b.raw != ORDERS);
        world.mailboxes.push(mailbox("Shared Folders/team@example.org/Orders/2026", "\\HasNoChildren", 61, &[]));
    }
    let said: Vec<String> = (0..4).flat_map(|_| rig.sync()).collect();
    let kept = "'Order' isn't moved on its mail server, which has moved or removed it since: it's kept on this computer only.";
    assert_eq!(said, [kept]);
    assert!(rig.s.mailbox.folder(rig.folder(ORDERS)).unwrap().holds_only, "only holds the others");
    assert_eq!((rig.here("Order").as_deref(), rig.s.mailbox.pending.len()), (Some(BIN), 0));
}

/// The account's own namespace inside the other users': what is deleted there goes into its own
/// Deleted Items.
#[test]
fn mail_of_ones_own_namespace_inside_the_others_goes_into_ones_own_deleted_items() {
    let own = "Shared Folders/grace/Projects";
    let answer = "* NAMESPACE ((\"\" \"/\") (\"Shared Folders/grace/\" \"/\")) ((\"Shared Folders\" \"/\")) NIL\r\n{tag} OK done\r\n";
    let mut rig = Rig::with(|world| {
        world.answers = vec![("NAMESPACE".into(), answer.into())];
        world.mailboxes.push(mailbox(own, "\\HasNoChildren", 71, &["Plan"]));
    });
    rig.run("mail.delete", json!({"ids": [rig.id("Plan"), rig.id("One")]})).unwrap();
    assert_eq!(rig.sync(), Vec::<String>::new());
    rig.at_rest("Plan", OWN_BIN);
    rig.at_rest("One", BIN);
}

/// Always Move answers why its rule couldn't move the mail there is, and keeps the rule.
#[test]
fn a_rule_made_from_a_message_says_why_it_couldnt_delete() {
    let mut rig = Rig::new();
    let (ivan, own) = (rig.id("Ivan"), rig.folder(OWN_BIN));
    let answer = rig.run("rules.fromMessage", json!({"id": ivan, "folder": own})).unwrap();
    let rule = rig.s.mailbox.rules.last().unwrap();
    let line = format!("The rule \"{}\" couldn't move 1 message: {NO_SHARED_DELETED_ITEMS}", rule.name);
    assert_eq!(answer, json!({"id": rule.id, "matched": 0, "refused": [line]}));
    rig.at_rest("Ivan", "Shared Folders/ivan@example.org/INBOX");
}

/// The server moved it, its answer was lost, and the Deleted Items were renamed there before the
/// next run: the copy in the renamed folder is the message's, whichever folder is read first.
#[test]
fn a_deletion_the_server_made_unheard_is_known_in_renamed_deleted_items() {
    let renamed = "Shared Folders/team@example.org/Trash";
    for (bin_first, in_pieces, uidplus) in [(false, false, true), (false, true, false), (true, false, false), (true, true, true)] {
        let mut rig = Rig::with(|world| {
            world.uidplus = uidplus;
            if bin_first {
                world.mailboxes.sort_by_key(|b| b.raw != BIN);
            }
        });
        let one = rig.id("One");
        rig.run("mail.delete", json!({"ids": [one, rig.id("Two")]})).unwrap();
        rig.imap.world().hang_up_after = Some("MOVE".into());
        // (The run goes no further than that.)
        rig.sync();
        rig.imap.world().hang_up_after = None;
        assert_eq!(rig.there("One"), [BIN], "bin first {bin_first}, in pieces {in_pieces}");
        rig.imap.world().mailbox(BIN).raw = renamed.into();
        let said = if in_pieces { rig.sync_in_pieces() } else { rig.sync() };
        assert_eq!((said, rig.id("One")), (vec![], one), "here once: bin first {bin_first}, in pieces {in_pieces}");
        rig.sync();
        rig.at_rest("One", renamed);
        rig.at_rest("Two", renamed);
    }
}
