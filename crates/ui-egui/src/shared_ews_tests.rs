// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A shared mailbox opened through an Exchange server account, in the window (#482): it signs in with
//! the owner's password and server, names its own address in the run, and is kept or removed
//! again by what its first read brings. Hosts are fakes; every address is invented.

use std::sync::{Arc, Mutex, mpsc};

use egui_kittest::kittest::Queryable;
use mailcraft_engine::Session;
use mailcraft_model::sync::{EwsFolderDeltas, EwsMailRequest, EwsMailResult, GraphFolder};
use mailcraft_model::{FolderKind, Id};
use serde_json::json;

use crate::dialogs::Dialog;
use crate::{MailApp, Services};

const NOW: i64 = 1_791_993_600;
const TYPED: &str = "invented-password";
const OWNER: &str = "ada@example.org";
const SHARED: &str = "support@example.org";
const EWS: &str = "https://exchange.example.org/EWS/Exchange.asmx";

type Sender = Arc<Mutex<Option<mpsc::Sender<EwsMailResult>>>>;
/// The requests and secrets the host was asked to run.
type Jobs = Arc<Mutex<Vec<(EwsMailRequest, String)>>>;

/// A window with an Exchange server account, a shared mailbox opened through it, and a host that
/// records each job and hands over the pieces of the run under way when the test says.
fn window() -> (MailApp, Id, Id, Jobs, Sender) {
    let mut a = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
    a.autosave = false;
    let (jobs, feed): (Jobs, Sender) = Default::default();
    let (seen, pipe) = (jobs.clone(), feed.clone());
    a.services.ews = Some(Box::new(move |job| {
        seen.lock().unwrap().push((job.request.clone(), job.secret.to_string()));
        let (tx, rx) = mpsc::channel();
        *pipe.lock().unwrap() = Some(tx);
        rx
    }));
    let owner = a.execute("account.add", json!({"email": OWNER, "kind": "exchange", "ews": {"url": EWS, "username": "CORP\\ada"}})).unwrap()["id"]
        .as_u64()
        .unwrap();
    let shared = a.execute("account.addSharedMailbox", json!({"account": owner, "address": SHARED})).unwrap()["id"].as_u64().unwrap();
    (a, owner, shared, jobs, feed)
}

fn send(a: &mut MailApp, feed: &Sender, piece: EwsMailResult) {
    feed.lock().unwrap().as_ref().unwrap().send(piece).unwrap();
    a.poll_sync();
}

fn piece(account: Id) -> EwsMailResult {
    EwsMailResult { account, email: SHARED.into(), url: EWS.into(), partial: true, ..Default::default() }
}

fn listed(inbox: &str) -> EwsFolderDeltas {
    EwsFolderDeltas {
        changed: vec![GraphFolder { id: inbox.into(), name: "Inbox".into(), kind: FolderKind::Inbox, ..Default::default() }],
        afresh: true,
        ..Default::default()
    }
}

#[test]
fn a_shared_mailbox_is_read_with_the_owners_password_and_server_and_names_itself_in_the_run() {
    let (mut a, owner, shared, jobs, _) = window();
    a.execute("ui.sync", json!({"account": owner, "password": TYPED})).unwrap();
    // (The owner's run is over, or called off: the shared mailbox is the one asked for.)
    a.services.sync_cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    a.sync_rx = None;
    a.sync_run = None;
    jobs.lock().unwrap().clear();
    let started = a.execute("ui.sync", json!({"account": shared})).unwrap();
    assert_eq!(started["started"], true, "{started}");
    assert!(a.dialog.is_none(), "no password is asked for: the owner's is at hand");
    let jobs = jobs.lock().unwrap();
    let (request, secret) = jobs.last().expect("a run was handed to the host");
    assert_eq!(secret, TYPED);
    assert_eq!((request.account, request.email.as_str(), request.mailbox.as_str()), (shared, SHARED, SHARED));
    assert_eq!((request.url.as_str(), request.username.as_str()), (EWS, "CORP\\ada"), "the owner's server, signed in as the owner");
}

