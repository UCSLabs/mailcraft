// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Mail made in a folder from another mailbox, and the originals that go once it is there (#451),
//! against the strict stand-in: all of a folder's mail in one request and not a request for each,
//! received mail and not drafts, a make whose answer was lost found by its marker and never made
//! twice, a folder that is gone, mail too big for one request, and the originals removed in one
//! request and recoverable.

use std::cell::Cell;

use mailcraft_model::sync::{EwsMailRequest, EwsMailResult, MessageChange, MessageOutcome, PlaceUp};
use mailcraft_model::{Address, Body, Message};

use crate::standin::StandIn;
use crate::up_tests::{Answering, Losing, answer_of, base, message_of, run, run_with};

fn whole(subject: &str, text: &str) -> Message {
    Message {
        subject: subject.into(),
        from: Address::new("Bob", "bob@example.org"),
        to: vec![Address::new("Ada", "ada@example.org")],
        date: 1_791_900_000,
        received: 1_791_900_060,
        message_id: format!("{subject}@example.org"),
        body: Body { text: text.into(), html: None },
        ..Default::default()
    }
}

fn place(message: u64, folder: &str, subject: &str, text: &str, read: bool) -> PlaceUp {
    PlaceUp {
        message,
        to: folder.into(),
        marker: format!("mailcraft-place-{message}"),
        moved: true,
        subject: subject.into(),
        date: 1_791_900_000,
        received: 1_791_900_060,
        read,
        whole: Some(Box::new(whole(subject, text))),
        ..Default::default()
    }
}

fn created(standin: &StandIn) -> usize {
    standin.state().requests.iter().filter(|r| r.operation == "CreateItem").count()
}

#[test]
fn mail_from_another_mailbox_goes_into_one_folder_in_one_request_as_received_mail() {
    let standin = StandIn::new();
    let filed = standin.state().add_folder("Filed");
    let places = vec![place(1, &filed, "One", "a", false), place(2, &filed, "Two", "b", true), place(3, &filed, "Three", "c", false)];
    let result = run(&standin, &EwsMailRequest { places, ..base() });

    assert_eq!(result.placed.len(), 3);
    for done in &result.placed {
        let MessageOutcome::Done { folder, id, .. } = &done.outcome else { panic!("{:?}", done.outcome) };
        assert!(*folder == filed && !id.is_empty());
        // (What goes back names what was asked, without the message itself.)
        assert!(done.change.whole.is_none());
    }
    // One request for all three, and one to look for what an earlier run may have made.
    assert_eq!(created(&standin), 1);
    let state = standin.state();
    assert_eq!(state.requests.iter().filter(|r| r.operation == "FindItem").count(), 1);
    let items: Vec<_> = state.items.iter().filter(|i| i.folder == filed).collect();
    assert_eq!(items.len(), 3);
    for item in &items {
        // Received mail, with the flags, the time it was received and the marker it was asked with.
        assert!(!item.draft && !item.marker.is_empty());
        assert_eq!(item.received, mailcraft_time::format_iso_utc(1_791_900_060));
        assert_eq!(item.sent, mailcraft_time::format_iso_utc(1_791_900_000));
    }
    assert_eq!(items.iter().map(|i| i.read).collect::<Vec<_>>(), [false, true, false]);
    // The message as MIME: its subject and its text are in what the server was given.
    let two = String::from_utf8_lossy(&items[1].mime).into_owned();
    assert!(two.contains("Subject: Two") && two.contains('b'), "{two}");
}

#[test]
fn a_make_whose_answer_was_lost_is_found_by_its_marker_and_never_made_twice() {
    let standin = StandIn::new();
    let filed = standin.state().add_folder("Filed");
    let places = vec![place(1, &filed, "One", "a", false), place(2, &filed, "Two", "b", false)];
    let request = EwsMailRequest { places, ..base() };

    // The server made both; the answer never came: nothing is said of them, and nothing is made again here.
    let losing = Losing { inner: &standin, operation: "CreateItem", lost: Cell::new(1) };
    let (pieces, _) = run_with(&losing, &request);
    assert!(pieces.iter().all(|piece| piece.placed.is_empty()));
    assert_eq!(standin.state().items.iter().filter(|i| i.folder == filed).count(), 2);

    // The next run finds them by their markers, and answers with the ids they have: none is made again.
    let result = run(&standin, &request);
    assert_eq!(result.placed.len(), 2);
    let state = standin.state();
    assert_eq!(state.items.iter().filter(|i| i.folder == filed).count(), 2, "made twice");
    for done in &result.placed {
        let MessageOutcome::Done { id, .. } = &done.outcome else { panic!("{:?}", done.outcome) };
        assert!(state.item(id).is_some_and(|item| item.folder == filed));
    }
    assert_eq!(state.requests.iter().filter(|r| r.operation == "CreateItem").count(), 1);
}

