// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What was changed here of a message another program moved meanwhile (#3544), with results made by
//! hand. (Against `mailcraft-ews`'s stand-in: `apps/mailcraft/src/ews_up_flow.rs`.)

use mailcraft_model::sync::{
    ArchiveSeen, EwsFolderDeltas, EwsMailResult, EwsMessagePage, GraphFolder, GraphMessage, MessageChange, MessageChangeDone, MessageOutcome,
    ServerMessage,
};
use mailcraft_model::{FlagStatus, FolderKind, Id, Importance, Message};
use serde_json::{Value, json};

use crate::Session;
use crate::cmd::ews_mail::ews_mail_request;
use crate::cmd::ews_mail::up_tests::{piece, setup, took};

/// [`setup`], once its run has read every folder.
fn start() -> (Session, Id, Id, Id) {
    let (mut s, account, a, b) = setup();
    took(&mut s, account, EwsMailResult { whole: true, ..piece(account) });
    (s, account, a, b)
}

/// A run is asked for: of every folder, or (`light`) of the Inbox and the folder on screen.
fn ask(s: &mut Session, account: Id, light: bool) {
    s.run("sync.ewsRequest", &json!({"account": account, "light": light})).unwrap();
}

/// Kickoff (A1) as the server has it in `folder` under the id a move gave it.
fn moved(id: &str, folder: &str) -> GraphMessage {
    GraphMessage {
        server: ServerMessage { id: id.into(), folder: folder.into(), change_key: "CK2".into(), ..Default::default() },
        message_id: "A1@example.org".into(),
        subject: "Kickoff".into(),
        sent: 900,
        received: 1_000,
        ..Default::default()
    }
}

/// A folder read for the first time, to its end.
fn first_page(folder: &str, messages: Vec<GraphMessage>) -> EwsMessagePage {
    EwsMessagePage { folder: folder.into(), messages, afresh: true, last: true, state: format!("{folder}-1"), ..Default::default() }
}

/// The Inbox read on from where `setup` left it, without `removed`.
fn inbox_without(removed: &[&str]) -> EwsMessagePage {
    let removed = removed.iter().map(|id| (*id).to_owned()).collect();
    EwsMessagePage { folder: "F1".into(), removed, from: "S1".into(), last: true, state: "S2".into(), ..Default::default() }
}

/// The changes of messages the next run sends, each answered that the server has no such item.
fn gone(s: &Session, account: Id) -> Vec<MessageChangeDone> {
    let changes = ews_mail_request(s, account, false).unwrap().messages;
    assert!(!changes.is_empty());
    changes.into_iter().map(|change| MessageChangeDone { change, outcome: MessageOutcome::Gone, there: None }).collect()
}

fn under<'a>(s: &'a Session, id: &str) -> Option<&'a Message> {
    s.mailbox.messages.values().map(|m| &**m).find(|m| m.server.as_ref().is_some_and(|x| x.id == id))
}

fn errors(said: &Value) -> Vec<&str> {
    said["errors"].as_array().unwrap().iter().filter_map(Value::as_str).collect()
}

const NO_FLAG: &str = "Couldn't change the flag of 'Kickoff': the server says it no longer exists.";

/// Every mark changed here, the categories as added to and taken from what the server has now.
#[test]
fn what_was_changed_goes_onto_the_message_where_it_is_now() {
    let (mut s, account, a, _) = start();
    for command in ["mail.markRead", "mail.flag"] {
        s.run(command, &json!({"ids": [a]})).unwrap();
    }
    s.run("mail.categorize", &json!({"ids": [a], "category": "Blue category"})).unwrap();
    s.mailbox.message_mut(a).unwrap().importance = Importance::High;
    let messages = gone(&s, account);
    let said = took(&mut s, account, EwsMailResult { messages, partial: true, ..piece(account) });
    assert!(errors(&said).is_empty(), "whether it was moved isn't known yet: {said}");
    assert_eq!(s.mailbox.message(a).unwrap().flag, FlagStatus::Flagged, "as it was changed, until then");
    assert!(ews_mail_request(&s, account, false).unwrap().messages.is_empty(), "not asked again of an id the server doesn't have");
    let mut there = moved("N1", "F5");
    there.server.categories = vec!["Red category".into()];
    took(&mut s, account, EwsMailResult { pages: vec![inbox_without(&["A1"]), first_page("F5", vec![there])], partial: true, ..piece(account) });
    let said = took(&mut s, account, EwsMailResult { whole: true, ..piece(account) });
    assert!(errors(&said).is_empty(), "{said}");
    assert!(s.mailbox.message(a).is_none());
    let now = under(&s, "N1").unwrap();
    assert_eq!((now.read, now.flag, now.importance), (true, FlagStatus::Flagged, Importance::High));
    assert_eq!(now.categories, ["Red category", "Blue category"]);
    let next = ews_mail_request(&s, account, false).unwrap().messages;
    assert!(
        matches!(&next[..], [MessageChange::Update { id, read: Some(true), flag: Some(_), categories: Some(_), importance: Some(_), .. }] if id == "N1"),
        "{next:?}"
    );
}

