// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A folder deleted for good here that mail was taken out of before its server heard of that (#3545),
//! for the accounts whose folder changes go up. Results are made by hand; every name and id is
//! invented. (Against the stand-in: `apps/mailcraft/src/ews_up_flow.rs`.)

use mailcraft_model::sync::{
    ArchiveSeen, ChangeOutcome, EwsFolderDeltas, EwsMailResult, FolderChange, FolderChangeDone, FolderListing, GraphFetchResult, GraphFolder,
    GraphMailResult, MAX_FOLDER_CHANGES, MessageChange, MessageChangeDone, MessageOutcome, PlaceDone, ServerMessage, Shown,
};
use mailcraft_model::{FolderKind, Id, Message, Queued};
use serde_json::json;

use super::account::unpushed;
use super::ews_mail::{apply_ews_mail, ews_mail_request};
use super::graph_mail::{apply_graph_fetch, apply_graph_mail, graph_mail_request};
use crate::Session;
use crate::sync_driver::Waiting;

const ME: &str = "ada@example.org";
const URL: &str = "https://exchange.example.org/EWS/Exchange.asmx";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Exchange,
    Archive,
    Microsoft,
}

const KINDS: [Kind; 3] = [Kind::Exchange, Kind::Archive, Kind::Microsoft];

/// An account of a kind with Work, and Old in its Deleted Items with 2025 in it: Kickoff and Rest are
/// in Old, Plan is in 2025. A folder's server id is its name, a message's its subject.
struct Desk {
    s: Session,
    kind: Kind,
    account: Id,
}

impl Desk {
    fn new(kind: Kind) -> Desk {
        let mut s = Session::empty();
        let added = match kind {
            Kind::Microsoft => s.run("account.add", &json!({"email": ME, "kind": "microsoft"})),
            _ => s.run("account.add", &json!({"email": ME, "kind": "exchange", "ews": {"url": URL}})),
        };
        let mut account = added.unwrap()["id"].as_u64().unwrap();
        if kind == Kind::Archive {
            let seen = EwsMailResult { account, email: ME.into(), url: URL.into(), archive: Some(ArchiveSeen::Present), ..Default::default() };
            apply_ews_mail(&mut s, seen).unwrap();
            account = s.mailbox.archive_of(account).unwrap().id;
        }
        let listed = |id: &str, parent: &str| {
            let kind = if id == "Deleted Items" { FolderKind::Deleted } else { FolderKind::Custom };
            GraphFolder { id: id.into(), parent: parent.into(), name: id.into(), kind, ..Default::default() }
        };
        let folders = vec![listed("Deleted Items", ""), listed("Work", ""), listed("Old", "Deleted Items"), listed("2025", "Old")];
        if kind == Kind::Microsoft {
            let listing = Some(FolderListing { folders, complete: true });
            apply_graph_mail(&mut s, GraphMailResult { account, email: ME.into(), listing, ..Default::default() }).unwrap();
        } else {
            let folders = Some(EwsFolderDeltas { changed: folders, afresh: true, ..Default::default() });
            let result = EwsMailResult { account, email: ME.into(), url: URL.into(), folders, hierarchy: "H".into(), ..Default::default() };
            apply_ews_mail(&mut s, result).unwrap();
        }
        for (subject, folder) in [("Kickoff", "Old"), ("Rest", "Old"), ("Plan", "2025")] {
            let server = Some(ServerMessage { id: subject.into(), folder: folder.into(), ..Default::default() });
            let folder = s.mailbox.folder_by_server(account, folder).unwrap();
            let message_id = format!("{subject}@example.org");
            s.mailbox.add_message(Message { folder, subject: subject.into(), message_id, server, ..Default::default() }).unwrap();
        }
        Desk { s, kind, account }
    }

    fn folder(&self, server: &str) -> Id {
        self.s.mailbox.folder_by_server(self.account, server).unwrap()
    }

    fn message(&self, subject: &str) -> Id {
        self.s.mailbox.messages.values().find(|m| m.subject == subject).unwrap().id
    }

    /// `subject` moved or copied (`command`) into the folder `to`.
    fn put(&mut self, command: &str, subject: &str, to: Id) {
        let id = self.message(subject);
        self.s.run(command, &json!({"ids": [id], "folder": to})).unwrap();
    }

