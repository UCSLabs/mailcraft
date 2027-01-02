// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A Microsoft account's message from one of its mailbox's aliases (#2576), against the strict
//! stand-in. Graph is told the alias in the message's `from`, which only a draft has: a saved
//! draft is changed to say it, and a message never saved as one is made a draft from its MIME,
//! given it, and sent. A Digitally signed one still goes as its own bytes. Nothing here leaves
//! this machine; every name and message is invented.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use mailcraft_model::digital_signature::SignatureFormat;
use mailcraft_model::signing::SigningKey;
use mailcraft_model::sync::{DraftUp, GraphMailRequest, GraphMailResult, MadeDraft, SENDER_DENIED, SendOutcome, SendUp};
use mailcraft_model::{Address, Body, Message};

use super::whole_run;
use crate::graph::pace::{Gate, Retry};
use crate::graph::standin::{StandIn, TOKEN};

const QUICK: Retry = Retry { tries: 4, first_wait: Duration::from_millis(5), longest_wait: Duration::from_secs(60) };
const OWN: &str = "owner@example.org";
const ALIAS: &str = "sales@example.org";

fn run(server: &StandIn, request: GraphMailRequest) -> GraphMailResult {
    let request = GraphMailRequest { account: 3, email: OWN.into(), ..request };
    let pieces = whole_run(&server.url(), TOKEN, &request, Arc::new(Gate::new()), QUICK, &AtomicBool::new(false));
    pieces.into_iter().fold(GraphMailResult::default(), |mut all, piece| {
        all.absorb(piece);
        all
    })
}

fn alias() -> Address {
    Address::new("Owner at Sales", ALIAS)
}

fn going(from: Address) -> Message {
    Message {
        from,
        to: vec![Address::new("Kit", "kit@example.net")],
        subject: "Quote".into(),
        body: Body { text: "Hello Kit.".into(), html: None },
        message_id: "quote.1@example.org".into(),
        date: 1_790_000_000,
        ..Default::default()
    }
}

fn send(m: Message, from: Option<Address>) -> GraphMailRequest {
    GraphMailRequest { sends: vec![SendUp { message: 9, mime: Some(Box::new(m)), from, ..Default::default() }], ..Default::default() }
}

fn drafts_left(server: &StandIn) -> usize {
    let state = server.state();
    let drafts = state.well_known("drafts");
    state.mailbox.messages.values().filter(|m| m.folder == drafts && m.draft).count()
}

#[test]
fn a_message_from_an_alias_is_made_a_draft_from_that_alias_and_sent() {
    let server = StandIn::start().unwrap();
    let all = run(&server, send(going(alias()), Some(alias())));
    assert!(matches!(all.sent.as_slice(), [d] if d.outcome == SendOutcome::Sent), "{:?} {:?}", all.sent, all.errors);
    let state = server.state();
    assert_eq!(state.sent.len(), 1, "sent once");
    assert_eq!(state.sent[0].how, "send", "as a draft, which can say who it is from");
    assert_eq!(state.sent[0].from, ALIAS);
    let sent_items = state.well_known("sentitems");
    let copy = state.mailbox.messages.values().find(|m| m.folder == sent_items).expect("filed in Sent Items");
    assert_eq!(copy.from, ALIAS, "the copy filed says the alias too");
    assert!(!copy.delivery_receipt, "nobody asked for a receipt");
    drop(state);
    assert_eq!(drafts_left(&server), 0);
}

#[test]
fn a_message_from_the_mailboxs_own_address_still_goes_with_send_mail() {
    let server = StandIn::start().unwrap();
    let all = run(&server, send(going(Address::new("Owner", OWN)), None));
    assert!(matches!(all.sent.as_slice(), [d] if d.outcome == SendOutcome::Sent), "{:?} {:?}", all.sent, all.errors);
    let state = server.state();
    assert_eq!(state.sent.iter().map(|s| (s.how.as_str(), s.from.as_str())).collect::<Vec<_>>(), [("sendMail", OWN)]);
}

#[test]
fn a_message_from_an_alias_that_asks_for_a_delivery_receipt_has_both() {
    let server = StandIn::start().unwrap();
    let all = run(&server, send(Message { delivery_receipt: true, ..going(alias()) }, Some(alias())));
    assert!(matches!(all.sent.as_slice(), [d] if d.outcome == SendOutcome::Sent), "{:?} {:?}", all.sent, all.errors);
    let state = server.state();
    assert_eq!(state.sent.len(), 1);
    assert_eq!(state.sent[0].from, ALIAS);
    let sent_items = state.well_known("sentitems");
    let copy = state.mailbox.messages.values().find(|m| m.folder == sent_items).expect("filed");
    assert!(copy.delivery_receipt);
    assert_eq!(copy.from, ALIAS);
}