/// A run that only goes up reads nothing, and says nothing: the one after it that reads tells.
#[test]
fn a_run_that_reads_nothing_leaves_it_to_the_next() {
    for deleted in [false, true] {
        let (mut s, account, a, _) = start();
        s.run("mail.flag", &json!({"ids": [a]})).unwrap();
        let messages = gone(&s, account);
        let said = took(&mut s, account, EwsMailResult { messages, ..piece(account) });
        assert!(errors(&said).is_empty(), "{said}");
        // (Stopped to make way for something else, too.)
        let said = took(&mut s, account, EwsMailResult { stopped: true, ..piece(account) });
        assert!(errors(&said).is_empty(), "{said}");
        let there = if deleted { Vec::new() } else { vec![moved("N1", "F5")] };
        let pages = vec![inbox_without(&["A1"]), first_page("F5", there)];
        let said = took(&mut s, account, EwsMailResult { pages, whole: true, ..piece(account) });
        assert!(s.mailbox.message(a).is_none());
        assert_eq!(errors(&said), if deleted { vec![NO_FLAG] } else { vec![] });
        assert_eq!(under(&s, "N1").map(|m| m.flag), (!deleted).then_some(FlagStatus::Flagged));
        let said = took(&mut s, account, EwsMailResult { whole: true, ..piece(account) });
        assert!(errors(&said).is_empty(), "said once: {said}");
    }
}

/// A run that couldn't read everything gives the change to what came in the meantime. When nothing
/// did, the message may be in what wasn't read: the third such run tells, as a folder may never be
/// read. One that was to read the Inbox and the folder on screen, or lost the connection before it
/// read any, tells nothing, however many there are.
#[test]
fn a_run_that_could_not_read_everything_tells_in_the_end() {
    let failed = |account| EwsMailResult { errors: vec!["Some folders couldn't be read from the server".into()], ..piece(account) };
    let blocked = |account| EwsMailResult { blocked: vec!["F6".into()], ..piece(account) };
    for ended in [&failed as &dyn Fn(Id) -> EwsMailResult, &blocked] {
        for deleted in [false, true] {
            let (mut s, account, a, _) = start();
            s.run("mail.flag", &json!({"ids": [a]})).unwrap();
            let messages = gone(&s, account);
            took(&mut s, account, EwsMailResult { messages, partial: true, ..piece(account) });
            for light in [true, false].repeat(5) {
                ask(&mut s, account, light);
                let pages = if light { vec![first_page("F2", Vec::new())] } else { Vec::new() };
                let said = took(&mut s, account, EwsMailResult { pages, ..failed(account) });
                assert!(!errors(&said).contains(&NO_FLAG), "{said}");
            }
            let there = if deleted { Vec::new() } else { vec![moved("N1", "F5")] };
            let mut told = Vec::new();
            for there in [there, Vec::new(), Vec::new(), Vec::new()] {
                ask(&mut s, account, false);
                let pages = vec![first_page("F5", there)];
                let said = took(&mut s, account, EwsMailResult { pages, ..ended(account) });
                told.push(errors(&said).contains(&NO_FLAG));
            }
            assert_eq!(told, [false, false, deleted, false]);
            assert_eq!(s.mailbox.message(a).unwrap().flag, FlagStatus::None, "the flag is on the other one, or can't be");
            assert_eq!(under(&s, "N1").map(|m| m.flag), (!deleted).then_some(FlagStatus::Flagged));
        }
    }
}