    /// Old, deleted for good.
    fn delete(&mut self) {
        let id = self.folder("Old");
        assert_eq!(self.s.run("folder.delete", &json!({"id": id})).unwrap()["permanently"], true);
    }

    /// The changes the next run asks the server for.
    fn changes(&self) -> (Vec<FolderChange>, Vec<MessageChange>) {
        if self.kind == Kind::Microsoft {
            let request = graph_mail_request(&self.s, self.account).unwrap();
            (request.changes, request.messages)
        } else {
            let request = ews_mail_request(&self.s, self.account, false).unwrap();
            (request.changes, request.messages)
        }
    }

    /// Of those, the folders to delete.
    fn deletions(&self) -> Vec<(String, Shown)> {
        let deleted = |c: FolderChange| if let FolderChange::Delete { id, shown } = c { Some((id, shown)) } else { None };
        self.changes().0.into_iter().filter_map(deleted).collect()
    }

    /// The folders to delete, and the changes of messages.
    fn asks(&self) -> (Vec<String>, Vec<MessageChange>) {
        (self.deletions().into_iter().map(|(id, _)| id).collect(), self.changes().1)
    }

    /// An online archive beside the mailbox: its account, and its folder Archived.
    fn archive(&mut self) -> (Id, Id) {
        let (account, email, url) = (self.account, ME.to_owned(), URL.to_owned());
        let seen = EwsMailResult { account, email: email.clone(), url: url.clone(), archive: Some(ArchiveSeen::Present), ..Default::default() };
        apply_ews_mail(&mut self.s, seen).unwrap();
        let archive = self.s.mailbox.archive_of(account).unwrap().id;
        let folder = GraphFolder { id: "Archived".into(), name: "Archived".into(), kind: FolderKind::Custom, ..Default::default() };
        let folders = Some(EwsFolderDeltas { changed: vec![folder], afresh: true, ..Default::default() });
        let list = EwsMailResult { account: archive, email, url, folders, hierarchy: "H".into(), ..Default::default() };
        apply_ews_mail(&mut self.s, list).unwrap();
        (archive, self.s.mailbox.folder_by_server(archive, "Archived").unwrap())
    }

    /// A folder New, which has no server's id, in another account.
    fn elsewhere(&mut self, account: serde_json::Value) -> (Id, Id) {
        let other = self.s.run("account.add", &account).unwrap()["id"].as_u64().unwrap();
        (other, self.s.mailbox.add_folder(other, None, "New").unwrap())
    }

    /// A run that was answered so.
    fn take_in(&mut self, changes: Vec<FolderChangeDone>, messages: Vec<MessageChangeDone>) {
        let (account, email) = (self.account, ME.to_owned());
        match self.kind {
            Kind::Microsoft => apply_graph_mail(&mut self.s, GraphMailResult { account, email, changes, messages, ..Default::default() }),
            _ => apply_ews_mail(&mut self.s, EwsMailResult { account, email, url: URL.into(), changes, messages, ..Default::default() }),
        }
        .unwrap();
    }

    /// A run in which each change of a message was answered with `outcome`.
    fn run(&mut self, outcome: impl Fn(&MessageChange) -> MessageOutcome) {
        let messages = self.changes().1.into_iter().map(|change| MessageChangeDone { outcome: outcome(&change), change, there: None });
        self.take_in(Vec::new(), messages.collect());
    }

    /// A run in which the server made none of the new folders: what goes into them isn't asked for.
    fn refuse_new_folders(&mut self) {
        let new = self.changes().0.into_iter().filter(|c| matches!(c, FolderChange::Create { parent_folder: None, .. }));
        let refused = |change| FolderChangeDone { change, outcome: ChangeOutcome::Refused { why: "a folder of that name is there already".into() } };
        let changes: Vec<_> = new.map(refused).collect();
        assert!(!changes.is_empty());
        self.take_in(changes, Vec::new());
    }

    /// The next run begins: a host asks for what it is to do.
    fn begin(&mut self) {
        let command = if self.kind == Kind::Microsoft { "sync.graphRequest" } else { "sync.ewsRequest" };
        self.s.run(command, &json!({"account": self.account})).unwrap();
    }

