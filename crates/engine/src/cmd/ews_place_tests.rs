// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Mail moved between two Exchange server accounts of one owner's (#451), as the engine works it
//! out and takes in what became of it, with results made by hand: the copy is made on the second
//! server by the second account's own run, and the original goes from the first only once the copy
//! is confirmed there. Nothing is ever asked of a server by another server's id. (Against
//! `mailcraft-ews`'s stand-in: `place_tests` there.)

use mailcraft_model::sync::{
    EwsFolderDeltas, EwsMailResult, EwsMessagePage, GraphFolder, GraphMessage, MAX_PLACE_TRIES, MessageChange, MessageChangeDone, MessageOutcome,
    PLACE_TOO_LARGE, PLACE_UNANSWERED, PlaceDone, ServerMessage,
};
use mailcraft_model::{Body, FlagStatus, FolderKind, Id};
use serde_json::json;

use super::up_tests::{piece, setup};
use super::{apply_ews_mail, ews_mail_request};
use crate::Session;

const OTHER: &str = "grace@example.org";
const OTHER_URL: &str = "https://exchange.other.example.org/EWS/Exchange.asmx";

fn folder(id: &str, name: &str, kind: FolderKind) -> GraphFolder {
    GraphFolder { id: id.into(), name: name.into(), kind, ..Default::default() }
}

fn theirs(account: Id) -> EwsMailResult {
    EwsMailResult { account, email: OTHER.into(), url: OTHER_URL.into(), ..Default::default() }
}

/// The second account, with its folders listed: an Inbox and "Filed".
fn second(s: &mut Session) -> Id {
    let account = s.run("account.add", &json!({"email": OTHER, "kind": "exchange", "ews": {"url": OTHER_URL}})).unwrap()["id"].as_u64().unwrap();
    let list =
        vec![folder("G1", "Inbox", FolderKind::Inbox), folder("G2", "Sent Items", FolderKind::Sent), folder("G5", "Filed", FolderKind::Custom)];
    let deltas = EwsFolderDeltas { changed: list, afresh: true, ..Default::default() };
    apply_ews_mail(s, EwsMailResult { folders: Some(deltas), hierarchy: "H".into(), partial: true, ..theirs(account) }).unwrap();
    account
}

/// A message of the first account made whole here, then moved into "Filed" of the second.
fn moved_into_filed() -> (Session, Id, Id, Id, Id) {
    let (mut s, first, a, _) = setup();
    let other = second(&mut s);
    // (Whole here: moving mail to another mailbox is made of the whole message.)
    let m = s.mailbox.message_mut(a).unwrap();
    m.unfetched = false;
    m.body = Body { text: "The kickoff, all of it.".into(), html: None };
    let filed = s.mailbox.folder_by_server(other, "G5").unwrap();
    s.run("mail.move", &json!({"ids": [a], "folder": filed})).unwrap();
    (s, first, other, a, filed)
}

fn made(folder: &str, id: &str) -> MessageOutcome {
    MessageOutcome::Done { categories: None, flag: None, folder: folder.into(), id: id.into() }
}