#[test]
fn the_password_asked_for_is_the_owners_and_what_is_typed_is_kept_for_the_owner() {
    let (mut a, owner, shared, jobs, _) = window();
    let pending = a.execute("ui.sync", json!({"account": shared})).unwrap();
    assert_eq!(pending["pending"], "password");
    assert!(
        matches!(a.dialog, Some(Dialog::Password { account, .. }) if account == owner),
        "the owner's password is asked for, not the shared mailbox's"
    );
    assert!(jobs.lock().unwrap().is_empty());
    // Typed with the run: it is the owner's.
    a.dialog = None;
    let started = a.execute("ui.sync", json!({"account": shared, "password": TYPED})).unwrap();
    assert_eq!(started["started"], true);
    assert_eq!(a.passwords.get(&owner).map(|s| s.as_str()), Some(TYPED));
    assert!(!a.passwords.contains_key(&shared));
}

#[test]
fn a_shared_mailbox_being_added_is_kept_once_its_inbox_is_read() {
    let (mut a, owner, shared, jobs, feed) = window();
    a.passwords.insert(owner, TYPED.into());
    a.begin_shared_check(shared).unwrap();
    assert!(a.shared_checking.contains(&shared));
    assert_eq!(jobs.lock().unwrap().last().map(|(r, _)| r.mailbox.clone()).as_deref(), Some(SHARED));
    send(&mut a, &feed, EwsMailResult { folders: Some(listed("F1")), hierarchy: "H1".into(), ..piece(shared) });
    assert!(!a.shared_checking.contains(&shared), "kept");
    assert!(a.session.mailbox.account(shared).is_some());
    assert!(a.session.mailbox.folder_by_server(shared, "F1").is_some());
}

#[test]
fn the_add_shared_mailbox_dialog_tells_an_exchange_owner_of_their_server_not_of_microsoft() {
    let (mut a, owner, shared, _, _) = window();
    a.passwords.insert(owner, TYPED.into());
    a.begin_shared_check(shared).unwrap();
    a.dialog = Some(Dialog::SharedMailbox { account: owner, address: SHARED.into(), error: String::new(), checking: Some(shared) });
    let mut h =
        egui_kittest::Harness::builder().with_accessibility_check(false).allow_missing_glyphs().with_size(egui::vec2(1280.0, 800.0)).build_ui_state(
            |ui, app: &mut MailApp| {
                let ctx = ui.ctx().clone();
                app.logic(&ctx);
                app.ui(ui);
            },
            a,
        );
    h.run_steps(2);
    let _ = h.get_by_label_contains(&format!("Opened with {OWNER}'s server and password."));
    let _ = h.get_by_label_contains("Checking the address with the server");
    assert!(h.query_by_label_contains("Microsoft asks").is_none());
    assert!(h.query_by_label_contains("Checking the address with Microsoft").is_none());
}

#[test]
fn a_shared_mailbox_the_server_will_not_open_is_removed_again_with_the_reason() {
    let (mut a, owner, shared, _, feed) = window();
    a.passwords.insert(owner, TYPED.into());
    a.dialog = Some(Dialog::SharedMailbox { account: owner, address: SHARED.into(), error: String::new(), checking: Some(shared) });
    a.begin_shared_check(shared).unwrap();
    let why = "The server won't open the shared mailbox: it isn't there, or you have no access to it";
    send(&mut a, &feed, EwsMailResult { partial: false, errors: vec![why.into()], ..piece(shared) });
    assert!(a.session.mailbox.account(shared).is_none(), "removed again");
    assert!(!a.shared_checking.contains(&shared));
    match &a.dialog {
        Some(Dialog::SharedMailbox { error, checking, .. }) => assert_eq!((error.as_str(), *checking), (why, None)),
        other => panic!("the dialog stays with the reason: {}", other.is_some()),
    }
    assert!(a.session.mailbox.account(owner).is_some(), "the owner is untouched");
}

#[test]
fn an_exchange_account_whose_server_cannot_be_used_is_not_offered_a_shared_mailbox() {
    let (mut a, owner, shared, ..) = window();
    let can = |a: &MailApp, id: Id| crate::shared_mailboxes::can_open_shared(a.session.mailbox.account(id).unwrap());
    assert!(can(&a, owner));
    assert!(!can(&a, shared), "a shared mailbox opens no other");
    a.session.mailbox.account_mut(owner).unwrap().ews.as_mut().unwrap().url = "http://exchange.example.org/EWS".into();
    assert!(!can(&a, owner));
}