/// The message went in a run that couldn't read everything, and is still shown: changed only now, it
/// goes onto the one that came in that run.
#[test]
fn a_message_changed_after_it_went_is_told_of_too() {
    let (mut s, account, a, _) = start();
    ask(&mut s, account, false);
    let pages = vec![inbox_without(&["A1"]), first_page("F5", vec![moved("N1", "F5")])];
    took(&mut s, account, EwsMailResult { pages, blocked: vec!["F6".into()], ..piece(account) });
    s.run("mail.flag", &json!({"ids": [a]})).unwrap();
    let said = took(&mut s, account, EwsMailResult { whole: true, ..piece(account) });
    assert!(errors(&said).is_empty(), "{said}");
    assert_eq!(under(&s, "N1").unwrap().flag, FlagStatus::Flagged);
}

/// Another copy came while the message was still in its place, in a run that couldn't read
/// everything: the message changed and deleted there later isn't that one.
#[test]
fn a_copy_that_came_beside_it_is_given_nothing() {
    let (mut s, account, a, _) = start();
    ask(&mut s, account, false);
    took(&mut s, account, EwsMailResult { pages: vec![first_page("F5", vec![moved("N1", "F5")])], blocked: vec!["F6".into()], ..piece(account) });
    s.run("mail.flag", &json!({"ids": [a]})).unwrap();
    let messages = gone(&s, account);
    let said = took(&mut s, account, EwsMailResult { messages, pages: vec![inbox_without(&["A1"])], whole: true, ..piece(account) });
    assert_eq!(errors(&said), [NO_FLAG]);
    assert_eq!(under(&s, "N1").unwrap().flag, FlagStatus::None);
}

/// An online archive, whose runs read its Inbox and the folder on screen: one that can never be read
/// doesn't keep the change for good.
#[test]
fn an_archive_that_can_not_be_read_whole_tells_in_the_end() {
    let (mut s, account, ..) = start();
    took(&mut s, account, EwsMailResult { archive: Some(ArchiveSeen::Present), ..piece(account) });
    let archive = s.mailbox.archive_of(account).unwrap().id;
    let old = GraphFolder { id: "OLD".into(), name: "Old".into(), kind: FolderKind::Custom, ..Default::default() };
    let folders = Some(EwsFolderDeltas { changed: vec![old], afresh: true, ..Default::default() });
    let there = GraphMessage { message_id: "K9@example.org".into(), ..moved("K9", "OLD") };
    took(&mut s, archive, EwsMailResult { folders, hierarchy: "H".into(), pages: vec![first_page("OLD", vec![there])], ..piece(archive) });
    let kept = under(&s, "K9").unwrap().id;
    s.run("mail.flag", &json!({"ids": [kept]})).unwrap();
    let messages = gone(&s, archive);
    took(&mut s, archive, EwsMailResult { messages, partial: true, ..piece(archive) });
    let mut told = Vec::new();
    for _ in 0..4 {
        ask(&mut s, archive, true);
        let said = took(&mut s, archive, EwsMailResult { blocked: vec!["INBOX".into()], ..piece(archive) });
        told.push(errors(&said).contains(&NO_FLAG));
    }
    assert_eq!(told, [false, false, true, false]);
}

/// The message came in an Inbox check that gave way to another run: that it came again elsewhere is
/// of a later run all the same.
#[test]
fn a_run_that_gave_way_is_a_run() {
    let (mut s, account, _, b) = setup();
    s.end_run_unfinished(account);
    s.run("mail.flag", &json!({"ids": [b]})).unwrap();
    let there = GraphMessage { message_id: "A2@example.org".into(), ..moved("N2", "F5") };
    let messages = gone(&s, account);
    let pages = vec![inbox_without(&["A2"]), first_page("F5", vec![there])];
    let said = took(&mut s, account, EwsMailResult { messages, pages, whole: true, ..piece(account) });
    assert!(errors(&said).is_empty(), "{said}");
    assert_eq!(under(&s, "N2").unwrap().flag, FlagStatus::Flagged);
}