#[test]
fn an_alias_the_server_wont_set_holds_the_message_and_leaves_no_draft() {
    let server = StandIn::start().unwrap();
    server.state().fail_next.push(("PATCH".into(), 400, "ErrorInvalidRequest".into()));
    let all = run(&server, send(going(alias()), Some(alias())));
    assert!(
        matches!(all.sent.as_slice(), [d] if matches!(d.outcome, SendOutcome::Held { lost: false, .. })),
        "held, and known not to have gone: {:?} {:?}",
        all.sent,
        all.errors
    );
    assert!(server.state().sent.is_empty(), "never sent from the mailbox's own address instead");
    assert_eq!(drafts_left(&server), 0, "the draft that never got its `from` is taken away");
}

#[test]
fn an_alias_microsoft_wont_send_as_is_held_with_why() {
    let server = StandIn::start().unwrap();
    server.state().fail_next.push(("POST /v1.0/me/messages/*/send".into(), 403, "ErrorSendAsDenied".into()));
    let all = run(&server, send(going(alias()), Some(alias())));
    assert!(
        matches!(all.sent.as_slice(), [d] if matches!(d.outcome, SendOutcome::Held { lost: false, ref why } if why.contains("may not send as that address"))),
        "{:?} {:?}",
        all.sent,
        all.errors
    );
    assert!(server.state().sent.is_empty());
    assert_eq!(drafts_left(&server), 0, "the draft made for it is taken away in the same run");
    assert!(all.sent[0].made.as_ref().is_some_and(|made| made.gone), "{:?}", all.sent);
}

/// A refused send's draft that couldn't be taken away is said, and the next run does it, before
/// anything is sent: also when the message then goes another way, and its draft is of no send.
#[test]
fn a_refused_sends_draft_that_couldnt_be_taken_away_goes_with_the_next_run() {
    for lost in [false, true] {
        let server = StandIn::start().unwrap();
        server.state().fail_next.push(("POST /v1.0/me/messages/*/send".into(), 403, "ErrorSendAsDenied".into()));
        if lost {
            // Taken away, and nobody here knows.
            server.state().lose_next.extend(["DELETE /v1.0/me/messages/*".to_string()]);
        } else {
            server.state().fail_next.push(("DELETE".into(), 500, "InternalServerError".into()));
        }
        let all = run(&server, send(going(alias()), Some(alias())));
        assert!(matches!(all.sent.as_slice(), [d] if matches!(d.outcome, SendOutcome::Held { lost: false, .. })), "{:?}", all.sent);
        let made = all.sent[0].made.clone().unwrap_or_else(|| panic!("said: {:?}", all.sent));
        if !lost {
            assert!(!made.gone);
            assert_eq!(drafts_left(&server), 1);
        }
        let request = GraphMailRequest { made_drafts: vec![made.clone()], ..send(going(Address::new("Owner", OWN)), None) };
        let all = run(&server, request);
        assert_eq!(all.made_drafts, [MadeDraft { gone: true, ..made }], "{:?}", all.errors);
        assert_eq!(drafts_left(&server), 0);
        assert_eq!(server.state().sent.iter().map(|s| (s.how.as_str(), s.from.as_str())).collect::<Vec<_>>(), [("sendMail", OWN)]);
    }
}

/// Somebody changed the draft since (in Outlook, on a phone): it is never taken away, whatever finds
/// it: the next run by its id, or a send again by its Message-ID or, should Microsoft give it one of
/// its own, by the marker. The message itself goes once.
#[test]
fn a_draft_changed_since_it_was_made_is_never_taken_away() {
    for own_message_ids in [false, true] {
        for known in [false, true] {
            let server = StandIn::start().unwrap();
            server.state().mailbox.own_message_ids = own_message_ids;
            server.state().fail_next.push(("POST /v1.0/me/messages/*/send".into(), 403, "ErrorSendAsDenied".into()));
            server.state().fail_next.push(("DELETE".into(), 500, "InternalServerError".into()));
            let all = run(&server, send(going(alias()), Some(alias())));
            let made = all.sent[0].made.clone().unwrap();
            server.state().mailbox.update(&made.id, |m| {
                m.body = "Changed on the phone.".into();
                m.modified = Some(m.received + 600);
            });
            let made_drafts = if known { vec![made.clone()] } else { Vec::new() };
            let all = run(&server, GraphMailRequest { made_drafts, ..send(going(alias()), Some(alias())) });
            let of = format!("its own Message-ID: {own_message_ids}, known: {known}");
            assert!(matches!(all.sent.as_slice(), [d] if d.outcome == SendOutcome::Sent), "{of}: {:?} {:?}", all.sent, all.errors);
            assert_eq!(all.made_drafts.iter().map(|m| m.gone).collect::<Vec<_>>(), Vec::<bool>::new(), "{of}");
            let state = server.state();
            assert_eq!(state.mailbox.messages.get(&made.id).map(|m| (m.draft, m.body.as_str())), Some((true, "Changed on the phone.")), "{of}");
            assert_eq!(state.sent.len(), 1, "{of}: sent once");
        }
    }
}