#[test]
fn a_shared_mailbox_being_added_is_read_once_its_owners_password_is_typed() {
    let (mut a, owner, shared, jobs, _) = window();
    a.begin_shared_check(shared).unwrap();
    assert!(matches!(a.dialog, Some(Dialog::Password { account, .. }) if account == owner), "the owner's password is asked for");
    assert!(jobs.lock().unwrap().is_empty());
    // Typed in the Sign In dialog: the shared mailbox's run goes with it, not the owner's.
    a.dialog = None;
    let started = a.sign_in_answered(owner, Some(TYPED)).unwrap();
    assert_eq!(started["started"], true, "{started}");
    let jobs = jobs.lock().unwrap();
    let (request, secret) = jobs.last().expect("the shared mailbox's run was handed to the host");
    assert_eq!((request.account, request.mailbox.as_str(), secret.as_str()), (shared, SHARED, TYPED));
    assert_eq!(a.passwords.get(&owner).map(|s| s.as_str()), Some(TYPED));
    assert!(a.shared_checking.contains(&shared), "still being read");
    assert!(a.ews_password_then.is_none());
}

#[test]
fn a_shared_mailbox_being_added_whose_owner_gives_no_password_is_not_kept() {
    let (mut a, owner, shared, jobs, _) = window();
    a.begin_shared_check(shared).unwrap();
    a.dialog = None;
    a.sign_in_answered(owner, None).unwrap();
    assert!(a.session.mailbox.account(shared).is_none(), "removed again");
    assert!(!a.shared_checking.contains(&shared));
    assert!(jobs.lock().unwrap().is_empty());
    assert!(a.session.mailbox.account(owner).is_some(), "the owner is untouched");
}

#[test]
fn a_shared_mailbox_being_added_whose_owners_password_is_refused_forgets_the_owners() {
    let (mut a, owner, shared, _, feed) = window();
    a.passwords.insert(owner, TYPED.into());
    a.begin_shared_check(shared).unwrap();
    send(&mut a, &feed, EwsMailResult { partial: false, auth_refused: true, ..piece(shared) });
    assert!(a.session.mailbox.account(shared).is_none(), "removed again");
    // (Though the shared mailbox is gone, the password was its owner's: forgotten, and asked for again.)
    assert!(!a.passwords.contains_key(&owner), "the owner's password is forgotten");
    assert!(a.jmap_refused.contains(&owner));
}

#[test]
fn a_shared_mailbox_removed_while_its_run_goes_on_still_has_the_owners_refused_password_forgotten() {
    let (mut a, owner, shared, _, feed) = window();
    a.passwords.insert(owner, TYPED.into());
    a.dialog = Some(Dialog::SharedMailbox { account: owner, address: SHARED.into(), error: String::new(), checking: Some(shared) });
    a.begin_shared_check(shared).unwrap();
    send(&mut a, &feed, piece(shared));
    // The owner closes the dialog while the run goes on: the shared mailbox is removed again
    // (#2153 review). The run's last word is that the owner's password was turned down.
    a.drop_shared_check(shared);
    assert!(a.session.mailbox.account(shared).is_none());
    send(&mut a, &feed, EwsMailResult { partial: false, auth_refused: true, ..piece(shared) });
    assert!(a.sync_rx.is_none(), "the run is over");
    assert!(!a.passwords.contains_key(&owner), "the password it went with was the owner's: forgotten");
    assert!(a.jmap_refused.contains(&owner), "and no round tries it again by itself");
}

/// The shared mailbox's run is turned down for the owner's password; then the owner signs in again
/// and their own run goes through.
fn refused_then_signed_in_again(a: &mut MailApp, owner: Id, shared: Id, feed: &Sender) {
    a.passwords.insert(owner, TYPED.into());
    a.execute("ui.sync", json!({"account": shared})).unwrap();
    send(a, feed, EwsMailResult { partial: false, auth_refused: true, ..piece(shared) });
    assert!(a.jmap_refused.contains(&shared) && a.jmap_refused.contains(&owner));
    assert!(!a.can_sync_quietly(shared));
    a.execute("ui.sync", json!({"account": owner, "password": TYPED})).unwrap();
    send(a, feed, EwsMailResult { account: owner, email: OWNER.into(), url: EWS.into(), whole: true, ..Default::default() });
}