    /// Whether the end of a run at `now` is followed by one more without a wait.
    fn follows(&mut self, now: f64) -> bool {
        let count = unpushed(&self.s, self.account);
        let round = &mut self.s.driver.round;
        round.note_pushed(self.account, count, now);
        !round.pushes_due(&[Waiting { account: self.account, count }], now + 1.0).is_empty()
    }

    /// Whether a run starts at `now`, with none that has just ended.
    fn starts(&self, now: f64) -> bool {
        let count = unpushed(&self.s, self.account);
        !self.s.driver.round.pushes_due(&[Waiting { account: self.account, count }], now).is_empty()
    }
}

/// Each change made: what is moved or copied has an id of its own there.
fn made(change: &MessageChange) -> MessageOutcome {
    let (id, folder) = match change {
        MessageChange::Move { id, to, .. } | MessageChange::Copy { id, to, .. } => (format!("{id} in {to}"), to.clone()),
        _ => Default::default(),
    };
    MessageOutcome::Done { categories: None, flag: None, folder, id }
}

fn refused(_: &MessageChange) -> MessageOutcome {
    MessageOutcome::Refused { status: 403 }
}

/// Mail moved or copied out of the folder, or out of one in it.
#[test]
fn a_folder_deleted_for_good_is_deleted_there_once_the_mail_taken_out_of_it_went() {
    for kind in KINDS {
        for command in ["mail.move", "mail.copy"] {
            for subject in ["Kickoff", "Plan"] {
                let mut desk = Desk::new(kind);
                let what = format!("{kind:?}, {command}, {subject}");
                let work = desk.folder("Work");
                desk.put(command, subject, work);
                desk.delete();
                let (deletes, messages) = desk.asks();
                assert_eq!((deletes, messages.len()), (vec![], 1), "{what}: {messages:?}");
                assert_eq!(unpushed(&desk.s, desk.account), 2, "{what}: both wait");
                desk.run(made);
                let (deletes, messages) = desk.asks();
                assert_eq!((deletes, messages.len()), (vec!["Old".to_owned()], 0), "{what}: {messages:?}");
                assert!(desk.follows(1_000.0), "{what}");
                // (It wasn't answered, and nothing else went: tried again after the wait.)
                desk.run(made);
                assert!(!desk.follows(2_000.0), "{what}");
                let kept: Vec<_> = desk.s.mailbox.messages.values().map(|m| (m.subject.as_str(), m.folder)).collect();
                assert_eq!(kept, [(subject, work)], "{what}");
            }
        }
    }
}

/// Moved into a folder on this computer: the server's copy is removed once the message is safe here,
/// which it never is when it can't be fetched whole. The folder then goes at the next look.
#[test]
fn a_folder_mail_was_moved_out_of_the_account_from_waits_for_that_too() {
    for (fetched, there) in [(true, true), (false, true), (false, false)] {
        let mut desk = Desk::new(Kind::Microsoft);
        let local = desk.s.run("account.add", &json!({"email": "local@example.org", "kind": "local"})).unwrap()["id"].as_u64().unwrap();
        let kept = desk.s.mailbox.add_folder(local, None, "Kept").unwrap();
        let id = desk.message("Kickoff");
        desk.s.mailbox.message_mut(id).unwrap().unfetched = true;
        desk.put("mail.move", "Kickoff", kept);
        desk.delete();
        assert!(desk.s.mailbox.message(id).unwrap().moving_out.is_some());
        assert_eq!(desk.asks().0, Vec::<String>::new());
        assert!(!desk.follows(1_000.0));
        if fetched {
            desk.s.mailbox.message_mut(id).unwrap().moving_out = None;
        } else {
            let no = vec!["Kickoff".to_owned()];
            let (failed, missing) = if there { (no, Vec::new()) } else { (Vec::new(), no) };
            apply_graph_fetch(&mut desk.s, GraphFetchResult { account: desk.account, failed, missing, ..Default::default() }).unwrap();
            assert!(desk.starts(1_002.0), "{there}");
            // It goes after a run that was under way too. One that begins now takes it up, and what
            // that one leaves is left as ever.
            if !there {
                desk.begin();
            }
            assert_eq!(desk.follows(1_003.0), there);
        }
        assert_eq!(desk.asks().0, ["Old"], "{fetched}, {there}");
    }
}