#[test]
fn a_message_moved_into_another_exchange_account_is_made_there_and_its_original_goes_once_it_is() {
    let (mut s, first, other, a, filed) = moved_into_filed();
    let inbox = s.mailbox.folder_of_kind(first, FolderKind::Inbox).unwrap();

    // It lies in the second account now, as a message that waits to be made on that server.
    let m = s.mailbox.message(a).unwrap();
    assert_eq!((m.account, m.folder, m.server.is_none()), (other, filed, true));

    // The second account's run is asked to make it, from the whole message, as a move, into "Filed".
    let asked = ews_mail_request(&s, other, false).unwrap();
    let [up] = asked.places.as_slice() else { panic!("{:?}", asked.places) };
    assert!(up.message == a && up.moved && up.to == "G5" && up.whole.is_some(), "{up:?}");
    // Nothing is asked of either server by the other's id: no move anywhere, and the original stays
    // on its server until the copy is confirmed.
    assert!(asked.messages.is_empty());
    let before = ews_mail_request(&s, first, false).unwrap();
    assert!(before.messages.is_empty() && before.places.is_empty(), "{:?}", before.messages);
    // (And again: a run that got no answer asks the same, and the original still stays.)
    assert_eq!(ews_mail_request(&s, other, false).unwrap().places.len(), 1);
    assert!(ews_mail_request(&s, first, false).unwrap().messages.is_empty());

    // The copy is made: the message takes its id there.
    let done = PlaceDone { change: up.without_data(), outcome: made("G5", "NEW1") };
    apply_ews_mail(&mut s, EwsMailResult { placed: vec![done], partial: true, ..theirs(other) }).unwrap();
    let m = s.mailbox.message(a).unwrap();
    assert_eq!(m.server.as_ref().map(|x| (x.id.as_str(), x.folder.as_str())), Some(("NEW1", "G5")));
    let after = ews_mail_request(&s, other, false).unwrap();
    assert!(after.places.is_empty() && after.messages.is_empty(), "{:?} {:?}", after.places, after.messages);

    // Only now does the first account's run take the original away, by the id its own server gave.
    let gone = ews_mail_request(&s, first, false).unwrap().messages;
    let [MessageChange::MovedOut { message, id }] = gone.as_slice() else { panic!("{gone:?}") };
    assert_eq!((*message, id.as_str()), (a, "A1"));
    let removed = MessageChangeDone { change: gone[0].clone(), outcome: made("", ""), there: None };
    apply_ews_mail(&mut s, EwsMailResult { messages: vec![removed], partial: true, ..piece(first) }).unwrap();
    let m = s.mailbox.message(a).unwrap();
    assert!(m.moving_out.is_none() && m.account == other, "{:?}", m.moving_out);
    assert!(ews_mail_request(&s, first, false).unwrap().messages.is_empty());
    assert_eq!(s.mailbox.folder_of_kind(first, FolderKind::Inbox), Some(inbox));
}

#[test]
fn a_copy_the_second_server_refuses_goes_back_to_its_folder_and_is_not_asked_again() {
    let (mut s, first, other, a, _) = moved_into_filed();
    let inbox = s.mailbox.folder_of_kind(first, FolderKind::Inbox).unwrap();
    let asked = ews_mail_request(&s, other, false).unwrap();
    let [up] = asked.places.as_slice() else { panic!("{:?}", asked.places) };
    let done = PlaceDone { change: up.without_data(), outcome: MessageOutcome::Refused { status: 403 } };
    apply_ews_mail(&mut s, EwsMailResult { placed: vec![done], partial: true, ..theirs(other) }).unwrap();

    // Back where its server has it, as that server's message: nothing was lost, nothing is asked again.
    let m = s.mailbox.message(a).unwrap();
    assert_eq!((m.account, m.folder, m.server.as_ref().map(|x| x.id.as_str())), (first, inbox, Some("A1")));
    assert!(m.moving_out.is_none());
    let (second_run, first_run) = (ews_mail_request(&s, other, false).unwrap(), ews_mail_request(&s, first, false).unwrap());
    assert!(second_run.places.is_empty() && second_run.messages.is_empty(), "{:?}", second_run.messages);
    assert!(first_run.places.is_empty() && first_run.messages.is_empty(), "{:?}", first_run.messages);
    // And the owner is told, once.
    assert!(format!("{:?}", s.graph_said).contains("Couldn't move"), "{:?}", s.graph_said);
}

#[test]
fn a_move_into_a_folder_of_the_account_the_message_is_in_stays_a_plain_move() {
    // (Nothing of this changes for one account: a move in its own mailbox goes by its own ids.)
    let (mut s, account, a, _) = setup();
    let projects = s.mailbox.folder_by_server(account, "F5").unwrap();
    s.run("mail.move", &json!({"ids": [a], "folder": projects})).unwrap();
    let asked = ews_mail_request(&s, account, false).unwrap();
    assert!(asked.places.is_empty());
    assert!(asked.messages.iter().any(|c| matches!(c, MessageChange::Move { id, to, .. } if id == "A1" && to == "F5")), "{:?}", asked.messages);
}