/// MailCraft was closed while the change waited: the first whole run tells all the same.
#[test]
fn a_change_that_waited_over_a_restart_is_not_lost_without_a_word() {
    for deleted in [false, true] {
        let (mut s, account, a, _) = start();
        s.run("mail.flag", &json!({"ids": [a]})).unwrap();
        let messages = gone(&s, account);
        took(&mut s, account, EwsMailResult { messages, ..piece(account) });
        s.ews_moved.clear();
        let there = if deleted { Vec::new() } else { vec![moved("N1", "F5")] };
        let pages = vec![inbox_without(&["A1"]), first_page("F5", there)];
        let said = took(&mut s, account, EwsMailResult { pages, whole: true, ..piece(account) });
        assert_eq!(errors(&said), if deleted { vec![NO_FLAG] } else { vec![] });
        assert_eq!(under(&s, "N1").map(|m| m.flag), (!deleted).then_some(FlagStatus::Flagged));
    }
}

/// One put back here after a refused copy that has gone from the server since is kept on this computer
/// (#451), as it is.
#[test]
fn a_message_that_is_kept_keeps_its_change() {
    for asked in [false, true] {
        let (mut s, account, a, _) = start();
        s.run("mail.flag", &json!({"ids": [a]})).unwrap();
        s.mailbox.message_mut(a).unwrap().returned = 2;
        let messages = if asked { gone(&s, account) } else { Vec::new() };
        let said = took(&mut s, account, EwsMailResult { messages, pages: vec![inbox_without(&["A1"])], whole: true, ..piece(account) });
        assert!(errors(&said).is_empty(), "{said}");
        assert_eq!(s.mailbox.message(a).unwrap().flag, FlagStatus::Flagged, "{asked}");
    }
}

/// Another program moved the message and deleted the folder it was in: it has gone here with the
/// folder before the one it was moved to is read.
#[test]
fn a_message_gone_with_its_folder_is_told_of_too() {
    for deleted in [false, true] {
        let (mut s, account, a, _) = start();
        let projects = s.mailbox.folder_by_server(account, "F5").unwrap();
        let m = s.mailbox.message_mut(a).unwrap();
        m.folder = projects;
        m.server.as_mut().unwrap().folder = "F5".into();
        s.run("mail.flag", &json!({"ids": [a]})).unwrap();
        let messages = gone(&s, account);
        let work = GraphFolder { id: "F7".into(), name: "Work".into(), ..Default::default() };
        let folders = Some(EwsFolderDeltas { changed: vec![work], deleted: vec!["F5".into()], ..Default::default() });
        took(&mut s, account, EwsMailResult { messages, folders, hierarchy: "H2".into(), partial: true, ..piece(account) });
        assert!(s.mailbox.message(a).is_none());
        let there = if deleted { Vec::new() } else { vec![moved("N1", "F7")] };
        let said = took(&mut s, account, EwsMailResult { pages: vec![first_page("F7", there)], whole: true, ..piece(account) });
        assert_eq!(errors(&said), if deleted { vec![NO_FLAG] } else { vec![] });
        assert_eq!(under(&s, "N1").map(|m| m.flag), (!deleted).then_some(FlagStatus::Flagged));
    }
}

/// Changed while the run was under way, so that the server was never asked: whichever folder is read
/// first. Of one deleted there it is said, as when the server was asked.
#[test]
fn what_was_changed_while_the_run_read_goes_along() {
    for new_first in [false, true] {
        for deleted in [false, true] {
            let (mut s, account, a, _) = start();
            let there = if deleted { Vec::new() } else { vec![moved("N1", "F5")] };
            let mut pages = [inbox_without(&["A1"]), first_page("F5", there)];
            if new_first {
                pages.reverse();
            }
            let [first, second] = pages;
            took(&mut s, account, EwsMailResult { pages: vec![first], partial: true, ..piece(account) });
            s.run("mail.flag", &json!({"ids": [a]})).unwrap();
            let said = took(&mut s, account, EwsMailResult { pages: vec![second], whole: true, ..piece(account) });
            assert_eq!(errors(&said), if deleted { vec![NO_FLAG] } else { vec![] }, "{new_first}");
            assert!(s.mailbox.message(a).is_none());
            assert_eq!(under(&s, "N1").map(|m| m.flag), (!deleted).then_some(FlagStatus::Flagged), "{new_first}");
        }
    }
}