/// Moved into a folder that another account's server has. The copy made there isn't what the deletion
/// waits for: that is the original, which goes next, with no wait, and the folder right after it.
#[test]
fn a_folder_mail_was_moved_into_another_account_from_goes_right_after_the_original() {
    let mut desk = Desk::new(Kind::Microsoft);
    let (other, _) = desk.elsewhere(json!({"email": "bob@example.org", "kind": "microsoft"}));
    let email = "bob@example.org".to_owned();
    let folders = vec![GraphFolder { id: "Theirs".into(), name: "Theirs".into(), kind: FolderKind::Custom, ..Default::default() }];
    let listing = Some(FolderListing { folders, complete: true });
    apply_graph_mail(&mut desk.s, GraphMailResult { account: other, email: email.clone(), listing, ..Default::default() }).unwrap();
    let theirs = desk.s.mailbox.folder_by_server(other, "Theirs").unwrap();
    desk.put("mail.move", "Kickoff", theirs);
    desk.delete();
    assert_eq!(desk.asks(), (vec![], vec![]));
    assert!(!desk.follows(1_000.0));
    let asked = graph_mail_request(&desk.s, other).unwrap().places;
    let outcome = MessageOutcome::Done { id: "Copy".into(), folder: "Theirs".into(), categories: None, flag: None };
    let placed: Vec<_> = asked.iter().map(|p| PlaceDone { change: p.without_data(), outcome: outcome.clone() }).collect();
    assert_eq!(placed.len(), 1);
    apply_graph_mail(&mut desk.s, GraphMailResult { account: other, email, placed, ..Default::default() }).unwrap();
    // The original is still in the folder.
    let (deletes, messages) = desk.asks();
    assert!(deletes.is_empty() && matches!(messages.as_slice(), [MessageChange::MovedOut { .. }]), "{deletes:?}, {messages:?}");
    assert!(desk.starts(1_001.0));
    desk.run(made);
    assert!(desk.follows(1_002.0));
    assert_eq!(desk.asks(), (vec!["Old".to_owned()], vec![]));
}

/// Moved into a new folder of another account, whose server refuses twice to make it: the message
/// never gets there, and nothing waits for that.
#[test]
fn a_folder_another_account_would_not_make_holds_nothing_back() {
    let mut desk = Desk::new(Kind::Microsoft);
    let account = desk.account;
    let (other, new) = desk.elsewhere(json!({"email": "bob@example.org", "kind": "microsoft"}));
    desk.put("mail.move", "Kickoff", new);
    desk.delete();
    assert!(!desk.follows(1_000.0));
    for refused in [1, 2] {
        assert_eq!(desk.asks().0, Vec::<String>::new(), "{refused}");
        let new = FolderChange::Create { folder: new, name: "New".into(), parent: String::new(), parent_folder: None };
        let outcome = ChangeOutcome::Refused { why: "not allowed".into() };
        let changes = vec![FolderChangeDone { change: new, outcome }];
        apply_graph_mail(&mut desk.s, GraphMailResult { account: other, email: "bob@example.org".into(), changes, ..Default::default() }).unwrap();
        assert_eq!(desk.starts(1_002.0), refused == 2, "{refused}");
    }
    assert_eq!((desk.account, desk.asks().0), (account, vec!["Old".to_owned()]));
}

/// An Exchange server account's folder: its server is never given the message, which leaves the old
/// folder once it is safe here. So the deletion waits for that, also when the new one isn't made.
#[test]
fn mail_moved_into_an_exchange_account_is_waited_for_whatever_becomes_of_its_folder() {
    let mut desk = Desk::new(Kind::Microsoft);
    let (other, new) = desk.elsewhere(json!({"email": "bob@example.org", "kind": "exchange", "ews": {"url": URL}}));
    for _ in 0..2 {
        let change = FolderChange::Create { folder: new, name: "New".into(), parent: String::new(), parent_folder: None };
        let changes = vec![FolderChangeDone { change, outcome: ChangeOutcome::Refused { why: "not allowed".into() } }];
        let result = EwsMailResult { account: other, email: "bob@example.org".into(), url: URL.into(), changes, ..Default::default() };
        apply_ews_mail(&mut desk.s, result).unwrap();
    }
    desk.put("mail.move", "Kickoff", new);
    desk.delete();
    let id = desk.message("Kickoff");
    assert!(desk.s.mailbox.message(id).unwrap().moving_out.is_some());
    assert_eq!(desk.asks().0, Vec::<String>::new());
    desk.s.mailbox.message_mut(id).unwrap().moving_out = None;
    assert_eq!(desk.asks().0, ["Old"]);
}

