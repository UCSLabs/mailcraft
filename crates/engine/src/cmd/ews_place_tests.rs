// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Mail moved between two Exchange server accounts of one owner's (#451), as the engine works it
//! out and takes in what became of it, with results made by hand: the copy is made on the second
//! server by the second account's own run, and the original goes from the first only once the copy
//! is confirmed there. Nothing is ever asked of a server by another server's id. (Against
//! `mailcraft-ews`'s stand-in: `place_tests` there.)

use mailcraft_model::sync::{
    EwsFolderDeltas, EwsMailResult, EwsMessagePage, GraphFetchResult, GraphFolder, GraphMessage, MAX_PLACE_TRIES, MessageChange, MessageChangeDone,
    MessageOutcome, PLACE_TOO_LARGE, PLACE_UNANSWERED, PlaceDone, ServerMessage,
};
use mailcraft_model::{Body, FlagStatus, FolderKind, Id};
use serde_json::json;

use super::up_tests::{piece, setup};
use super::{apply_ews_fetch, apply_ews_mail, ews_fetch_request, ews_mail_request};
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
        assert!(s.graph_said.values().all(Vec::is_empty), "{:?}", s.graph_said);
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

/// #3448: moved by a rule before it is downloaded, a message lies in the second account at once. It
/// is asked of the first server first, and when the owner opens it; it goes up once it is whole, and
/// only then does the original go.
#[test]
fn a_rule_moves_mail_not_downloaded_yet_and_the_rest_follows() {
    let (mut s, first, a, _) = setup();
    let other = second(&mut s);
    let inbox = s.mailbox.message(a).unwrap().folder;
    let filed = s.mailbox.folder_by_server(other, "G5").unwrap();
    s.mailbox.message_mut(a).unwrap().unfetched = true;
    let subject = s.mailbox.message(a).unwrap().subject.clone();
    let rule = json!({"name": "File", "account": first, "conditions": [{"type": "subjectContains", "value": subject}],
        "actions": [{"type": "markRead"}, {"type": "moveTo", "value": filed}]});
    s.run("rules.add", &rule).unwrap();
    s.run("rules.run", &json!({"folder": inbox})).unwrap();
    let m = s.mailbox.message(a).unwrap();
    assert!(m.account == other && m.folder == filed && m.read && m.unfetched, "{m:?}");
    // Nothing goes to either server yet.
    assert!(ews_mail_request(&s, other, false).unwrap().places.is_empty());
    assert!(ews_mail_request(&s, first, false).unwrap().messages.iter().all(|c| !matches!(c, MessageChange::MovedOut { .. })));
    assert_eq!(ews_fetch_request(&s, first, None, 10).unwrap().ids.first().map(String::as_str), Some("A1"));
    assert_eq!(ews_fetch_request(&s, first, Some(a), 1).unwrap().ids, ["A1"], "opened, it is asked where it comes from");
    let mime = format!("From: Zoe <zoe@example.org>\r\nSubject: {subject}\r\n\r\nAll of it.\r\n").into_bytes();
    let email = s.mailbox.account(first).unwrap().email.clone();
    let fetched = vec![mailcraft_model::sync::GraphFetched { id: "A1".into(), mime }];
    apply_ews_fetch(&mut s, GraphFetchResult { account: first, email, fetched, ..Default::default() }).unwrap();
    let m = s.mailbox.message(a).unwrap();
    assert!(!m.unfetched && m.read && m.folder == filed && m.body.text.contains("All of it."), "{m:?}");
    let asked = ews_mail_request(&s, other, false).unwrap();
    let [up] = asked.places.as_slice() else { panic!("{:?}", asked.places) };
    assert!(up.message == a && up.to == "G5");
    let done = PlaceDone { change: up.without_data(), outcome: made("G5", "NEW1") };
    apply_ews_mail(&mut s, EwsMailResult { placed: vec![done], partial: true, ..theirs(other) }).unwrap();
    let gone = ews_mail_request(&s, first, false).unwrap().messages;
    assert!(gone.iter().any(|c| matches!(c, MessageChange::MovedOut { message, id } if *message == a && id == "A1")), "{gone:?}");
}