/// One left as it was made goes before the message is sent again, found by either way, by the delete
/// its owner can get it back from.
#[test]
fn a_leftover_nobody_changed_goes_before_the_next_try() {
    for own_message_ids in [false, true] {
        let server = StandIn::start().unwrap();
        server.state().mailbox.own_message_ids = own_message_ids;
        // (The answer to the send lost before it went: refused here, as the stand-in has it.)
        server.state().fail_next.push(("POST /v1.0/me/messages/*/send".into(), 500, "InternalServerError".into()));
        let all = run(&server, send(going(alias()), Some(alias())));
        assert!(matches!(all.sent.as_slice(), [d] if matches!(d.outcome, SendOutcome::Held { lost: true, .. })), "{:?}", all.sent);
        assert!(all.sent[0].made.as_ref().is_some_and(|m| !m.gone), "it may be on its way: not taken away now, but said");
        assert_eq!(drafts_left(&server), 1);
        let all = run(&server, send(going(alias()), Some(alias())));
        assert!(matches!(all.sent.as_slice(), [d] if d.outcome == SendOutcome::Sent), "{:?} {:?}", all.sent, all.errors);
        assert_eq!(drafts_left(&server), 0);
        assert_eq!(server.state().sent.len(), 1);
        assert!(server.state().mailbox.purged.is_empty(), "recoverable");
    }
}

/// A send the server was too busy for waits; the draft made for it is said all the same.
#[test]
fn the_draft_of_a_send_that_waits_is_said() {
    let server = StandIn::start().unwrap();
    server.state().fail_next.push(("POST /v1.0/me/messages/*/send".into(), 401, "InvalidAuthenticationToken".into()));
    let all = run(&server, send(going(alias()), Some(alias())));
    assert!(matches!(all.sent.as_slice(), [d] if d.outcome == SendOutcome::Waits && d.made.is_some()), "{:?} {:?}", all.sent, all.errors);
}

/// The address of a saved draft refused, when its From is changed: said as that, not as a refusal
/// of the account.
#[test]
fn a_saved_drafts_address_refused_is_said_as_the_address() {
    let up = || DraftUp { message: 9, id: String::new(), marker: "mailcraft-draft-9-1".into(), saves: 1, from: Some(alias()), ..Default::default() };
    let server = StandIn::start().unwrap();
    server.state().fail_next.push(("POST /v1.0/me/messages".into(), 403, "ErrorSendAsDenied".into()));
    let all = run(&server, GraphMailRequest { drafts: vec![up()], ..Default::default() });
    assert!(matches!(all.drafts.as_slice(), [d] if d.sender_refused && d.refused == Some(403)), "{:?}", all.drafts);
    let made = run(&server, GraphMailRequest { drafts: vec![up()], ..Default::default() }).drafts[0].id.clone();
    for code in ["ErrorSendAsDenied", "ErrorAccessDenied"] {
        server.state().fail_next.push(("PATCH".into(), 403, code.into()));
        let sends = vec![SendUp { message: 9, draft: Some(DraftUp { id: made.clone(), ..up() }), ..Default::default() }];
        let all = run(&server, GraphMailRequest { sends, ..Default::default() });
        let why = if code == "ErrorSendAsDenied" { SENDER_DENIED } else { super::MAY_NOT_SEND };
        assert!(matches!(all.sent.as_slice(), [d] if d.outcome == SendOutcome::Held { lost: false, why: why.into() }), "{:?}", all.sent);
    }
}

