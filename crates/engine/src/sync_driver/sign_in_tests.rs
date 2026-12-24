// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A server's no to a password that it doesn't call wrong (#2804): how long what starts by itself
//! waits, what ends the wait, and that it is kept with the mailbox.

use mailcraft_model::sync::{SignInNo, SyncResult};
use mailcraft_model::{Address, FolderKind, Id, Message};
use serde_json::json;

use crate::Session;
use crate::cmd::account::{SyncTotals, apply_sync_part};

const NOW: i64 = 1_791_993_600;
const MINUTE: i64 = 60;

fn no(ask: bool) -> SignInNo {
    SignInNo { said: "Couldn't check for new mail: sign-in failed: LOGIN failed.".into(), ask }
}

fn rig() -> (Session, Id) {
    let mut s = Session::at(mailcraft_model::Mailbox::with_local_account("", ""), NOW, 0);
    let added = s.run(
        "account.add",
        &json!({"email": "ada@mail.example", "incoming": {"host": "imap.mail.example", "port": 993}, "outgoing": {"host": "smtp.mail.example", "port": 465}}),
    );
    let id = added.unwrap()["id"].as_u64().unwrap();
    (s, id)
}

fn at(s: &mut Session, now: i64) {
    s.clock.now = Some(now);
}

#[test]
fn each_wait_is_twice_the_last_up_to_four_hours_and_a_busy_server_s_half_an_hour() {
    for (ask, outgoing, waits) in [
        (true, false, [5, 10, 20, 40, 80, 160, 240, 240]),
        (false, false, [5, 10, 20, 30, 30, 30, 30, 30]),
        (true, true, [5, 10, 20, 30, 30, 30, 30, 30]),
    ] {
        let (mut s, a) = rig();
        let mut now = NOW;
        for wait in waits {
            at(&mut s, now);
            s.note_sign_in_no(a, outgoing, &no(ask));
            assert!(s.sign_in_waits(a, outgoing) && !s.sign_in_waits(a, !outgoing));
            at(&mut s, now + wait * MINUTE - 1);
            assert!(s.sign_in_waits(a, outgoing), "{wait}");
            now += wait * MINUTE;
            at(&mut s, now);
            assert!(!s.sign_in_waits(a, outgoing), "{wait}");
            assert!(s.sign_in_trouble(a, outgoing).is_some(), "over, but not in");
        }
    }
}

/// The background worker's process ends after each run: what it learnt is in the mailbox.
#[test]
fn the_wait_is_kept_with_the_mailbox_and_a_jump_of_the_clock_holds_nobody_up() {
    let (mut s, a) = rig();
    let rev = s.rev();
    for _ in 0..4 {
        s.note_sign_in_no(a, false, &no(true));
    }
    assert!(s.rev() != rev, "there is something to save");
    let kept = serde_json::to_string(&s.mailbox).unwrap();
    let mut later = Session::at(serde_json::from_str(&kept).unwrap(), NOW + 39 * MINUTE, 0);
    assert!(later.sign_in_waits(a, false));
    // The clock is set back, by a day or by a year: an account is never held up by it.
    for back in [1, 86_400, 366 * 86_400] {
        at(&mut later, NOW - back);
        assert!(!later.sign_in_waits(a, false), "{back}");
    }
    // It was ahead when the server said no, and was put right since.
    at(&mut later, NOW + 10 * 366 * 86_400);
    later.note_sign_in_no(a, false, &no(true));
    at(&mut later, NOW);
    assert!(!later.sign_in_waits(a, false));
    // And what a file says is bounded.
    let w = &mut later.mailbox.account_mut(a).unwrap().sign_in_waits[0];
    (w.since, w.until, w.tries) = (i64::MIN, i64::MAX, u32::MAX);
    assert!(!later.sign_in_waits(a, false));
    later.note_sign_in_no(a, false, &no(true));
    at(&mut later, NOW + 240 * MINUTE);
    assert!(!later.sign_in_waits(a, false));
}