/// #3453 review: moved before it was downloaded, and then found too large to download, a message goes
/// back to where its server has it, and the owner is told of its size.
#[test]
fn a_message_moved_before_its_download_goes_back_when_it_is_too_large_to_come() {
    let (mut s, first, a, _) = setup();
    let other = second(&mut s);
    let inbox = s.mailbox.message(a).unwrap().folder;
    s.mailbox.message_mut(a).unwrap().unfetched = true;
    let filed = s.mailbox.folder_by_server(other, "G5").unwrap();
    s.run("mail.move", &json!({"ids": [a], "folder": filed})).unwrap();
    assert_eq!(s.mailbox.message(a).unwrap().folder, filed);
    let email = s.mailbox.account(first).unwrap().email.clone();
    let ids = vec!["A1".to_string()];
    let result = mailcraft_model::sync::GraphFetchResult { account: first, email, failed: ids.clone(), too_large: ids, ..Default::default() };
    let said = super::apply_ews_fetch(&mut s, result).unwrap();
    assert_eq!(said["tooLarge"].as_array().map(Vec::len), Some(1), "{said}");
    let m = s.mailbox.message(a).unwrap();
    assert_eq!((m.account, m.folder, m.server.as_ref().map(|x| x.id.as_str())), (first, inbox, Some("A1")));
    assert!(m.moving_out.is_none() && m.never_coming());
    let (theirs, ours) = (ews_mail_request(&s, other, false).unwrap(), ews_mail_request(&s, first, false).unwrap());
    assert!(theirs.places.is_empty() && ours.messages.is_empty(), "{:?}", ours.messages);
}

/// #2181 review: moved to On this computer and back into its account, a message is the one its
/// server still has: nothing is made there a second time, whether it is whole here or not.
#[test]
fn a_message_moved_to_this_computer_and_back_is_its_servers_again() {
    for whole in [true, false] {
        let (mut s, first, a, _) = setup();
        let m = s.mailbox.message_mut(a).unwrap();
        m.unfetched = !whole;
        if whole {
            m.body = Body { text: "The kickoff, all of it.".into(), html: None };
        }
        let mail = s.mailbox.messages.len();
        let inbox = s.mailbox.message(a).unwrap().folder;
        let projects = s.mailbox.folder_by_server(first, "F5").unwrap();
        let local = s.mailbox.local_account();
        let kept = s.mailbox.add_folder(local, None, "Kept").unwrap();
        for back in [inbox, projects] {
            s.run("mail.move", &json!({"ids": [a], "folder": kept})).unwrap();
            assert_eq!(s.mailbox.message(a).unwrap().account, local, "whole: {whole}");
            let asked = ews_mail_request(&s, first, false).unwrap();
            assert!(asked.places.is_empty() && asked.messages.is_empty(), "whole: {whole}: {:?}", asked.messages);

            s.run("mail.move", &json!({"ids": [a], "folder": back})).unwrap();
            let m = s.mailbox.message(a).unwrap();
            assert_eq!((m.account, m.folder, m.unfetched), (first, back, !whole));
            assert_eq!(m.server.as_ref().map(|x| x.id.as_str()), Some("A1"), "whole: {whole}");
            assert!(m.moving_out.is_none() && s.mailbox.messages.len() == mail);
            let asked = ews_mail_request(&s, first, false).unwrap();
            assert!(asked.places.is_empty(), "whole: {whole}: made a second time: {:?}", asked.places);
            // Into another folder than its server has it in, it is moved there by its own id.
            match asked.messages.as_slice() {
                [] => assert_eq!(back, inbox),
                [MessageChange::Move { id, to, .. }] => assert_eq!((id.as_str(), to.as_str(), back), ("A1", "F5", projects)),
                other => panic!("whole: {whole}: {other:?}"),
            }
        }
    }
}