#[test]
fn a_saved_draft_from_an_alias_is_changed_to_say_so_and_sent() {
    let server = StandIn::start().unwrap();
    // The draft goes up first, as one saved from the alias, and is then sent.
    let made = run(
        &server,
        GraphMailRequest {
            drafts: vec![DraftUp {
                message: 9,
                marker: "mailcraft-draft-9-1".into(),
                saves: 1,
                subject: Some("Quote".into()),
                from: Some(alias()),
                to: Some(vec![Address::new("Kit", "kit@example.net")]),
                ..Default::default()
            }],
            ..Default::default()
        },
    );
    let draft = made.drafts.first().cloned().unwrap_or_else(|| panic!("made: {:?}", made.errors));
    assert_eq!(server.state().mailbox.messages.get(&draft.id).map(|m| m.from.clone()).as_deref(), Some(ALIAS), "the draft says the alias");
    // (Sent, it goes up whole, as the engine sends it: `draft_up_whole`.)
    let up = DraftUp {
        message: 9,
        id: draft.id.clone(),
        marker: "mailcraft-draft-9-1".into(),
        change_key: draft.change_key.clone(),
        saves: 1,
        subject: Some("Quote".into()),
        from: Some(alias()),
        to: Some(vec![Address::new("Kit", "kit@example.net")]),
        ..Default::default()
    };
    let all = run(&server, GraphMailRequest { sends: vec![SendUp { message: 9, draft: Some(up), ..Default::default() }], ..Default::default() });
    assert!(matches!(all.sent.as_slice(), [d] if d.outcome == SendOutcome::Sent), "{:?} {:?}", all.sent, all.errors);
    let state = server.state();
    assert_eq!(state.sent.iter().map(|s| (s.how.as_str(), s.from.as_str())).collect::<Vec<_>>(), [("send", ALIAS)]);
}

#[test]
fn a_signed_message_from_an_alias_still_goes_as_its_own_bytes() {
    let server = StandIn::start().unwrap();
    let key = SigningKey::new(SignatureFormat::Smime, &"AB".repeat(32), "Owner").unwrap_or_else(|| panic!("a key"));
    let m = Message { sign_with: Some(key), ..going(alias()) };
    let entity = mailcraft_mime_model::signable(&m);
    let body = mailcraft_mime::multipart_signed(&entity, mailcraft_mime::SignatureKind::Smime, "sha-256", &[0x30, 0x03, 0x02, 0x01, 0x01])
        .unwrap_or_else(|e| panic!("{e}"));
    let m = Message { original: mailcraft_model::Original::new(body), ..m };
    let all = run(&server, send(m, Some(alias())));
    assert!(matches!(all.sent.as_slice(), [d] if d.outcome == SendOutcome::Sent), "{:?} {:?}", all.sent, all.errors);
    let state = server.state();
    let sent = state.sent.first().cloned().unwrap_or_default();
    assert_eq!(sent.how, "sendMail", "a signed message is never made again on the server");
    let parts = mailcraft_mime::signed_parts(&sent.mime).unwrap_or_else(|| panic!("sent signed"));
    assert_eq!(parts.content, entity, "what was signed went byte for byte");
    let head = String::from_utf8_lossy(&sent.mime);
    assert!(head.lines().any(|l| l.starts_with("From:") && l.contains(ALIAS)), "the alias is in its From line: {head}");
}

/// CodeRabbit on #3046: a draft an interrupted try left (the answer to making it lost) is taken
/// away before another is made. When Drafts can't be looked through for it, no other is made: the
/// next try takes the leftover away and the message goes once, with no copy left behind.
#[test]
fn no_second_draft_is_made_while_a_leftover_cant_be_looked_for() {
    let server = StandIn::start().unwrap();
    server.state().lose_next.push("POST /v1.0/me/messages".into());
    let all = run(&server, send(going(alias()), Some(alias())));
    assert!(matches!(all.sent.as_slice(), [done] if matches!(done.outcome, SendOutcome::Held { lost: false, .. })), "{:?}", all.sent);
    assert_eq!(drafts_left(&server), 1, "made, and the answer never came back");
    // The look for it fails (a 500 isn't tried again): nothing is made or sent.
    server.state().fail_next.push(("GET /v1.0/me/mailFolders/drafts/messages".into(), 500, "InternalServerError".into()));
    let all = run(&server, send(going(alias()), Some(alias())));
    assert!(server.state().sent.is_empty(), "{:?} {:?}", all.sent, all.errors);
    assert!(all.sent.iter().all(|d| d.outcome != SendOutcome::Sent), "{:?}", all.sent);
    assert_eq!(drafts_left(&server), 1, "no second draft beside the leftover");
    // The next try: the leftover goes, then the message, once.
    let all = run(&server, send(going(alias()), Some(alias())));
    assert!(matches!(all.sent.as_slice(), [done] if done.outcome == SendOutcome::Sent), "{:?} {:?}", all.sent, all.errors);
    assert_eq!(drafts_left(&server), 0);
    assert_eq!(server.state().sent.len(), 1);
}