#[test]
fn a_shared_mailbox_held_by_its_owners_turned_down_password_is_read_again_once_the_owner_signs_in() {
    let (mut a, owner, shared, _, feed) = window();
    refused_then_signed_in_again(&mut a, owner, shared, &feed);
    assert!(a.can_sync_quietly(owner));
    assert!(a.can_sync_quietly(shared), "automatic reads take it up again");
}

#[test]
fn a_shared_mailbox_waiting_on_the_certificate_still_waits_when_the_owner_signs_in() {
    let (mut a, owner, shared, _, feed) = window();
    a.ews_certificate.insert(shared, "the server's certificate".into());
    refused_then_signed_in_again(&mut a, owner, shared, &feed);
    assert!(a.can_sync_quietly(owner));
    assert!(!a.can_sync_quietly(shared), "its certificate question is still open");
}

#[test]
fn a_shared_mailbox_whose_run_stopped_at_the_certificate_waits_for_the_owner() {
    let (mut a, owner, shared, _, _) = window();
    a.passwords.insert(owner, TYPED.into());
    assert!(a.can_sync_quietly(shared));
    // Its own run stopped at the certificate question: no round reads it by itself until that is answered.
    a.jmap_refused.insert(shared);
    assert!(!a.can_sync_quietly(shared));
    assert!(a.can_sync_quietly(owner), "the owner's own isn't held by it");
}

#[test]
fn a_certificate_question_the_shared_mailboxs_run_meets_shows_on_its_card_and_its_owners() {
    let (mut a, owner, shared, _, feed) = window();
    a.passwords.insert(owner, TYPED.into());
    a.execute("ui.sync", json!({"account": shared})).unwrap();
    send(&mut a, &feed, EwsMailResult { partial: false, untrusted: "an invented certificate".into(), ..piece(shared) });
    // Noted under the account it signs in as (#2153 review): both cards say so.
    assert!(a.ews_certificate.contains_key(&owner));
    for id in [shared, owner] {
        let card = crate::backstage::account_detail(&a, a.session.mailbox.account(id).unwrap());
        assert!(card.contains("certificate needs your say"), "{card}");
    }
}

/// The account and mailbox of the last run the host was asked for.
fn last_run(jobs: &Jobs) -> (Id, String) {
    jobs.lock().unwrap().last().map(|(request, _)| (request.account, request.mailbox.clone())).expect("a run was handed to the host")
}

/// The run that stopped at the certificate question goes on once it is answered, though the
/// question is kept under the owner (#2153 review): the shared mailbox's, or the owner's own.
#[test]
fn the_run_that_stopped_at_the_certificate_question_is_the_one_that_goes_on() {
    for shared_stopped in [true, false] {
        let (mut a, owner, shared, jobs, feed) = window();
        a.passwords.insert(owner, TYPED.into());
        let (stopped, email, mailbox) = if shared_stopped { (shared, SHARED, SHARED) } else { (owner, OWNER, "") };
        a.execute("ui.sync", json!({"account": stopped})).unwrap();
        send(
            &mut a,
            &feed,
            EwsMailResult { account: stopped, email: email.into(), partial: false, untrusted: "an invented certificate".into(), ..piece(stopped) },
        );
        assert!(a.sync_rx.is_none() && a.ews_certificate.contains_key(&owner));
        let before = jobs.lock().unwrap().len();
        a.ews_certificate_settled(owner);
        assert_eq!(jobs.lock().unwrap().len(), before + 1, "one run starts");
        assert_eq!(last_run(&jobs), (stopped, mailbox.to_owned()));
        assert!(a.ews_certificate.is_empty() && a.ews_certificate_run.is_empty(), "nothing is left of the question");
        assert!(!a.jmap_refused.contains(&shared) && !a.jmap_refused.contains(&owner));
    }
}