/// A message listed only, moved into a second Exchange account before it was downloaded: the
/// session, the first account, the second, the message and the Inbox it was in.
fn moved_before_its_download() -> (Session, Id, Id, Id, Id) {
    let (mut s, first, a, _) = setup();
    let other = second(&mut s);
    let inbox = s.mailbox.message(a).unwrap().folder;
    s.mailbox.message_mut(a).unwrap().unfetched = true;
    let filed = s.mailbox.folder_by_server(other, "G5").unwrap();
    s.run("mail.move", &json!({"ids": [a], "folder": filed})).unwrap();
    assert!(s.mailbox.message(a).unwrap().moving_out.is_some());
    (s, first, other, a, inbox)
}

fn brought(s: &Session, account: Id) -> mailcraft_model::sync::GraphFetchResult {
    let email = s.mailbox.account(account).unwrap().email.clone();
    mailcraft_model::sync::GraphFetchResult { account, email, ..Default::default() }
}

/// #3453 review: gone from its server before it could be downloaded, one moved into another account
/// can't be made there nor go back: it doesn't wait for good.
#[test]
fn a_message_moved_before_its_download_and_gone_since_doesnt_wait_for_good() {
    let (mut s, first, other, a, _) = moved_before_its_download();
    let result = mailcraft_model::sync::GraphFetchResult { missing: vec!["A1".into()], ..brought(&s, first) };
    super::apply_ews_fetch(&mut s, result).unwrap();
    assert!(s.mailbox.message(a).is_none());
    assert!(!s.mailbox.queued.iter().any(|q| matches!(q, mailcraft_model::Queued::PlaceMessage { .. })));
    assert!(ews_mail_request(&s, other, false).unwrap().places.is_empty());
}

/// #3453 review: one its server won't give is asked for again a few times, then goes back, said; one
/// given meanwhile starts its making with no try counted.
#[test]
fn a_message_moved_before_its_download_goes_back_when_its_server_wont_give_it() {
    let (mut s, first, _, a, inbox) = moved_before_its_download();
    let failed = |s: &Session| mailcraft_model::sync::GraphFetchResult { failed: vec!["A1".into()], ..brought(s, first) };
    for n in 1..=mailcraft_model::sync::MAX_PLACE_TRIES {
        assert_ne!(s.mailbox.message(a).unwrap().account, first, "try {n}");
        let result = failed(&s);
        let said = super::apply_ews_fetch(&mut s, result).unwrap();
        let last = n == mailcraft_model::sync::MAX_PLACE_TRIES;
        assert_eq!(said["errors"].as_array().map(Vec::len), Some(usize::from(last)), "{said}");
        // Not asked for again, nor counted again when it is opened, before the next Send/Receive.
        assert!(s.graph_unfetchable.contains(&(first, "A1".to_string())));
        if !last {
            for _ in 0..5 {
                let result = failed(&s);
                super::apply_ews_fetch(&mut s, result).unwrap();
            }
            assert_ne!(s.mailbox.message(a).unwrap().account, first);
            apply_ews_mail(&mut s, piece(first)).unwrap();
            assert!(!s.graph_unfetchable.contains(&(first, "A1".to_string())), "try {n}");
        }
    }
    let m = s.mailbox.message(a).unwrap();
    assert_eq!((m.account, m.folder, m.server.as_ref().map(|x| x.id.as_str())), (first, inbox, Some("A1")));
    assert!(m.moving_out.is_none());

    let (mut s, first, other, _, _) = moved_before_its_download();
    let result = mailcraft_model::sync::GraphFetchResult { failed: vec!["A1".into()], ..brought(&s, first) };
    super::apply_ews_fetch(&mut s, result).unwrap();
    let mime = b"From: ada@example.org\r\nSubject: Kickoff\r\n\r\nThe kickoff, all of it.\r\n".to_vec();
    let whole = mailcraft_model::sync::GraphFetched { id: "A1".into(), mime };
    let result = mailcraft_model::sync::GraphFetchResult { fetched: vec![whole], ..brought(&s, first) };
    super::apply_ews_fetch(&mut s, result).unwrap();
    assert_eq!(ews_mail_request(&s, other, false).unwrap().places[0].tries, 0);
}