#[test]
fn a_flagged_message_moved_in_keeps_its_flag_and_the_flag_goes_up_after() {
    // (Exchange makes the copy from its MIME, which has no flag it reads: the copy is made unflagged.)
    let (mut s, _, a, _) = setup();
    s.run("mail.flag", &json!({"id": a})).unwrap();
    let other = second(&mut s);
    let m = s.mailbox.message_mut(a).unwrap();
    m.unfetched = false;
    m.body = Body { text: "The kickoff, all of it.".into(), html: None };
    let filed = s.mailbox.folder_by_server(other, "G5").unwrap();
    s.run("mail.move", &json!({"ids": [a], "folder": filed})).unwrap();
    let asked = ews_mail_request(&s, other, false).unwrap();
    let [up] = asked.places.as_slice() else { panic!("{:?}", asked.places) };
    let done = PlaceDone { change: up.without_data(), outcome: made("G5", "NEW1") };
    apply_ews_mail(&mut s, EwsMailResult { placed: vec![done], partial: true, ..theirs(other) }).unwrap();

    // The download has the copy as the server made it, not flagged: the flag here stays.
    let listed = GraphMessage {
        server: ServerMessage { id: "NEW1".into(), folder: "G5".into(), change_key: "CK".into(), ..Default::default() },
        message_id: "A1@example.org".into(),
        subject: "Kickoff".into(),
        received: 1_000,
        ..Default::default()
    };
    let page = EwsMessagePage { folder: "G5".into(), messages: vec![listed], last: true, state: "S5".into(), ..Default::default() };
    apply_ews_mail(&mut s, EwsMailResult { pages: vec![page], partial: true, ..theirs(other) }).unwrap();
    let m = s.mailbox.message(a).unwrap();
    assert_eq!((m.flag, m.server.as_ref().map(|x| x.flag)), (FlagStatus::Flagged, Some(FlagStatus::None)));

    // And it goes up to the copy as any change of the flag does.
    let next = ews_mail_request(&s, other, false).unwrap().messages;
    assert!(
        next.iter().any(|c| matches!(c, MessageChange::Update { id, flag: Some(f), .. } if id == "NEW1" && f.status == FlagStatus::Flagged)),
        "{next:?}"
    );
}

#[test]
fn a_make_that_never_gets_an_answer_is_counted_and_refused_after_a_few_runs_and_put_back() {
    let (mut s, first, other, a, _) = moved_into_filed();
    let inbox = s.mailbox.folder_of_kind(first, FolderKind::Inbox).unwrap();
    // Each run its make went with got no answer that could be used: counted, and asked again.
    for run in 0..MAX_PLACE_TRIES {
        let asked = ews_mail_request(&s, other, false).unwrap();
        let [up] = asked.places.as_slice() else { panic!("{:?}", asked.places) };
        assert_eq!(up.tries, run);
        apply_ews_mail(&mut s, EwsMailResult { unsettled: vec![up.without_data()], partial: true, ..theirs(other) }).unwrap();
        assert!(s.graph_said.is_empty(), "{:?}", s.graph_said);
    }
    let asked = ews_mail_request(&s, other, false).unwrap();
    let [up] = asked.places.as_slice() else { panic!("{:?}", asked.places) };
    assert_eq!(up.tries, MAX_PLACE_TRIES);

    // The run then refuses it: it goes back where its server has it, and the owner is told.
    let done = PlaceDone { change: up.without_data(), outcome: MessageOutcome::Refused { status: PLACE_UNANSWERED } };
    apply_ews_mail(&mut s, EwsMailResult { placed: vec![done], partial: true, ..theirs(other) }).unwrap();
    let m = s.mailbox.message(a).unwrap();
    assert_eq!((m.account, m.folder, m.server.as_ref().map(|x| x.id.as_str())), (first, inbox, Some("A1")));
    assert!(ews_mail_request(&s, other, false).unwrap().places.is_empty());
    let said = format!("{:?}", s.graph_said);
    assert!(said.contains("Couldn't move 'Kickoff' to Filed: the server gave no answer that could be used after several tries."), "{said}");
}

#[test]
fn a_message_too_large_for_the_server_goes_back_and_is_said() {
    let (mut s, first, other, a, _) = moved_into_filed();
    let inbox = s.mailbox.folder_of_kind(first, FolderKind::Inbox).unwrap();
    let asked = ews_mail_request(&s, other, false).unwrap();
    let [up] = asked.places.as_slice() else { panic!("{:?}", asked.places) };
    let done = PlaceDone { change: up.without_data(), outcome: MessageOutcome::Refused { status: PLACE_TOO_LARGE } };
    apply_ews_mail(&mut s, EwsMailResult { placed: vec![done], partial: true, ..theirs(other) }).unwrap();
    let m = s.mailbox.message(a).unwrap();
    assert_eq!((m.account, m.folder), (first, inbox));
    let said = format!("{:?}", s.graph_said);
    assert!(said.contains("Couldn't move 'Kickoff' to Filed: it is too large for the server to take."), "{said}");
}