/// A question asked by the owner's own run after a shared mailbox's was answered is the owner's.
#[test]
fn a_later_certificate_question_of_the_owners_own_run_goes_on_with_the_owners() {
    let (mut a, owner, shared, jobs, feed) = window();
    a.passwords.insert(owner, TYPED.into());
    a.execute("ui.sync", json!({"account": shared})).unwrap();
    send(&mut a, &feed, EwsMailResult { partial: false, untrusted: "an invented certificate".into(), ..piece(shared) });
    // The owner's own run goes through (the server shows its old certificate again).
    a.execute("ui.sync", json!({"account": owner})).unwrap();
    send(&mut a, &feed, EwsMailResult { email: OWNER.into(), partial: false, whole: true, ..piece(owner) });
    assert!(a.ews_certificate.is_empty() && a.ews_certificate_run.is_empty());
    a.execute("ui.sync", json!({"account": owner})).unwrap();
    send(&mut a, &feed, EwsMailResult { email: OWNER.into(), partial: false, untrusted: "another".into(), ..piece(owner) });
    a.ews_certificate_settled(owner);
    assert_eq!(last_run(&jobs), (owner, String::new()));
}

/// Asked for the owner's password twice, once for a shared mailbox being added and once for the
/// owner's own Send/Receive, what is typed still reads the shared mailbox (#2153 review).
#[test]
fn the_owners_password_asked_for_again_still_goes_on_with_the_shared_mailbox_being_added() {
    let (mut a, owner, shared, jobs, _) = window();
    a.begin_shared_check(shared).unwrap();
    assert_eq!(a.ews_password_then, Some(shared));
    let again = a.execute("ui.sync", json!({"account": owner})).unwrap();
    assert_eq!(again["pending"], "password", "{again}");
    assert!(matches!(a.dialog, Some(Dialog::Password { account, .. }) if account == owner));
    assert!(a.shared_checking.contains(&shared) && a.ews_password_then == Some(shared), "it still waits for the password");
    a.sign_in_answered(owner, Some(TYPED)).unwrap();
    assert_eq!(last_run(&jobs), (shared, SHARED.to_owned()));
}

/// Another shared mailbox of the same owner's asking for the password meanwhile: the first isn't
/// left checking with no run to finish it (#2153 review).
#[test]
fn another_shared_mailbox_asking_for_the_password_settles_the_one_being_added() {
    let (mut a, owner, shared, jobs, _) = window();
    let other = a.execute("account.addSharedMailbox", json!({"account": owner, "address": "sales@example.org"})).unwrap()["id"].as_u64().unwrap();
    a.begin_shared_check(shared).unwrap();
    a.execute("ui.sync", json!({"account": other})).unwrap();
    assert!(a.session.mailbox.account(shared).is_none() && !a.shared_checking.contains(&shared), "not kept, not checking");
    assert_eq!(a.ews_password_then, Some(other));
    a.sign_in_answered(owner, Some(TYPED)).unwrap();
    assert_eq!(last_run(&jobs), (other, "sales@example.org".to_owned()));
}

/// Not kept, and said so, in the add dialog: what each way of ending a shared mailbox's first read
/// without its Inbox leaves (#2153 review).
fn not_kept(a: &MailApp, shared: Id, owner: Id) {
    assert!(a.session.mailbox.account(shared).is_none(), "removed again");
    assert!(!a.shared_checking.contains(&shared), "no longer checking");
    assert!(a.ews_password_then.is_none(), "nothing left to start it later");
    assert!(a.session.mailbox.account(owner).is_some(), "the owner is untouched");
}

fn checking_in_the_dialog(a: &mut MailApp, owner: Id, shared: Id) {
    a.dialog = Some(Dialog::SharedMailbox { account: owner, address: SHARED.into(), error: String::new(), checking: Some(shared) });
}

fn said_in_the_dialog(a: &MailApp) -> String {
    match &a.dialog {
        Some(Dialog::SharedMailbox { error, checking: None, .. }) => error.clone(),
        other => panic!("the add dialog stays with the reason: {}", other.is_some()),
    }
}