fn kept_here(s: &mut Session) -> Id {
    let local = s.mailbox.local_account();
    s.mailbox.add_folder(local, None, "Kept").unwrap()
}

/// #2181 review: moved into another account and from there to On this computer, a message whose
/// copies both servers have deleted since is made anew when it is moved back.
#[test]
fn a_message_whose_copies_are_gone_is_made_again_when_it_comes_back_from_this_computer() {
    let (mut s, first, other, a, filed) = moved_into_filed();
    let kept = kept_here(&mut s);
    let asked = ews_mail_request(&s, other, false).unwrap();
    let done = PlaceDone { change: asked.places[0].without_data(), outcome: made("G5", "NEW1") };
    apply_ews_mail(&mut s, EwsMailResult { placed: vec![done], partial: true, ..theirs(other) }).unwrap();
    s.run("mail.move", &json!({"ids": [a], "folder": kept})).unwrap();
    s.note_saved();
    for (account, result) in [(first, piece(first)), (other, theirs(other))] {
        let asked = ews_mail_request(&s, account, false).unwrap().messages;
        assert_eq!(asked.len(), 1, "{asked:?}");
        let gone = MessageChangeDone { change: asked[0].clone(), outcome: made("", ""), there: None };
        apply_ews_mail(&mut s, EwsMailResult { messages: vec![gone], partial: true, ..result }).unwrap();
    }
    s.run("mail.move", &json!({"ids": [a], "folder": filed})).unwrap();
    let asked = ews_mail_request(&s, other, false).unwrap();
    assert_eq!((asked.places.len(), asked.messages.len()), (1, 0), "{:?}", asked.messages);
}

/// The same of one whose server's copy another program deleted while it was on this computer.
#[test]
fn a_message_deleted_there_meanwhile_is_made_again_when_it_comes_back() {
    let (mut s, first, a, _) = setup();
    let m = s.mailbox.message_mut(a).unwrap();
    m.unfetched = false;
    m.body = Body { text: "The kickoff, all of it.".into(), html: None };
    let (inbox, was_in) = (m.folder, m.server.as_ref().unwrap().folder.clone());
    let kept = kept_here(&mut s);
    s.run("mail.move", &json!({"ids": [a], "folder": kept})).unwrap();
    // (Read on from where the folder is: any other page is passed over.)
    let from = s.mailbox.folder(inbox).unwrap().server.as_ref().unwrap().sync_state.clone();
    let page = EwsMessagePage { folder: was_in, from, removed: vec!["A1".into()], last: true, state: "S9".into(), ..Default::default() };
    apply_ews_mail(&mut s, EwsMailResult { pages: vec![page], partial: true, ..piece(first) }).unwrap();
    assert_eq!(s.mailbox.message(a).unwrap().folder, kept);
    s.run("mail.move", &json!({"ids": [a], "folder": inbox})).unwrap();
    assert_eq!(ews_mail_request(&s, first, false).unwrap().places.len(), 1);
}

