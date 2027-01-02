// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What was changed here of a message another program moved meanwhile (#3544), with results made by
//! hand. (Against `mailcraft-ews`'s stand-in: `apps/mailcraft/src/ews_up_flow.rs`.)

use mailcraft_model::sync::{
    ArchiveSeen, EwsFolderDeltas, EwsMailResult, EwsMessagePage, GraphFolder, GraphMessage, MAX_MESSAGE_CHANGES, MessageChange, MessageChangeDone,
    MessageOutcome, ServerMessage,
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

/// A folder of [`first_page`] read on from its state number `from`.
fn read_on(folder: &str, from: u32, removed: &[&str], messages: Vec<GraphMessage>) -> EwsMessagePage {
    let removed = removed.iter().map(|id| (*id).to_owned()).collect();
    let (from, state) = (format!("{folder}-{from}"), format!("{folder}-{}", from + 1));
    EwsMessagePage { removed, from, state, afresh: false, ..first_page(folder, messages) }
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
    let pages = vec![inbox_without(&[]), first_page("F5", vec![moved("N1", "F5")])];
    took(&mut s, account, EwsMailResult { pages, blocked: vec!["F6".into()], ..piece(account) });
    s.run("mail.flag", &json!({"ids": [a]})).unwrap();
    let messages = gone(&s, account);
    let pages = vec![EwsMessagePage { from: "S2".into(), ..inbox_without(&["A1"]) }];
    let said = took(&mut s, account, EwsMailResult { messages, pages, whole: true, ..piece(account) });
    assert_eq!(errors(&said), [NO_FLAG]);
    assert_eq!(under(&s, "N1").unwrap().flag, FlagStatus::None);
}

/// A copy that came in a run that read a few folders, and had the message in its place still, is no
/// more it than one of a run that read nearly all: not even with a third one in a folder that wasn't
/// read. One that came while the message's folder wasn't read may be it.
#[test]
fn a_copy_that_came_in_a_light_run_is_given_nothing() {
    for (inbox_read, third) in [(true, false), (true, true), (false, false)] {
        let (mut s, account, a, b) = start();
        if third {
            let junk = s.mailbox.folder_by_server(account, "F6").unwrap();
            let m = s.mailbox.message_mut(b).unwrap();
            (m.folder, m.message_id) = (junk, "A1@example.org".into());
            m.server.as_mut().unwrap().folder = "F6".into();
        }
        ask(&mut s, account, true);
        let mut pages = vec![first_page("F5", vec![moved("N1", "F5")])];
        pages.extend(inbox_read.then(|| EwsMessagePage { state: "S1b".into(), ..inbox_without(&[]) }));
        took(&mut s, account, EwsMailResult { pages, ..piece(account) });
        s.run("mail.flag", &json!({"ids": [a]})).unwrap();
        let messages = gone(&s, account);
        let from = if inbox_read { "S1b" } else { "S1" };
        let pages = vec![EwsMessagePage { from: from.into(), ..inbox_without(&["A1"]) }];
        let said = took(&mut s, account, EwsMailResult { messages, pages, whole: true, ..piece(account) });
        assert_eq!(errors(&said), if inbox_read { vec![NO_FLAG] } else { vec![] }, "third: {third}");
        assert_eq!(under(&s, "N1").unwrap().flag, if inbox_read { FlagStatus::None } else { FlagStatus::Flagged }, "third: {third}");
    }
}

/// An account's online archive with Kickoff (K9) in its folder Old, and an empty folder New.
fn archive() -> (Session, Id, Id) {
    let (mut s, account, ..) = start();
    took(&mut s, account, EwsMailResult { archive: Some(ArchiveSeen::Present), ..piece(account) });
    let archive = s.mailbox.archive_of(account).unwrap().id;
    let folder = |id: &str, name: &str| GraphFolder { id: id.into(), name: name.into(), kind: FolderKind::Custom, ..Default::default() };
    let folders = Some(EwsFolderDeltas { changed: vec![folder("OLD", "Old"), folder("NEW", "New")], afresh: true, ..Default::default() });
    let pages = vec![first_page("OLD", vec![moved("K9", "OLD")])];
    took(&mut s, archive, EwsMailResult { folders, hierarchy: "H".into(), pages, ..piece(archive) });
    let kept = under(&s, "K9").unwrap().id;
    (s, archive, kept)
}

/// What was changed of a message of an online archive while a run was under way, so that the server never
/// answered for it. A run that reads its folder lets go of it: that goes onto the one that came in its
/// place, or is told. One that reads another folder does neither.
#[test]
fn a_change_in_an_archive_is_not_lost_without_a_word() {
    for deleted in [false, true] {
        let (mut s, archive, kept) = archive();
        ask(&mut s, archive, true);
        s.run("mail.flag", &json!({"ids": [kept]})).unwrap();
        let said = took(&mut s, archive, EwsMailResult { pages: vec![first_page("NEW", Vec::new())], ..piece(archive) });
        assert!(errors(&said).is_empty(), "{said}");
        assert_eq!(s.mailbox.message(kept).unwrap().flag, FlagStatus::Flagged);
        ask(&mut s, archive, true);
        let old = EwsMessagePage {
            folder: "OLD".into(),
            removed: vec!["K9".into()],
            from: "OLD-1".into(),
            last: true,
            state: "OLD-2".into(),
            ..Default::default()
        };
        let there = if deleted { Vec::new() } else { vec![moved("N1", "NEW")] };
        let new = EwsMessagePage { from: "NEW-1".into(), state: "NEW-2".into(), afresh: false, ..first_page("NEW", there) };
        let said = took(&mut s, archive, EwsMailResult { pages: vec![old, new], ..piece(archive) });
        assert_eq!(errors(&said), if deleted { vec![NO_FLAG] } else { vec![] });
        assert!(s.mailbox.message(kept).is_none());
        assert_eq!(under(&s, "N1").map(|m| m.flag), (!deleted).then_some(FlagStatus::Flagged));
    }
}

/// Nor by taking the archive away: it can't be hidden while the change of a message that another program
/// moved waits for its folders to be read, and can once it was told.
#[test]
fn an_archive_isnt_hidden_while_a_change_in_it_waits() {
    let (mut s, archive, kept) = archive();
    s.run("mail.flag", &json!({"ids": [kept]})).unwrap();
    let messages = gone(&s, archive);
    took(&mut s, archive, EwsMailResult { messages, partial: true, ..piece(archive) });
    assert!(ews_mail_request(&s, archive, false).unwrap().messages.is_empty(), "the server isn't asked again");
    let said = s.run("account.archive.hide", &json!({"account": archive})).unwrap_err().to_string();
    assert!(said.contains("Send/Receive first, then hide it"), "{said}");
    ask(&mut s, archive, true);
    let old = read_on("OLD", 1, &["K9"], Vec::new());
    let said = took(&mut s, archive, EwsMailResult { pages: vec![old], ..piece(archive) });
    assert_eq!(errors(&said), [NO_FLAG]);
    s.run("account.archive.hide", &json!({"account": archive})).unwrap();
}

/// An online archive, whose runs read its Inbox and the folder on screen: one that can never be read
/// doesn't keep the change for good.
#[test]
fn an_archive_that_can_not_be_read_whole_tells_in_the_end() {
    let (mut s, archive, kept) = archive();
    s.run("mail.flag", &json!({"ids": [kept]})).unwrap();
    let messages = gone(&s, archive);
    took(&mut s, archive, EwsMailResult { messages, partial: true, ..piece(archive) });
    let mut told = Vec::new();
    // (Not counted: a run that a busy server cut short as well.)
    for busy_for in [None, None, Some(7), None, None] {
        ask(&mut s, archive, true);
        let said = took(&mut s, archive, EwsMailResult { blocked: vec!["INBOX".into()], busy_for, ..piece(archive) });
        told.push(errors(&said).contains(&NO_FLAG));
    }
    assert_eq!(told, [false, false, false, true, false]);
}

/// The server was too busy before the folder the message was moved to could be read: its change waits for
/// the next run, whether the server was asked for it or not.
#[test]
fn an_archives_run_that_a_busy_server_cut_short_leaves_it_to_the_next() {
    for asked in [false, true] {
        let (mut s, archive, kept) = archive();
        took(&mut s, archive, EwsMailResult { pages: vec![first_page("NEW", Vec::new())], ..piece(archive) });
        ask(&mut s, archive, true);
        s.run("mail.flag", &json!({"ids": [kept]})).unwrap();
        let messages = if asked { gone(&s, archive) } else { Vec::new() };
        let pages = vec![read_on("OLD", 1, &["K9"], Vec::new())];
        let said = took(&mut s, archive, EwsMailResult { messages, pages, busy_for: Some(7), ..piece(archive) });
        assert!(errors(&said).is_empty(), "{said}");
        ask(&mut s, archive, true);
        let pages = vec![read_on("OLD", 2, &[], Vec::new()), read_on("NEW", 1, &[], vec![moved("N1", "NEW")])];
        let said = took(&mut s, archive, EwsMailResult { pages, ..piece(archive) });
        assert!(errors(&said).is_empty(), "{said}");
        assert!(s.mailbox.message(kept).is_none());
        assert_eq!(under(&s, "N1").unwrap().flag, FlagStatus::Flagged);
    }
}

/// A folder of an online archive opened for the first time has another copy of the message, which may
/// always have been there. It isn't given the change, whether the run that brought it is the one that
/// tells of the message or one before it that a busy server cut short.
#[test]
fn a_copy_found_as_an_archives_folder_is_opened_is_given_nothing() {
    for before in [false, true] {
        let (mut s, archive, kept) = archive();
        let new = first_page("NEW", vec![moved("N1", "NEW")]);
        let mut pages = Vec::new();
        if before {
            took(&mut s, archive, EwsMailResult { pages: vec![new], busy_for: Some(7), ..piece(archive) });
        } else {
            pages.push(new);
        }
        ask(&mut s, archive, true);
        s.run("mail.flag", &json!({"ids": [kept]})).unwrap();
        pages.push(read_on("OLD", 1, &["K9"], Vec::new()));
        let said = took(&mut s, archive, EwsMailResult { pages, ..piece(archive) });
        assert_eq!(errors(&said), [NO_FLAG]);
        assert!(s.mailbox.message(kept).is_none());
        assert_eq!(under(&s, "N1").unwrap().flag, FlagStatus::None);
    }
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

/// A copy came, and the message was still in its folder, in a run that broke off: the copy isn't the
/// message moved, when that is deleted later.
#[test]
fn a_copy_that_came_in_a_run_that_broke_off_is_given_nothing() {
    for broke_off in [false, true] {
        let (mut s, account, a, _) = start();
        ask(&mut s, account, false);
        let pages = vec![inbox_without(&[]), first_page("F5", vec![moved("N1", "F5")])];
        took(&mut s, account, EwsMailResult { pages, partial: true, ..piece(account) });
        if broke_off {
            s.end_run_unfinished(account);
        } else {
            took(&mut s, account, EwsMailResult { whole: true, ..piece(account) });
        }
        s.run("mail.flag", &json!({"ids": [a]})).unwrap();
        ask(&mut s, account, false);
        let messages = gone(&s, account);
        let pages = vec![EwsMessagePage { from: "S2".into(), state: "S3".into(), ..inbox_without(&["A1"]) }];
        let said = took(&mut s, account, EwsMailResult { messages, pages, whole: true, ..piece(account) });
        assert_eq!(errors(&said), [NO_FLAG], "broke off: {broke_off}");
        assert!(s.mailbox.message(a).is_none());
        assert_eq!(under(&s, "N1").unwrap().flag, FlagStatus::None, "broke off: {broke_off}");
    }
}

/// What a run that broke off had read isn't read by the look at the Inbox after it: the message was
/// moved there in between, and the look doesn't say that it is still where it was.
#[test]
fn a_run_after_one_that_broke_off_has_read_its_own_folders_alone() {
    let (mut s, account, a, _) = start();
    ask(&mut s, account, false);
    let pages = vec![inbox_without(&["A1"]), first_page("F5", vec![moved("N1", "F5")])];
    took(&mut s, account, EwsMailResult { pages, whole: true, ..piece(account) });
    assert!(s.mailbox.message(a).is_none());
    let here = under(&s, "N1").unwrap().id;
    // A run reads that folder, with the message in it, and breaks off.
    ask(&mut s, account, false);
    took(&mut s, account, EwsMailResult { pages: vec![read_on("F5", 1, &[], Vec::new())], partial: true, ..piece(account) });
    s.end_run_unfinished(account);
    // It is moved to the Inbox, which a light run looks at, and is flagged here where it was.
    ask(&mut s, account, true);
    let back = EwsMessagePage { from: "S2".into(), state: "S3".into(), messages: vec![moved("N2", "F1")], ..inbox_without(&[]) };
    took(&mut s, account, EwsMailResult { pages: vec![back], ..piece(account) });
    s.run("mail.flag", &json!({"ids": [here]})).unwrap();
    ask(&mut s, account, false);
    let messages = gone(&s, account);
    let pages = vec![read_on("F5", 2, &["N1"], Vec::new())];
    let said = took(&mut s, account, EwsMailResult { messages, pages, whole: true, ..piece(account) });
    assert!(errors(&said).is_empty(), "{said}");
    assert!(s.mailbox.message(here).is_none());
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
        in_projects(&mut s, account, a);
        s.run("mail.flag", &json!({"ids": [a]})).unwrap();
        let messages = gone(&s, account);
        took(&mut s, account, EwsMailResult { messages, ..projects_deleted(account) });
        assert!(s.mailbox.message(a).is_none());
        let there = if deleted { Vec::new() } else { vec![moved("N1", "F7")] };
        let said = took(&mut s, account, EwsMailResult { pages: vec![first_page("F7", there)], whole: true, ..piece(account) });
        assert_eq!(errors(&said), if deleted { vec![NO_FLAG] } else { vec![] });
        assert_eq!(under(&s, "N1").map(|m| m.flag), (!deleted).then_some(FlagStatus::Flagged));
    }
}

/// The message `id` in Projects (F5), as if it had been there all along.
fn in_projects(s: &mut Session, account: Id, id: Id) {
    let projects = s.mailbox.folder_by_server(account, "F5").unwrap();
    let m = s.mailbox.message_mut(id).unwrap();
    m.folder = projects;
    m.server.as_mut().unwrap().folder = "F5".into();
}

/// A piece of a run whose folder list has Work (F7) and no longer Projects.
fn projects_deleted(account: Id) -> EwsMailResult {
    let work = GraphFolder { id: "F7".into(), name: "Work".into(), ..Default::default() };
    let folders = Some(EwsFolderDeltas { changed: vec![work], deleted: vec!["F5".into()], ..Default::default() });
    EwsMailResult { folders, hierarchy: "H2".into(), partial: true, ..piece(account) }
}

/// Changed again while the run was under way, and only then gone with its folder: what goes along is
/// how it was last, and nothing when the change was undone. So does a change the server was never
/// asked.
#[test]
fn a_message_gone_with_its_folder_goes_as_it_was_last() {
    for (asked, last) in [(true, FlagStatus::Complete), (true, FlagStatus::None), (false, FlagStatus::Complete)] {
        let (mut s, account, a, _) = start();
        in_projects(&mut s, account, a);
        if asked {
            s.run("mail.flag", &json!({"ids": [a]})).unwrap();
            let messages = gone(&s, account);
            took(&mut s, account, EwsMailResult { messages, partial: true, ..piece(account) });
        }
        s.mailbox.message_mut(a).unwrap().flag = last;
        took(&mut s, account, projects_deleted(account));
        assert!(s.mailbox.message(a).is_none());
        let pages = vec![first_page("F7", vec![moved("N1", "F7")])];
        let said = took(&mut s, account, EwsMailResult { pages, whole: true, ..piece(account) });
        assert!(errors(&said).is_empty(), "{said}");
        assert_eq!(under(&s, "N1").unwrap().flag, last, "{asked}");
    }
}

/// Two copies of the message went with their folder, one of them changed: the one that came may be
/// either's.
#[test]
fn of_two_gone_with_their_folder_which_one_came_can_not_be_told() {
    let (mut s, account, a, b) = start();
    in_projects(&mut s, account, a);
    in_projects(&mut s, account, b);
    s.mailbox.message_mut(b).unwrap().message_id = "A1@example.org".into();
    s.run("mail.flag", &json!({"ids": [a]})).unwrap();
    let messages = gone(&s, account);
    took(&mut s, account, EwsMailResult { messages, ..projects_deleted(account) });
    let pages = vec![first_page("F7", vec![moved("N1", "F7")])];
    let said = took(&mut s, account, EwsMailResult { pages, whole: true, ..piece(account) });
    assert_eq!(errors(&said), [NO_FLAG]);
    assert_eq!(under(&s, "N1").unwrap().flag, FlagStatus::None);
}

/// Another copy came while the message was in its folder, which goes later, in a run that couldn't
/// read everything: the one after it knows still that the copy isn't the message.
#[test]
fn a_copy_that_came_beside_one_gone_with_its_folder_is_given_nothing() {
    // The message was there all along (with a third one, in a folder that wasn't read), or came in the
    // same run as the copy, from a folder that wasn't read to its end.
    for came_too in [false, true] {
        let (mut s, account, a, b) = start();
        let beside = if came_too {
            s.mailbox.message_mut(a).unwrap().message_id = "another@example.org".into();
            EwsMessagePage { last: false, ..first_page("F5", vec![moved("P1", "F5")]) }
        } else {
            in_projects(&mut s, account, a);
            s.mailbox.message_mut(b).unwrap().message_id = "A1@example.org".into();
            first_page("F5", vec![moved("A1", "F5")])
        };
        ask(&mut s, account, true);
        took(&mut s, account, EwsMailResult { pages: vec![beside, first_page("F6", vec![moved("N1", "F6")])], ..piece(account) });
        let id = under(&s, if came_too { "P1" } else { "A1" }).unwrap().id;
        s.run("mail.flag", &json!({"ids": [id]})).unwrap();
        ask(&mut s, account, false);
        let messages = gone(&s, account);
        took(&mut s, account, EwsMailResult { messages, ..projects_deleted(account) });
        assert!(s.mailbox.message(id).is_none());
        let pages = vec![EwsMessagePage { from: "F6-1".into(), state: "F6-2".into(), afresh: false, ..first_page("F6", Vec::new()) }];
        let said = took(&mut s, account, EwsMailResult { pages, blocked: vec!["F2".into()], ..piece(account) });
        assert!(!errors(&said).contains(&NO_FLAG), "{said}");
        let said = took(&mut s, account, EwsMailResult { whole: true, ..piece(account) });
        assert_eq!(errors(&said), [NO_FLAG], "{came_too}");
        assert_eq!(under(&s, "N1").unwrap().flag, FlagStatus::None);
    }
}

/// No more changes wait than an account may have: what was changed of one more message that went with
/// its folder is told at once.
#[test]
fn a_change_with_no_room_to_wait_is_told_at_once() {
    let (mut s, account, a, b) = start();
    in_projects(&mut s, account, a);
    s.run("mail.flag", &json!({"ids": [a]})).unwrap();
    // (Those that wait are of a message that is still here.)
    let mut change = gone(&s, account).remove(0).change;
    if let MessageChange::Update { message, .. } = &mut change {
        *message = b;
    }
    let waiting = |_| super::Waiting { change: change.clone(), message_id: "other@example.org".into(), subject: String::new(), in_part: 0 };
    s.ews_moved.entry(account).or_default().waiting = (0..MAX_MESSAGE_CHANGES).map(waiting).collect();
    let said = took(&mut s, account, projects_deleted(account));
    assert_eq!(errors(&said), [NO_FLAG]);
    assert_eq!(s.ews_moved[&account].waiting.len(), MAX_MESSAGE_CHANGES);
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

/// A category put on the message where it was, which the one that came has from the server too, and
/// which was taken off that one here since: it stays off.
#[test]
fn a_category_taken_off_since_stays_off() {
    let (mut s, account, a, _) = start();
    s.run("mail.categorize", &json!({"ids": [a], "category": "Blue category"})).unwrap();
    let messages = gone(&s, account);
    let mut there = moved("N1", "F5");
    there.server.categories = vec!["Blue category".into(), "Red category".into()];
    took(&mut s, account, EwsMailResult { messages, pages: vec![first_page("F5", vec![there])], partial: true, ..piece(account) });
    let now = under(&s, "N1").unwrap().id;
    s.mailbox.message_mut(now).unwrap().categories = vec!["Red category".into()];
    let said = took(&mut s, account, EwsMailResult { pages: vec![inbox_without(&["A1"])], whole: true, ..piece(account) });
    assert!(errors(&said).is_empty(), "{said}");
    assert_eq!(s.mailbox.message(now).unwrap().categories, ["Red category"]);
    let next = ews_mail_request(&s, account, false).unwrap().messages;
    assert!(matches!(&next[..], [MessageChange::Update { id, categories: Some(_), .. }] if id == "N1"), "{next:?}");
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
