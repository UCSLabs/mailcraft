// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Mail made in a folder from another mailbox, and the originals that go once it is there (#451),
//! against the strict stand-in: all of a folder's mail in one request and not a request for each,
//! received mail and not drafts, a make whose answer was lost found by its marker and never made
//! twice, a folder that is gone, mail too big for one request, and the originals removed in one
//! request and recoverable.

use std::cell::Cell;
use std::future::Future;

use mailcraft_model::sync::{
    EwsMailRequest, EwsMailResult, MAX_PLACE_TRIES, MessageChange, MessageOutcome, PLACE_TOO_LARGE, PLACE_UNANSWERED, PlaceUp,
};
use mailcraft_model::{Address, Body, Message};

use crate::http::{HttpExchange, HttpRequest, HttpResponse, TransportError};
use crate::standin::{StandIn, block_on};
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

/// Answers the first `bad` requests of `operation` with `answer` (the stand-in has not seen them),
/// and the rest as the stand-in does.
struct FirstAnswered<'a> {
    inner: &'a StandIn,
    operation: &'static str,
    answer: HttpResponse,
    bad: Cell<u32>,
}

impl HttpExchange for FirstAnswered<'_> {
    fn exchange(&self, request: &HttpRequest) -> impl Future<Output = Result<HttpResponse, TransportError>> {
        let body = String::from_utf8_lossy(request.body()).into_owned();
        let hit = body.contains(&format!("<m:{} ", self.operation)) || body.contains(&format!("<m:{}>", self.operation));
        let bad = hit && self.bad.get() > 0;
        if bad {
            self.bad.set(self.bad.get() - 1);
        }
        std::future::ready(if bad { Ok(self.answer.clone()) } else { block_on(self.inner.exchange(request)).unwrap() })
    }
}

fn joined(pieces: Vec<EwsMailResult>) -> EwsMailResult {
    let mut result = EwsMailResult::default();
    pieces.into_iter().for_each(|piece| result.absorb(piece));
    result
}

fn tried(mut up: PlaceUp, tries: u8) -> PlaceUp {
    up.tries = tries;
    up
}

#[test]
fn a_batch_whose_answer_cant_be_used_is_counted_and_the_later_batches_of_its_folder_still_go() {
    let standin = StandIn::new();
    let filed = standin.state().add_folder("Filed");
    // 5 MB each: the first goes by itself, the second and the small one after it together.
    let big = "x".repeat(5_000_000);
    let places = vec![place(1, &filed, "One", &big, false), place(2, &filed, "Two", &big, false), place(3, &filed, "Three", "small", false)];
    // (An answer with no message for each: the first batch's.)
    let answer = answer_of("CreateItem", "");
    let first_bad = FirstAnswered { inner: &standin, operation: "CreateItem", answer, bad: Cell::new(1) };
    let (pieces, _) = run_with(&first_bad, &EwsMailRequest { places, ..base() });
    let result = joined(pieces);

    // The first is not said made nor refused: it is counted, and looked for next run.
    assert_eq!(result.unsettled.iter().map(|up| up.message).collect::<Vec<_>>(), [1]);
    assert!(result.unsettled.iter().all(|up| up.whole.is_none()));
    // The batch after it went all the same, with its own markers.
    let made: Vec<u64> = result.placed.iter().filter(|d| matches!(d.outcome, MessageOutcome::Done { .. })).map(|d| d.change.message).collect();
    assert_eq!(made, [2, 3], "{:?}", result.placed);
    assert_eq!(standin.state().items.iter().filter(|i| i.folder == filed).count(), 2);
}

#[test]
fn a_lost_answer_is_counted_too() {
    let standin = StandIn::new();
    let filed = standin.state().add_folder("Filed");
    let losing = Losing { inner: &standin, operation: "CreateItem", lost: Cell::new(1) };
    let (pieces, _) = run_with(&losing, &EwsMailRequest { places: vec![place(1, &filed, "One", "a", false)], ..base() });
    let result = joined(pieces);
    assert!(result.placed.is_empty(), "{:?}", result.placed);
    assert_eq!(result.unsettled.iter().map(|up| up.message).collect::<Vec<_>>(), [1]);
}

#[test]
fn a_message_tried_too_often_and_not_on_the_server_is_refused_and_not_asked_again() {
    let standin = StandIn::new();
    let filed = standin.state().add_folder("Filed");
    let places = vec![tried(place(1, &filed, "One", "a", false), MAX_PLACE_TRIES), tried(place(2, &filed, "Two", "b", false), MAX_PLACE_TRIES - 1)];
    let result = run(&standin, &EwsMailRequest { places, ..base() });

    // Looked for first; not there, so refused, and not made: the other, not yet tried so often, is.
    assert!(
        result.placed.iter().any(|d| d.change.message == 1 && d.outcome == MessageOutcome::Refused { status: PLACE_UNANSWERED }),
        "{:?}",
        result.placed
    );
    assert!(result.placed.iter().any(|d| d.change.message == 2 && matches!(d.outcome, MessageOutcome::Done { .. })), "{:?}", result.placed);
    let state = standin.state();
    let items: Vec<_> = state.items.iter().filter(|i| i.folder == filed).collect();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].marker, "mailcraft-place-2");
}