/// #2181 review: by way of On this computer into a second account that refuses it, a message goes
/// back to the folder it came from, and waits for no server to let go of it.
#[test]
fn a_message_from_this_computer_the_second_server_refuses_goes_back_to_its_folder_here() {
    let (mut s, first, a, _) = setup();
    let other = second(&mut s);
    let m = s.mailbox.message_mut(a).unwrap();
    let inbox = m.folder;
    m.unfetched = false;
    m.body = Body { text: "The kickoff, all of it.".into(), html: None };
    let kept = kept_here(&mut s);
    let filed = s.mailbox.folder_by_server(other, "G5").unwrap();
    for to in [kept, filed] {
        s.run("mail.move", &json!({"ids": [a], "folder": to})).unwrap();
    }
    assert!(s.mailbox.message(a).unwrap().moving_out.is_none());
    let asked = ews_mail_request(&s, other, false).unwrap();
    let done = PlaceDone { change: asked.places[0].without_data(), outcome: MessageOutcome::Refused { status: 400 } };
    apply_ews_mail(&mut s, EwsMailResult { placed: vec![done], partial: true, ..theirs(other) }).unwrap();
    assert_eq!(s.mailbox.message(a).unwrap().folder, kept);
    // Back there it is what the first server has still, and isn't made a second time.
    s.run("mail.move", &json!({"ids": [a], "folder": inbox})).unwrap();
    assert_eq!(s.mailbox.message(a).unwrap().server.as_ref().map(|x| x.id.as_str()), Some("A1"));
    assert!(ews_mail_request(&s, first, false).unwrap().places.is_empty());
    // Nor when it is moved on before the second server was given it, by way of this computer or not.
    for by in [Some(kept), None] {
        s.run("mail.move", &json!({"ids": [a], "folder": kept})).unwrap();
        s.run("mail.move", &json!({"ids": [a], "folder": filed})).unwrap();
        assert_eq!(ews_mail_request(&s, other, false).unwrap().places.len(), 1);
        for to in by.into_iter().chain([inbox]) {
            s.run("mail.move", &json!({"ids": [a], "folder": to})).unwrap();
        }
        assert_eq!(s.mailbox.message(a).unwrap().server.as_ref().map(|x| x.id.as_str()), Some("A1"), "{by:?}");
        assert!(ews_mail_request(&s, first, false).unwrap().places.is_empty() && s.mailbox.queued.is_empty(), "{by:?}");
    }
}

/// A folder its server lists afresh names nothing it lost: what was moved out of it to this computer
/// is made anew when it is moved back, also while it waits for another server.
#[test]
fn a_message_of_a_folder_listed_afresh_is_made_again_when_it_comes_back() {
    for waits in [false, true] {
        let (mut s, first, a, _) = setup();
        let other = second(&mut s);
        let m = s.mailbox.message_mut(a).unwrap();
        m.unfetched = false;
        m.body = Body { text: "The kickoff, all of it.".into(), html: None };
        let (inbox, was_in) = (m.folder, m.server.as_ref().unwrap().folder.clone());
        let kept = kept_here(&mut s);
        s.run("mail.move", &json!({"ids": [a], "folder": kept})).unwrap();
        if waits {
            let filed = s.mailbox.folder_by_server(other, "G5").unwrap();
            s.run("mail.move", &json!({"ids": [a], "folder": filed})).unwrap();
        }
        let page = EwsMessagePage { folder: was_in, afresh: true, last: true, state: "S9".into(), ..Default::default() };
        apply_ews_mail(&mut s, EwsMailResult { pages: vec![page], partial: true, ..piece(first) }).unwrap();
        s.run("mail.move", &json!({"ids": [a], "folder": inbox})).unwrap();
        assert_eq!(ews_mail_request(&s, first, false).unwrap().places.len(), 1, "waits: {waits}");
    }
}