/// More deletions wait than one run asks for: one behind them that waits for nothing goes all the same.
#[test]
fn a_deletion_behind_many_that_wait_goes_all_the_same() {
    for kind in KINDS {
        let mut desk = Desk::new(kind);
        let work = desk.folder("Work");
        for n in 0..MAX_FOLDER_CHANGES {
            let (id, folder) = (format!("Mail {n}"), format!("Folder {n}"));
            let shown = Shown::of(&folder, [folder.as_str()], []);
            desk.s.mailbox.queued.push(Queued::DeleteFolder { account: desk.account, id: folder.clone(), shown });
            let server = Some(ServerMessage { id: id.clone(), folder, ..Default::default() });
            desk.s.mailbox.add_message(Message { folder: work, subject: id, server, ..Default::default() }).unwrap();
        }
        desk.delete();
        assert_eq!(desk.asks().0, ["Old"], "{kind:?}");
    }
}

/// A copy that was moved on into another account isn't made, so nothing waits for it.
#[test]
fn a_copy_that_is_no_longer_to_be_made_holds_nothing_back() {
    let mut desk = Desk::new(Kind::Exchange);
    let work = desk.folder("Work");
    desk.put("mail.copy", "Kickoff", work);
    desk.delete();
    assert_eq!(desk.asks().0, Vec::<String>::new());
    let local = desk.s.run("account.add", &json!({"email": "local@example.org", "kind": "local"})).unwrap()["id"].as_u64().unwrap();
    let kept = desk.s.mailbox.add_folder(local, None, "Kept").unwrap();
    desk.put("mail.move", "Kickoff", kept);
    assert_eq!(desk.asks(), (vec!["Old".to_owned()], vec![]));
}

/// Mail put into a new folder waits for it to be made, with one above it too. When the server
/// won't make it, beside the old one of the same name say, each would wait for the other: refused
/// twice, the folder is asked for at once, and kept there by the check before a deletion, for a
/// message to be copied too. Given another name, it is made, and all goes as for one the server has.
#[test]
fn a_new_folder_the_server_would_not_make_holds_nothing_back() {
    for kind in KINDS {
        for command in ["mail.move", "mail.copy"] {
            for inner in [false, true] {
                let mut desk = Desk::new(kind);
                let what = format!("{kind:?}, {command}, {inner}");
                let mut to = desk.s.mailbox.add_folder(desk.account, None, "Old").unwrap();
                if inner {
                    to = desk.s.mailbox.add_folder(desk.account, Some(to), "Inner").unwrap();
                }
                desk.put(command, "Kickoff", to);
                desk.delete();
                assert_eq!(desk.asks().0, Vec::<String>::new(), "{what}");
                desk.refuse_new_folders();
                assert!(!desk.follows(1_000.0), "{what}");
                assert_eq!(desk.asks().0, Vec::<String>::new(), "{what}: once may be for a reason that passes");
                desk.refuse_new_folders();
                assert!(desk.follows(2_000.0), "{what}");
                let shown = desk.deletions().into_iter().map(|(id, shown)| (id, shown.messages)).collect::<Vec<_>>();
                let mut rest = vec![Shown::key("Rest"), Shown::key("Plan")];
                rest.sort_unstable();
                assert_eq!(shown, [("Old".to_owned(), rest)], "{what}: Kickoff is mail the server has and the owner wasn't shown");
                desk.refuse_new_folders();
                assert!(!desk.follows(3_000.0), "{what}");
                let new = desk.changes().0.into_iter().find_map(|c| c.folder()).unwrap();
                desk.s.run("folder.rename", &json!({"id": new, "name": "Older"})).unwrap();
                assert_eq!(desk.asks().0, Vec::<String>::new(), "{what}");
            }
        }
    }
}