#[test]
fn a_message_tried_too_often_that_an_earlier_try_made_is_that_one() {
    let standin = StandIn::new();
    let filed = standin.state().add_folder("Filed");
    let up = place(1, &filed, "One", "a", false);
    // (Made by a try whose answer was lost.)
    let losing = Losing { inner: &standin, operation: "CreateItem", lost: Cell::new(1) };
    run_with(&losing, &EwsMailRequest { places: vec![up.clone()], ..base() });
    let result = run(&standin, &EwsMailRequest { places: vec![tried(up, MAX_PLACE_TRIES)], ..base() });
    assert!(matches!(result.placed.as_slice(), [d] if matches!(d.outcome, MessageOutcome::Done { .. })), "{:?}", result.placed);
}

#[test]
fn a_message_bigger_than_a_request_can_carry_is_refused_at_once() {
    let standin = StandIn::new();
    let filed = standin.state().add_folder("Filed");
    // 48 MB: over 64 MB as base64.
    let huge = "x".repeat(48 * 1024 * 1024);
    let places = vec![place(1, &filed, "Huge", &huge, false), place(2, &filed, "Small", "b", false)];
    let result = run(&standin, &EwsMailRequest { places, ..base() });
    assert!(
        result.placed.iter().any(|d| d.change.message == 1 && d.outcome == MessageOutcome::Refused { status: PLACE_TOO_LARGE }),
        "{:?}",
        result.placed
    );
    assert!(result.placed.iter().any(|d| d.change.message == 2 && matches!(d.outcome, MessageOutcome::Done { .. })));
    assert!(result.unsettled.is_empty());
    assert_eq!(standin.state().items.iter().filter(|i| i.folder == filed).count(), 1);
}

#[test]
fn a_refusal_of_the_whole_request_is_each_ones() {
    let standin = StandIn::new();
    let filed = standin.state().add_folder("Filed");
    let answer = answer_of("CreateItem", &message_of("CreateItem", "Error", "ErrorAccessDenied"));
    let refusing = Answering { inner: &standin, operation: "CreateItem", answer };
    let places = vec![place(1, &filed, "One", "a", false), place(2, &filed, "Two", "b", false)];
    let (pieces, _) = run_with(&refusing, &EwsMailRequest { places, ..base() });
    let result = joined(pieces);
    assert_eq!(result.placed.len(), 2, "{:?}", result.placed);
    assert!(result.placed.iter().all(|d| d.outcome == MessageOutcome::Refused { status: 403 }), "{:?}", result.placed);
    assert!(result.unsettled.is_empty());
}

#[test]
fn a_look_for_markers_that_fails_is_counted_and_one_tried_too_often_is_refused() {
    let standin = StandIn::new();
    let filed = standin.state().add_folder("Filed");
    let answer = answer_of("FindItem", &message_of("FindItem", "Error", "ErrorInvalidRestriction"));
    let failing = Answering { inner: &standin, operation: "FindItem", answer };
    let places = vec![place(1, &filed, "One", "a", false), tried(place(2, &filed, "Two", "b", false), MAX_PLACE_TRIES)];
    let (pieces, _) = run_with(&failing, &EwsMailRequest { places, ..base() });
    let result = joined(pieces);
    // Nothing is made without the look: one is counted, the one tried too often is refused.
    assert_eq!(created(&standin), 0);
    assert_eq!(result.unsettled.iter().map(|up| up.message).collect::<Vec<_>>(), [1]);
    assert!(
        matches!(result.placed.as_slice(), [d] if d.change.message == 2 && d.outcome == MessageOutcome::Refused { status: PLACE_UNANSWERED }),
        "{:?}",
        result.placed
    );
}

/// #2181 review: a make whose answer was lost, and the message moved on to another folder of the
/// account before the next run, is found where it was made and not made a second time.
#[test]
fn a_message_moved_on_after_a_lost_answer_is_found_where_it_was_made() {
    let standin = StandIn::new();
    let filed = standin.state().add_folder("Filed");
    let projects = standin.state().add_folder("Projects");
    let losing = Losing { inner: &standin, operation: "CreateItem", lost: Cell::new(1) };
    run_with(&losing, &EwsMailRequest { places: vec![place(1, &filed, "One", "a", false)], ..base() });
    let moved_on = PlaceUp { past: vec!["no such folder".into(), filed.clone()], ..place(1, &projects, "One", "a", false) };
    let result = run(&standin, &EwsMailRequest { places: vec![moved_on], ..base() });
    let [done] = result.placed.as_slice() else { panic!("{:?}", result.placed) };
    let MessageOutcome::Done { folder, .. } = &done.outcome else { panic!("{:?}", done.outcome) };
    assert_eq!((folder, created(&standin)), (&filed, 1));
    assert_eq!(standin.state().items.len(), 1);
}