/// An Encrypted or signed message on its way from one server to another, taken to this computer and
/// back: the copy the second one is told to delete isn't what it is there.
#[test]
fn a_protected_message_moved_back_isnt_the_copy_being_deleted() {
    let (mut s, _, other, a, filed) = moved_into_filed();
    let kept = kept_here(&mut s);
    let asked = ews_mail_request(&s, other, false).unwrap();
    let done = PlaceDone { change: asked.places[0].without_data(), outcome: made("G5", "NEW1") };
    apply_ews_mail(&mut s, EwsMailResult { placed: vec![done], partial: true, ..theirs(other) }).unwrap();
    s.mailbox.message_mut(a).unwrap().original =
        Some(mailcraft_model::Original { data: std::sync::Arc::new(b"Subject: Kickoff\r\n\r\nThe kickoff, all of it.\r\n".to_vec()), kept: None });
    for to in [kept, filed] {
        s.run("mail.move", &json!({"ids": [a], "folder": to})).unwrap();
    }
    let m = s.mailbox.message(a).unwrap();
    assert!(m.server.is_none() && m.moving_out.is_some());
    assert!(s.mailbox.queued.iter().any(|q| matches!(q, mailcraft_model::Queued::DeleteMessage { id, .. } if id == "NEW1")));
    assert!(s.mailbox.queued.iter().any(|q| matches!(q, mailcraft_model::Queued::PlaceMessage { message, .. } if *message == a)));
}

/// #2181 review: moved on to another folder of the account before it was made there, a message is
/// looked for in the first one too.
#[test]
fn a_message_moved_on_before_it_is_made_names_the_folder_it_was_to_go_to() {
    let (mut s, _, other, a, _) = moved_into_filed();
    let inbox = s.mailbox.folder_of_kind(other, FolderKind::Inbox).unwrap();
    s.run("mail.move", &json!({"ids": [a], "folder": inbox})).unwrap();
    let asked = ews_mail_request(&s, other, false).unwrap();
    let [up] = asked.places.as_slice() else { panic!("{:?}", asked.places) };
    assert_eq!((up.to.as_str(), up.past.as_slice()), ("G1", ["G5".to_string()].as_slice()));
    // Undone, it may be in the folder it was moved on to.
    s.run("edit.undo", &json!({})).unwrap();
    let asked = ews_mail_request(&s, other, false).unwrap();
    let [up] = asked.places.as_slice() else { panic!("{:?}", asked.places) };
    assert_eq!(up.to, "G5");
    assert!(up.past.contains(&"G1".to_string()), "{:?}", up.past);
}

/// A category goes up after the copy is made, as the flag does: a server that read none in the
/// MIME doesn't take it away here.
#[test]
fn a_message_moved_in_keeps_its_categories() {
    let (mut s, _, a, _) = setup();
    let other = second(&mut s);
    let m = s.mailbox.message_mut(a).unwrap();
    m.unfetched = false;
    m.body = Body { text: "The kickoff, all of it.".into(), html: None };
    m.categories = vec!["Blue category".into()];
    let filed = s.mailbox.folder_by_server(other, "G5").unwrap();
    s.run("mail.move", &json!({"ids": [a], "folder": filed})).unwrap();
    let asked = ews_mail_request(&s, other, false).unwrap();
    let done = PlaceDone { change: asked.places[0].without_data(), outcome: made("G5", "NEW1") };
    apply_ews_mail(&mut s, EwsMailResult { placed: vec![done], partial: true, ..theirs(other) }).unwrap();
    let next = ews_mail_request(&s, other, false).unwrap().messages;
    assert!(next.iter().any(|c| matches!(c, MessageChange::Update { id, .. } if id == "NEW1")), "{next:?}");
    assert_eq!(s.mailbox.message(a).unwrap().categories, ["Blue category"]);
}

/// #3453 review: one whose download failed before it was moved is asked for again after the next
/// Send/Receive, so that it doesn't wait in the other account for the whole session.
#[test]
fn a_message_that_failed_to_download_before_its_move_is_asked_for_again() {
    let (mut s, first, _, _, _) = moved_before_its_download();
    s.graph_unfetchable.insert((first, "A1".into()));
    s.graph_unfetchable.insert((first, "Another".into()));
    apply_ews_mail(&mut s, piece(first)).unwrap();
    assert!(!s.graph_unfetchable.contains(&(first, "A1".to_string())));
    assert!(s.graph_unfetchable.contains(&(first, "Another".to_string())), "no one waits for it");
}