/// The server refuses the copy, which is gone here then: the message itself is all there is, and its
/// folder isn't deleted with it.
#[test]
fn a_refused_copy_keeps_the_folder_its_message_is_in() {
    for kind in KINDS {
        let mut desk = Desk::new(kind);
        let work = desk.folder("Work");
        desk.put("mail.copy", "Kickoff", work);
        desk.delete();
        desk.run(refused);
        assert!(desk.follows(1_000.0), "{kind:?}");
        let deletions = desk.deletions();
        assert_eq!(deletions.len(), 1, "{kind:?}");
        assert!(!deletions[0].1.messages.contains(&Shown::key("Kickoff")), "{kind:?}: it is mail the owner wasn't shown now");
        assert!(deletions[0].1.messages.contains(&Shown::key("Rest")), "{kind:?}");
    }
}

/// Moved out, and deleted for good where it was put: the server has it in the folder until that went.
#[test]
fn mail_moved_out_of_it_and_deleted_for_good_goes_first() {
    for kind in KINDS {
        let mut desk = Desk::new(kind);
        let bin = desk.folder("Deleted Items");
        desk.put("mail.move", "Kickoff", bin);
        desk.delete();
        let id = desk.message("Kickoff");
        desk.s.run("mail.deletePermanently", &json!({"ids": [id]})).unwrap();
        let (deletes, messages) = desk.asks();
        assert!(deletes.is_empty() && matches!(messages.as_slice(), [MessageChange::Delete { .. }]), "{kind:?}: {deletes:?} {messages:?}");
        desk.run(made);
        assert_eq!(desk.asks(), (vec!["Old".to_owned()], vec![]), "{kind:?}");
        assert!(desk.follows(1_000.0), "{kind:?}");
    }
}

/// The same when the folder it was put in is deleted too, after the first one. One deleted for good
/// where it was, before the folder, is among what the owner was shown of it: nothing waits.
#[test]
fn mail_deleted_for_good_with_the_folder_it_was_put_in_goes_first() {
    for kind in KINDS {
        let mut desk = Desk::new(kind);
        let short = desk.s.mailbox.add_folder(desk.account, None, "Short").unwrap();
        desk.put("mail.move", "Kickoff", short);
        desk.delete();
        let id = desk.message("Kickoff");
        desk.s.run("mail.deletePermanently", &json!({"ids": [id]})).unwrap();
        while desk.s.mailbox.folder(short).is_some() {
            desk.s.run("folder.delete", &json!({"id": short})).unwrap();
        }
        let (deletes, messages) = desk.asks();
        assert!(deletes.is_empty() && matches!(messages.as_slice(), [MessageChange::Delete { .. }]), "{kind:?}: {deletes:?} {messages:?}");
        desk.run(made);
        assert_eq!(desk.asks(), (vec!["Old".to_owned()], vec![]), "{kind:?}");
        assert!(desk.follows(1_000.0), "{kind:?}");

        let mut desk = Desk::new(kind);
        let id = desk.message("Kickoff");
        desk.s.run("mail.deletePermanently", &json!({"ids": [id]})).unwrap();
        desk.delete();
        assert_eq!(desk.asks().0, ["Old"], "{kind:?}");
    }
}

/// The same of mail moved out of the account: into a folder on this computer, or into another account,
/// whose server may have it already. The copy to delete is the one in the folder.
#[test]
fn mail_moved_out_of_the_account_and_deleted_for_good_goes_first() {
    for (to, placed) in [("local", false), ("microsoft", false), ("microsoft", true)] {
        let what = format!("{to}, {placed}");
        let mut desk = Desk::new(Kind::Microsoft);
        let (_, new) = desk.elsewhere(json!({"email": "bob@example.org", "kind": to}));
        desk.put("mail.move", "Kickoff", new);
        desk.delete();
        let id = desk.message("Kickoff");
        if placed {
            let server = ServerMessage { id: "Placed".into(), folder: "New there".into(), ..Default::default() };
            desk.s.mailbox.message_mut(id).unwrap().server = Some(server);
        }
        desk.s.run("mail.deletePermanently", &json!({"ids": [id]})).unwrap();
        let (deletes, messages) = desk.asks();
        assert!(deletes.is_empty(), "{what}: {deletes:?}");
        assert!(matches!(messages.as_slice(), [MessageChange::Delete { id }] if id == "Kickoff"), "{what}: {messages:?}");
        desk.run(made);
        assert_eq!(desk.asks(), (vec!["Old".to_owned()], vec![]), "{what}");
        assert!(desk.follows(1_000.0), "{what}");
    }
}