#[test]
fn what_ends_a_wait_and_what_only_lets_one_try_go() {
    let (mut s, a) = rig();
    let both = |s: &mut Session| {
        s.note_sign_in_no(a, false, &no(true));
        s.note_sign_in_no(a, true, &no(true));
    };
    both(&mut s);
    both(&mut s);
    // The owner asks: one try each, and the next wait goes on from there.
    s.allow_sign_in(a);
    assert!(!s.sign_in_waits(a, false) && !s.sign_in_waits(a, true) && s.sign_in_trouble(a, false).is_some());
    s.note_sign_in_no(a, false, &no(true));
    at(&mut s, NOW + 19 * MINUTE);
    assert!(s.sign_in_waits(a, false));
    // Another password: the outgoing server is shown the same one, unless it has its own.
    s.password_typed(a, false);
    assert!(s.sign_in_trouble(a, false).is_none() && s.sign_in_trouble(a, true).is_none());
    both(&mut s);
    s.run("account.edit", &json!({"id": a, "outgoingOwnSignIn": true, "outgoingUsername": "relay"})).unwrap();
    s.note_sign_in_no(a, true, &no(true));
    s.password_typed(a, false);
    assert!(s.sign_in_trouble(a, false).is_none() && s.sign_in_trouble(a, true).is_some());
    s.password_typed(a, true);
    assert!(s.sign_in_trouble(a, true).is_none());
    // Another server, or another name on it.
    for edit in [json!({"id": a, "username": "ada"}), json!({"id": a, "incoming": {"host": "imap2.mail.example", "port": 993}})] {
        s.note_sign_in_no(a, false, &no(true));
        s.run("account.edit", &edit).unwrap();
        assert!(s.sign_in_trouble(a, false).is_none() && !s.sign_in_waits(a, false), "{edit}");
    }
    // An undo of something else brings none back, and ends none.
    s.note_sign_in_no(a, false, &no(true));
    s.run("folder.new", &json!({"name": "Plans"})).unwrap();
    s.end_sign_in_wait(a, false);
    s.undo();
    assert!(s.sign_in_trouble(a, false).is_none());
    s.redo();
    s.note_sign_in_no(a, false, &no(true));
    s.undo();
    assert!(s.sign_in_waits(a, false));
}

/// What a run's answer says of its sign-ins, whatever else went wrong in it.
#[test]
fn a_run_that_was_let_in_ends_the_wait_even_when_a_folder_failed() {
    let (mut s, a) = rig();
    let apply = |s: &mut Session, r: SyncResult| {
        apply_sync_part(s, &mut SyncTotals::default(), SyncResult { account: a, ..r }).unwrap();
    };
    let said = no(true).said;
    let refused = SyncResult { errors: vec![said.clone()], auth_refused: Some(false), sign_in_unclear: Some(no(true)), ..Default::default() };
    for _ in 0..3 {
        apply(&mut s, refused.clone());
    }
    assert_eq!(s.sign_in_trouble(a, false).map(|w| (w.tries, w.said.clone())), Some((3, said)));
    // Trouble with the network says nothing of it.
    apply(&mut s, SyncResult { errors: vec!["no network".into()], ..Default::default() });
    assert!(s.sign_in_waits(a, false));
    apply(&mut s, SyncResult { errors: vec!["Couldn't open \"Archive\"".into()], signed_in: true, partial: true, ..Default::default() });
    assert!(s.sign_in_trouble(a, false).is_none());
    apply(&mut s, refused);
    assert_eq!(s.sign_in_trouble(a, false).unwrap().tries, 1, "counted from the start");
    // A no for good: the password is asked for anyway.
    apply(&mut s, SyncResult { errors: vec!["wrong".into()], auth_refused: Some(true), ..Default::default() });
    assert!(s.sign_in_trouble(a, false).is_none());
}

#[test]
fn the_owner_is_asked_when_the_password_may_be_the_reason() {
    let (mut s, a) = rig();
    s.note_sign_in_no(a, false, &no(false));
    assert!(s.password_question(a).is_none(), "the server named another reason");
    s.note_sign_in_no(a, false, &no(true));
    assert!(s.password_question(a).is_some_and(|(outgoing, w)| !outgoing && !w.asked));
    s.password_asked(a);
    s.note_sign_in_no(a, false, &no(true));
    assert!(s.password_question(a).unwrap().1.asked, "once, however many times the server says it");
    s.end_sign_in_wait(a, false);
    s.note_sign_in_no(a, false, &no(true));
    assert!(!s.password_question(a).unwrap().1.asked);
    s.end_sign_in_wait(a, false);
    // The outgoing server's: while something waits for it.
    s.note_sign_in_no(a, true, &no(true));
    assert!(s.password_question(a).is_none() && s.outbox_held_by_sign_in(a).is_none());
    let folder = s.mailbox.folder_of_kind(a, FolderKind::Outbox).unwrap();
    s.mailbox.add_message(Message { account: a, folder, to: vec![Address::new("", "bob@example.org")], ..Default::default() }).unwrap();
    assert!(s.password_question(a).is_some_and(|(outgoing, _)| outgoing) && s.outbox_held_by_sign_in(a).is_some());
    // The incoming server took the same password: typing it again changes nothing, and why the mail
    // waits is still there to say.
    let run = SyncResult { account: a, signed_in: true, smtp_sign_in_unclear: Some(no(true)), errors: vec![no(true).said], ..Default::default() };
    apply_sync_part(&mut s, &mut SyncTotals::default(), run).unwrap();
    assert!(s.password_question(a).is_none() && s.outbox_held_by_sign_in(a).is_some());
}