/// benandez on #3046: a refused stamp names, in the log, all that was asked for.
#[test]
fn a_refused_stamp_names_all_that_was_refused() {
    let alias = Address::new("Ada at Sales", "sales@contoso.example");
    let refused = |receipt, from| super::send::Stamp { receipt, from }.refused();
    assert_eq!(refused(true, Some(&alias)), "a delivery receipt and the address a message is from could not be set");
    assert_eq!(refused(true, None), "a delivery receipt could not be set");
    assert_eq!(refused(false, Some(&alias)), "the address a message is from could not be set");
}

/// A server too busy to delete it is not asked again in the same run: somebody may change the draft
/// in the wait. The next run looks first, and leaves that one alone.
#[test]
fn the_delete_is_asked_once_and_never_after_a_wait() {
    for status in [429, 503, 504] {
        let server = StandIn::start().unwrap();
        server.state().fail_next.push(("POST /v1.0/me/messages/*/send".into(), 403, "ErrorSendAsDenied".into()));
        server.state().fail_next.push(("DELETE".into(), status, "TooManyRequests".into()));
        let all = run(&server, send(going(alias()), Some(alias())));
        let made = all.sent[0].made.clone().unwrap();
        assert!(!made.gone && !made.stuck, "{status}: {made:?}");
        assert_eq!(drafts_left(&server), 1, "{status}: asked once");
        let all = run(&server, GraphMailRequest { made_drafts: vec![made], ..Default::default() });
        assert!(matches!(all.made_drafts.as_slice(), [m] if m.gone), "{status}: {:?}", all.made_drafts);
        assert_eq!(drafts_left(&server), 0, "{status}");
        assert!(server.state().mailbox.purged.is_empty(), "never for good");
    }
}

/// The answer to a send was lost, and it went after all, filed or not yet: sent again by its owner,
/// it isn't, and that is said. One the server still has as a draft, unchanged, goes again.
#[test]
fn a_send_whose_answer_was_lost_is_not_made_again_once_it_went() {
    for own_message_ids in [false, true] {
        let server = StandIn::start().unwrap();
        server.state().mailbox.own_message_ids = own_message_ids;
        server.state().lose_next.push("POST /v1.0/me/messages/*/send".into());
        let all = run(&server, send(going(alias()), Some(alias())));
        assert!(matches!(all.sent.as_slice(), [d] if matches!(d.outcome, SendOutcome::Held { lost: true, .. })), "{:?}", all.sent);
        let all = run(&server, send(going(alias()), Some(alias())));
        assert!(
            matches!(all.sent.as_slice(), [d] if d.outcome == SendOutcome::Sent && d.made.as_ref().is_some_and(|m| m.sent_before)),
            "{:?} {:?}",
            all.sent,
            all.errors
        );
        assert_eq!(server.state().sent.len(), 1, "sent once");
    }
}

/// A leftover the server won't delete doesn't hold the message, and is said; nor does one such draft
/// keep the others from being taken away.
#[test]
fn a_leftover_that_cant_be_deleted_holds_nothing_up() {
    for status in [400, 403, 500] {
        let server = StandIn::start().unwrap();
        let mut left = Vec::new();
        for _ in 0..2 {
            server.state().fail_next.push(("POST /v1.0/me/messages/*/send".into(), 403, "ErrorSendAsDenied".into()));
            server.state().fail_next.push(("DELETE".into(), 503, "x".into()));
            let message = Message { message_id: format!("one-{}@example.org", left.len()), ..going(alias()) };
            left.extend(run(&server, send(message, Some(alias()))).sent[0].made.clone());
        }
        assert_eq!(drafts_left(&server), 2);
        server.state().fail_next.push(("DELETE".into(), status, "ErrorInvalidRequest".into()));
        let all = run(&server, GraphMailRequest { made_drafts: left.clone(), ..Default::default() });
        assert_eq!(all.made_drafts.iter().map(|m| (m.gone, m.stuck)).collect::<Vec<_>>(), [(false, true), (true, false)], "{status}");
        server.state().fail_next.push(("DELETE".into(), status, "ErrorInvalidRequest".into()));
        let message = Message { message_id: "one-0@example.org".into(), ..going(alias()) };
        let all = run(&server, send(message, Some(alias())));
        assert!(
            matches!(all.sent.as_slice(), [d] if d.outcome == SendOutcome::Sent && d.made.as_ref().is_some_and(|m| m.gone && m.stuck)),
            "{status}: {:?} {:?}",
            all.sent,
            all.errors
        );
    }
}