/// Moved into the online archive, and deleted for good there before the archive's run: that run
/// deletes it, out of the mailbox's folder.
#[test]
fn mail_moved_into_the_archive_and_deleted_for_good_goes_first() {
    let mut desk = Desk::new(Kind::Exchange);
    let account = desk.account;
    let (archive, archived) = desk.archive();
    desk.put("mail.move", "Kickoff", archived);
    desk.delete();
    let id = desk.message("Kickoff");
    desk.s.run("mail.deletePermanently", &json!({"ids": [id]})).unwrap();
    assert_eq!(desk.asks(), (vec![], vec![]));
    desk.account = archive;
    let (_, messages) = desk.asks();
    assert!(matches!(messages.as_slice(), [MessageChange::Delete { id }] if id == "Kickoff"), "{messages:?}");
    desk.run(made);
    desk.account = account;
    assert_eq!(desk.asks().0, ["Old"]);
    assert!(desk.starts(1_002.0));
}

/// Between a mailbox and its online archive, the archive's run moves the message, and the folder is
/// the mailbox's: its run follows at once.
#[test]
fn a_folder_mail_was_moved_into_the_archive_from_waits_for_the_archives_run() {
    // The mailbox's own run was under way beside it, or begins only now and takes the deletion up:
    // what that one leaves is left as ever.
    for beside in [true, false] {
        let mut desk = Desk::new(Kind::Exchange);
        let account = desk.account;
        let (archive, archived) = desk.archive();
        desk.put("mail.move", "Kickoff", archived);
        desk.delete();
        assert_eq!(desk.asks(), (vec![], vec![]));
        assert!(!desk.follows(1_000.0));
        desk.account = archive;
        assert_eq!(desk.asks().1.len(), 1);
        desk.run(made);
        desk.account = account;
        assert_eq!(desk.asks().0, ["Old"]);
        assert!(desk.starts(1_002.0));
        if !beside {
            desk.begin();
        }
        assert_eq!(desk.follows(1_003.0), beside);
    }
}

/// A move the server refuses has no folder here to go back to, and isn't asked again: the folder is
/// asked for then, and the server's check tells what is still in it.
#[test]
fn a_refused_move_out_of_it_holds_nothing_back() {
    for kind in KINDS {
        let mut desk = Desk::new(kind);
        let work = desk.folder("Work");
        desk.put("mail.move", "Kickoff", work);
        desk.delete();
        desk.run(refused);
        let (deletes, messages) = desk.asks();
        assert_eq!((deletes, messages.len()), (vec!["Old".to_owned()], 0), "{kind:?}: {messages:?}");
        assert!(desk.follows(1_000.0), "{kind:?}");
        desk.run(refused);
        assert!(!desk.follows(2_000.0), "{kind:?}");
    }
}

/// Another folder's deletion doesn't wait, nor does one for mail that was moved into it, or that is
/// somewhere else.
#[test]
fn only_the_folder_the_mail_is_still_in_waits() {
    for kind in KINDS {
        let mut desk = Desk::new(kind);
        let (work, inner, bin) = (desk.folder("Work"), desk.folder("2025"), desk.folder("Deleted Items"));
        desk.put("mail.move", "Plan", bin);
        desk.s.run("folder.move", &json!({"id": inner, "parent": bin})).unwrap();
        assert_eq!(desk.s.run("folder.delete", &json!({"id": inner})).unwrap()["permanently"], true);
        desk.delete();
        assert_eq!(desk.asks().0, ["Old"], "{kind:?}: 2025 waits for Plan");
        let mut desk = Desk::new(kind);
        let old = desk.folder("Old");
        let server = Some(ServerMessage { id: "Other".into(), folder: "Work".into(), ..Default::default() });
        desk.s.mailbox.add_message(Message { folder: work, subject: "Other".into(), server, ..Default::default() }).unwrap();
        desk.put("mail.move", "Other", old);
        desk.delete();
        assert_eq!(desk.asks().0, ["Old"], "{kind:?}");
    }
}