#[test]
fn a_shared_mailbox_being_added_whose_run_ends_without_its_last_piece_is_not_left_checking() {
    let (mut a, owner, shared, _, feed) = window();
    a.passwords.insert(owner, TYPED.into());
    checking_in_the_dialog(&mut a, owner, shared);
    a.begin_shared_check(shared).unwrap();
    // The host's thread ends with no last piece.
    feed.lock().unwrap().take();
    a.poll_sync();
    assert!(a.sync_rx.is_none(), "the run is over");
    not_kept(&a, shared, owner);
    assert!(!said_in_the_dialog(&a).is_empty());
}

#[test]
fn a_shared_mailbox_being_added_whose_last_piece_cannot_be_taken_in_is_not_left_checking() {
    let (mut a, owner, shared, _, feed) = window();
    a.passwords.insert(owner, TYPED.into());
    checking_in_the_dialog(&mut a, owner, shared);
    a.begin_shared_check(shared).unwrap();
    // A last piece that names another mailbox: refused, as for any account.
    send(&mut a, &feed, EwsMailResult { partial: false, email: OWNER.into(), ..piece(shared) });
    assert!(a.sync_rx.is_none(), "the run is over");
    not_kept(&a, shared, owner);
    assert!(!said_in_the_dialog(&a).is_empty());
}

#[test]
fn closing_the_owners_sign_in_by_close_dialog_settles_a_shared_mailbox_being_added() {
    let (mut a, owner, shared, jobs, _) = window();
    a.begin_shared_check(shared).unwrap();
    assert!(matches!(a.dialog, Some(Dialog::Password { account, .. }) if account == owner));
    assert_eq!(a.ews_password_then, Some(shared));
    a.execute("ui.closeDialog", json!({})).unwrap();
    not_kept(&a, shared, owner);
    // A password typed for the owner later goes with the owner's own run, never the one put aside.
    let started = a.sign_in_answered(owner, Some(TYPED)).unwrap();
    assert_eq!(started["started"], true, "{started}");
    let jobs = jobs.lock().unwrap();
    let (request, _) = jobs.last().expect("a run was handed to the host");
    assert_eq!((request.account, request.mailbox.as_str()), (owner, ""));
}

#[test]
fn another_dialog_in_place_of_the_owners_sign_in_settles_a_shared_mailbox_being_added() {
    let (mut a, owner, shared, _, _) = window();
    a.begin_shared_check(shared).unwrap();
    // The same question again leaves it waiting on the answer.
    let again = Dialog::open("password", &a, &json!({"account": owner}));
    a.set_dialog(again);
    assert!(a.shared_checking.contains(&shared) && a.ews_password_then == Some(shared));
    let other = Dialog::open("password", &a, &json!({"account": shared}));
    a.set_dialog(other);
    not_kept(&a, shared, owner);
}

/// The owner's sign-in question waits for a form with unsaved changes to go, and the form is kept:
/// the question never comes, so the mailbox isn't left checking for its answer.
#[test]
fn an_owners_sign_in_that_waited_for_a_form_that_is_kept_settles_a_shared_mailbox_being_added() {
    let (mut a, owner, shared, _, _) = window();
    a.begin_shared_check(shared).unwrap();
    let question = a.dialog.take().expect("the owner's sign-in is asked for");
    a.dialog = Dialog::open("contact", &a, &json!({}));
    a.dialog_next = Some(crate::dialogs::Next { dialog: question, owner: None, asked: true });
    assert!(a.shared_checking.contains(&shared) && a.ews_password_then == Some(shared));
    a.drop_next_dialog();
    not_kept(&a, shared, owner);
    assert!(a.dialog_next.is_none() && matches!(a.dialog, Some(Dialog::Form(_))), "the form stays");
}

#[test]
fn a_shared_mailbox_being_added_while_work_offline_blocks_its_run_is_not_kept_and_says_why() {
    let (mut a, owner, shared, jobs, _) = window();
    a.begin_shared_check(shared).unwrap();
    a.session.prefs.offline = true;
    let why = a.sign_in_answered(owner, Some(TYPED)).unwrap_err();
    assert_eq!(why, crate::send_receive::said());
    assert!(jobs.lock().unwrap().is_empty(), "nothing went to the server");
    not_kept(&a, shared, owner);
}