/// Moved to this computer, then into another account and undone, a message is still what the first
/// server has: moved back there, it isn't made a second time.
#[test]
fn an_undo_on_the_way_through_this_computer_keeps_what_the_first_server_has() {
    let (mut s, first, a, _) = setup();
    let other = second(&mut s);
    let m = s.mailbox.message_mut(a).unwrap();
    m.unfetched = false;
    m.body = Body { text: "The kickoff, all of it.".into(), html: None };
    let inbox = m.folder;
    let kept = kept_here(&mut s);
    let filed = s.mailbox.folder_by_server(other, "G5").unwrap();
    s.run("mail.move", &json!({"ids": [a], "folder": kept})).unwrap();
    s.run("mail.move", &json!({"ids": [a], "folder": filed})).unwrap();
    s.run("edit.undo", &json!({})).unwrap();
    assert_eq!(s.mailbox.message(a).unwrap().folder, kept);
    s.run("mail.move", &json!({"ids": [a], "folder": inbox})).unwrap();
    assert_eq!(s.mailbox.message(a).unwrap().server.as_ref().map(|x| x.id.as_str()), Some("A1"));
    assert!(ews_mail_request(&s, first, false).unwrap().places.is_empty());
}

/// Changed on its server by another program while it lay on this computer, a message comes down
/// again as another one: moved back, the first is made anew, for two here are never one there.
#[test]
fn a_message_its_server_gave_again_meanwhile_is_made_anew_when_moved_back() {
    for by_the_other in [false, true] {
        let (mut s, first, a, _) = setup();
        let other = second(&mut s);
        let m = s.mailbox.message_mut(a).unwrap();
        m.unfetched = false;
        m.body = Body { text: "The kickoff, all of it.".into(), html: None };
        let (inbox, server) = (m.folder, m.server.clone().unwrap());
        let kept = kept_here(&mut s);
        s.run("mail.move", &json!({"ids": [a], "folder": kept})).unwrap();
        if by_the_other {
            let filed = s.mailbox.folder_by_server(other, "G5").unwrap();
            s.run("mail.move", &json!({"ids": [a], "folder": filed})).unwrap();
        }
        let again = mailcraft_model::sync::GraphMessage { server: server.clone(), subject: "Kickoff".into(), received: 1_000, ..Default::default() };
        let from = s.mailbox.folder(inbox).unwrap().server.as_ref().unwrap().sync_state.clone();
        let page =
            EwsMessagePage { folder: server.folder.clone(), from, messages: vec![again], last: true, state: "S9".into(), ..Default::default() };
        apply_ews_mail(&mut s, EwsMailResult { pages: vec![page], partial: true, ..piece(first) }).unwrap();
        s.run("mail.move", &json!({"ids": [a], "folder": inbox})).unwrap();
        let one = |s: &Session| s.mailbox.messages.values().filter(|m| m.server.as_ref().is_some_and(|x| x.id == "A1" && !x.gone)).count();
        assert_eq!(one(&s), 1, "by the other: {by_the_other}");
        assert_eq!(ews_mail_request(&s, first, false).unwrap().places.len(), 1, "by the other: {by_the_other}");
    }
}

/// An undo of something else doesn't bring back what the server had of a message on this computer:
/// gone from there since, it is made there anew when it is moved back.
#[test]
fn an_undo_doesnt_bring_back_what_a_server_no_longer_has() {
    let (mut s, first, a, _) = setup();
    let m = s.mailbox.message_mut(a).unwrap();
    m.unfetched = false;
    m.body = Body { text: "The kickoff, all of it.".into(), html: None };
    let (inbox, was_in) = (m.folder, m.server.as_ref().unwrap().folder.clone());
    let kept = kept_here(&mut s);
    s.run("mail.move", &json!({"ids": [a], "folder": kept})).unwrap();
    s.run("mail.flag", &json!({"id": a})).unwrap();
    let from = s.mailbox.folder(inbox).unwrap().server.as_ref().unwrap().sync_state.clone();
    let page = EwsMessagePage { folder: was_in, from, removed: vec!["A1".into()], last: true, state: "S9".into(), ..Default::default() };
    apply_ews_mail(&mut s, EwsMailResult { pages: vec![page], partial: true, ..piece(first) }).unwrap();
    s.run("edit.undo", &json!({})).unwrap();
    assert!(s.mailbox.message(a).unwrap().server.as_ref().unwrap().gone);
    s.run("mail.move", &json!({"ids": [a], "folder": inbox})).unwrap();
    assert_eq!(ews_mail_request(&s, first, false).unwrap().places.len(), 1);
}