/// A server that is busy for one message of a batch and has made the others: those are made, the
/// busy one is left for the next run (which looks for it by its marker), and the request is not
/// asked again after a wait, or the messages already made would be made a second time.
#[test]
fn a_busy_message_beside_messages_that_were_made_is_left_for_the_next_run_and_the_rest_are_not_made_again() {
    let standin = StandIn::new();
    let filed = standin.state().add_folder("Filed");
    let made = "<m:CreateItemResponseMessage ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode><m:Items>\
                <t:Message><t:ItemId Id=\"AAMkMadeOne\" ChangeKey=\"CK1\"/></t:Message></m:Items></m:CreateItemResponseMessage>";
    let answer = answer_of("CreateItem", &(made.to_owned() + &message_of("CreateItem", "Error", "ErrorServerBusy")));
    let busy = Answering { inner: &standin, operation: "CreateItem", answer };
    let places = vec![place(1, &filed, "One", "a", false), place(2, &filed, "Two", "b", false)];
    let (pieces, waits) = run_with(&busy, &EwsMailRequest { places, ..base() });
    let mut result = EwsMailResult::default();
    pieces.into_iter().for_each(|piece| result.absorb(piece));

    assert!(waits.is_empty(), "the batch is not asked again after a wait: {waits:?}");
    assert!(
        matches!(result.placed.as_slice(), [done] if done.change.message == 1 && matches!(&done.outcome, MessageOutcome::Done { id, .. } if id == "AAMkMadeOne")),
        "only the message that was made is said to be: {:?}",
        result.placed
    );
}

#[test]
fn a_folder_that_is_gone_is_said_so_and_nothing_is_made() {
    let standin = StandIn::new();
    let result = run(&standin, &EwsMailRequest { places: vec![place(1, "AAMkGoneFolder", "One", "a", false)], ..base() });
    assert!(matches!(result.placed.as_slice(), [done] if done.outcome == MessageOutcome::Gone), "{:?}", result.placed);
    assert_eq!(created(&standin), 0);
}

#[test]
fn mail_that_is_too_big_for_one_request_goes_in_as_many_as_it_takes() {
    let standin = StandIn::new();
    let filed = standin.state().add_folder("Filed");
    // 5 MB each: two don't go in one request of 8 MB.
    let big = "x".repeat(5_000_000);
    let places = vec![place(1, &filed, "One", &big, false), place(2, &filed, "Two", &big, false), place(3, &filed, "Three", "small", false)];
    let result = run(&standin, &EwsMailRequest { places, ..base() });
    assert_eq!(result.placed.len(), 3);
    assert!(result.placed.iter().all(|done| matches!(done.outcome, MessageOutcome::Done { .. })));
    // (The first goes by itself; the second and the small one after it go together.)
    assert_eq!(created(&standin), 2);
    assert_eq!(standin.state().items.iter().filter(|i| i.folder == filed).count(), 3);
}

#[test]
fn originals_moved_out_of_the_account_go_in_one_request_and_stay_recoverable() {
    let standin = StandIn::new();
    let ids: Vec<String> = ["One", "Two", "Three"].iter().map(|subject| standin.state().deliver("inbox", subject, false)).collect();
    let changes: Vec<MessageChange> = ids.iter().zip(1..).map(|(id, message)| MessageChange::MovedOut { message, id: id.clone() }).collect();
    let result = run(&standin, &EwsMailRequest { messages: changes, ..base() });
    assert_eq!(result.messages.len(), 3);
    assert!(result.messages.iter().all(|done| matches!(done.outcome, MessageOutcome::Done { .. })));
    let state = standin.state();
    assert_eq!(state.requests.iter().filter(|r| r.operation == "DeleteItem").count(), 1);
    // Never for good: the owner can get them back from the dumpster.
    assert_eq!(state.deletes, ["SoftDelete"]);
    assert!(state.items.is_empty());
}