/// A message in two folders has its `Message-ID` twice. The one that stays is given nothing; and of
/// two that went, with one that came, which one that is can't be told. Whether both have been here for
/// long or came in the run before, which was cut short.
#[test]
fn no_other_copy_of_the_message_is_given_the_change() {
    for (both_went, whole) in [(false, false), (false, true), (true, false), (true, true)] {
        let (mut s, account, a, b) = setup();
        took(&mut s, account, EwsMailResult { whole, ..piece(account) });
        s.mailbox.message_mut(b).unwrap().message_id = "A1@example.org".into();
        s.run("mail.flag", &json!({"ids": [a]})).unwrap();
        let messages = gone(&s, account);
        let (removed, there): (&[&str], _) = if both_went { (&["A1", "A2"], vec![moved("N1", "F5")]) } else { (&["A1"], Vec::new()) };
        let pages = vec![inbox_without(removed), first_page("F5", there)];
        let said = took(&mut s, account, EwsMailResult { messages, pages, whole: true, ..piece(account) });
        let now: Vec<_> = s.mailbox.messages.values().map(|m| (m.server.as_ref().map(|x| x.id.as_str()), m.flag)).collect();
        assert_eq!(errors(&said), [NO_FLAG], "{both_went}: {now:?}");
        assert!(now.iter().all(|(_, flag)| *flag == FlagStatus::None), "{both_went}: {now:?}");
    }
}

/// A message to oneself comes into the Inbox and Sent Items at once: one deleted there from the Inbox
/// is not the one in Sent Items.
#[test]
fn the_copy_in_sent_items_is_given_nothing() {
    let (mut s, account, a, _) = start();
    took(&mut s, account, EwsMailResult { pages: vec![first_page("F2", vec![moved("C1", "F2")])], ..piece(account) });
    s.run("mail.flag", &json!({"ids": [a]})).unwrap();
    let messages = gone(&s, account);
    let said = took(&mut s, account, EwsMailResult { messages, pages: vec![inbox_without(&["A1"])], whole: true, ..piece(account) });
    assert_eq!(errors(&said), [NO_FLAG]);
    assert_eq!(under(&s, "C1").unwrap().flag, FlagStatus::None);
}

/// What was done to the message in its new folder since it came stays, and what was undone here
/// while the change waited is no change any more.
#[test]
fn what_was_done_here_since_stays() {
    for undone in [false, true] {
        let (mut s, account, a, _) = start();
        s.run("mail.flag", &json!({"ids": [a]})).unwrap();
        let messages = gone(&s, account);
        took(&mut s, account, EwsMailResult { messages, pages: vec![first_page("F5", vec![moved("N1", "F5")])], partial: true, ..piece(account) });
        if undone {
            s.run("edit.undo", &json!({})).unwrap();
        } else {
            let there = under(&s, "N1").unwrap().id;
            s.mailbox.message_mut(there).unwrap().flag = FlagStatus::Complete;
        }
        let said = took(&mut s, account, EwsMailResult { pages: vec![inbox_without(&["A1"])], whole: true, ..piece(account) });
        assert!(errors(&said).is_empty(), "{said}");
        assert!(s.mailbox.message(a).is_none());
        assert_eq!(under(&s, "N1").unwrap().flag, if undone { FlagStatus::None } else { FlagStatus::Complete });
    }
}

/// The server lists the message under its id after all: the change goes up again.
#[test]
fn a_message_that_is_there_after_all_is_asked_again() {
    let (mut s, account, a, _) = start();
    s.run("mail.flag", &json!({"ids": [a]})).unwrap();
    let messages = gone(&s, account);
    let mut page = inbox_without(&[]);
    page.messages = vec![moved("A1", "F1")];
    let said = took(&mut s, account, EwsMailResult { messages, pages: vec![page], whole: true, ..piece(account) });
    assert!(errors(&said).is_empty(), "{said}");
    assert_eq!(s.mailbox.message(a).unwrap().flag, FlagStatus::Flagged);
    assert_eq!(ews_mail_request(&s, account, false).unwrap().messages.len(), 1);
}