/// Undoing a move back from this computer leaves the server's message where it was before that move:
/// on the server, and nothing is asked to be deleted there, its id changed by a move there or not.
#[test]
fn an_undo_of_a_move_back_leaves_the_message_on_its_server() {
    for renamed in [false, true] {
        let (mut s, first, a, _) = setup();
        let m = s.mailbox.message_mut(a).unwrap();
        m.unfetched = false;
        m.body = Body { text: "The kickoff, all of it.".into(), html: None };
        let inbox = m.folder;
        let kept = kept_here(&mut s);
        s.run("mail.move", &json!({"ids": [a], "folder": kept})).unwrap();
        s.run("mail.move", &json!({"ids": [a], "folder": inbox})).unwrap();
        if renamed {
            s.mailbox.message_mut(a).unwrap().server.as_mut().unwrap().id = "A1b".into();
        }
        s.run("edit.undo", &json!({})).unwrap();
        let m = s.mailbox.message(a).unwrap();
        assert_eq!((m.folder, m.moving_out.is_none()), (kept, true), "renamed: {renamed}");
        assert_eq!(m.server.as_ref().map(|x| x.id.as_str()), Some(if renamed { "A1b" } else { "A1" }));
        assert!(ews_mail_request(&s, first, false).unwrap().messages.is_empty(), "renamed: {renamed}");
    }
}

/// Two messages on this computer that name one on the server (it was changed there between the two
/// moves): moved back together, or by a rule, one of them is it and the other is made anew.
#[test]
fn two_that_name_one_on_the_server_are_not_both_it_when_moved_back_together() {
    for by_rule in [false, true] {
        let (mut s, first, a, b) = setup();
        let kept = kept_here(&mut s);
        for id in [a, b] {
            let m = s.mailbox.message_mut(id).unwrap();
            m.unfetched = false;
            m.body = Body { text: "The kickoff, all of it.".into(), html: None };
        }
        let inbox = s.mailbox.message(a).unwrap().folder;
        s.run("mail.move", &json!({"ids": [a, b], "folder": kept})).unwrap();
        let server = s.mailbox.message(a).unwrap().server.clone();
        s.mailbox.message_mut(b).unwrap().server = server;
        if by_rule {
            let account = s.mailbox.message(a).unwrap().account;
            let rule = mailcraft_model::Rule {
                id: 77,
                name: "Back".into(),
                enabled: true,
                account,
                conditions: vec![mailcraft_model::Condition::FromContains(vec!["zoe".into()])],
                actions: vec![mailcraft_model::Action::MoveTo(inbox)],
                ..Default::default()
            };
            s.mailbox.rules.push(rule);
            s.run("rules.run", &json!({"folder": kept})).unwrap();
        } else {
            s.run("mail.move", &json!({"ids": [a, b], "folder": inbox})).unwrap();
        }
        assert!([a, b].iter().all(|id| s.mailbox.message(*id).unwrap().folder == inbox), "by rule: {by_rule}");
        let one = s.mailbox.messages.values().filter(|m| m.server.as_ref().is_some_and(|x| x.id == "A1" && !x.gone)).count();
        assert_eq!((one, ews_mail_request(&s, first, false).unwrap().places.len()), (1, 1), "by rule: {by_rule}");
    }
}
