// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! IMAP accounts sent and received side by side (#1119): which go together, what stays each run's
//! own, and what a server that takes only so many connections comes to. The host is a fake that
//! keeps each run it is handed; every address and password is invented.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use mailcraft_engine::Session;
use mailcraft_model::sync::{FolderDelta, SignInNo, SyncRequest, SyncResult, SyncStage, SyncStep};
use mailcraft_model::{FolderKind, Id, Mailbox};
use serde_json::json;

use crate::{MailApp, Services, SignInRequest, Tokens};

type SignIns = Arc<Mutex<Vec<(SignInRequest, mpsc::Sender<Result<Tokens, String>>)>>>;

/// What the host was handed.
#[derive(Clone, Default)]
struct Host {
    asked: Arc<Mutex<Vec<SyncRequest>>>,
    /// Each account's last run: where it answers, and its stop.
    runs: Arc<Mutex<HashMap<Id, (mpsc::Sender<SyncResult>, Arc<AtomicBool>)>>>,
    sign_ins: SignIns,
}

impl Host {
    fn accounts(&self) -> Vec<Id> {
        self.asked.lock().unwrap().iter().map(|request| request.account.id).collect()
    }

    fn say(&self, piece: SyncResult) {
        self.runs.lock().unwrap()[&piece.account].0.send(piece).unwrap();
    }

    fn stopped(&self, account: Id) -> bool {
        self.runs.lock().unwrap()[&account].1.load(Ordering::Relaxed)
    }
}

fn app() -> (MailApp, Host) {
    let mut a = MailApp::new(Session::empty(), Services::default());
    a.autosave = false;
    a.session.prefs.sync_minutes = 0;
    a.session.driver.set_auto_sync(true);
    let host = Host::default();
    let (seen, stop) = (host.clone(), a.services.sync_cancel.clone());
    a.services.sync = Some(Box::new(move |request| {
        let (tx, rx) = mpsc::channel();
        seen.runs.lock().unwrap().insert(request.account.id, (tx, stop.begin()));
        seen.asked.lock().unwrap().push(request);
        rx
    }));
    let signs = host.sign_ins.clone();
    a.services.sign_in = Some(Box::new(move |request| {
        let (tx, rx) = mpsc::channel();
        signs.lock().unwrap().push((request, tx));
        rx
    }));
    (a, host)
}

/// An account at `host` whose password is in memory.
fn account(a: &mut MailApp, name: &str, host: &str) -> Id {
    let email = format!("{name}@example.org");
    let id = a.execute("account.add", json!({"email": email, "incoming": {"host": host}, "outgoing": {"host": "smtp.example.org"}})).unwrap()["id"]
        .as_u64()
        .unwrap();
    a.passwords.insert(id, format!("password-of-{name}").into());
    id
}

/// An account signed in to on a page, with a token good for `seconds` more.
fn oauth(a: &mut MailApp, name: &str, host: &str, seconds: i64) -> Id {
    let email = format!("{name}@example.org");
    let id = a
        .execute(
            "account.add",
            json!({"email": email, "auth": "oauth2", "provider": "google", "incoming": {"host": host}, "outgoing": {"host": "smtp.example.org"}}),
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    a.tokens.insert(id, tokens(&email, "first", seconds));
    id
}

fn tokens(email: &str, access: &str, seconds: i64) -> Tokens {
    Tokens {
        email: email.into(),
        access: access.to_string().into(),
        refresh: "renews".to_string().into(),
        expires_at: mailcraft_time::now() + seconds,
        ..Default::default()
    }
}

fn piece(account: Id, stage: SyncStage) -> SyncResult {
    SyncResult { account, partial: true, step: Some(SyncStep::new(stage, "", 0, 0)), ..Default::default() }
}

/// A run's last piece, the server having let it in.
fn over(account: Id) -> SyncResult {
    SyncResult { account, signed_in: true, ..Default::default() }
}

/// The run brings mail down: its server has been told what there was to tell.
fn reading(account: Id) -> SyncResult {
    let inbox = FolderDelta { remote: "INBOX".into(), kind: FolderKind::Inbox, uid_validity: 7, uid_seen: 1, complete: true, ..Default::default() };
    SyncResult { signed_in: true, folders: vec![inbox], ..piece(account, SyncStage::Checking) }
}

/// Send/Receive of every account, and the frames after it.
fn round(a: &mut MailApp) {
    assert_eq!(a.execute("ui.sync", json!({})).unwrap()["started"], true);
    frames(a);
}

fn frames(a: &mut MailApp) {
    for _ in 0..4 {
        a.poll_sync();
        a.poll_sign_in();
        a.auto_sync();
    }
}

fn beside(a: &MailApp) -> Vec<Id> {
    a.ews_extra.iter().map(|run| run.account).collect()
}

#[test]
fn a_large_account_holds_up_none_of_the_others() {
    let (mut a, host) = app();
    let ids: Vec<Id> = ["ada", "bo", "cy", "di"].iter().map(|name| account(&mut a, name, &format!("imap.{name}.example"))).collect();
    round(&mut a);
    assert_eq!(host.accounts(), ids[..3], "three together, in the round's order; the fourth waits");
    // The first goes on and on; the others come and go beside it.
    host.say(reading(ids[0]));
    host.say(over(ids[1]));
    frames(&mut a);
    assert_eq!(host.accounts(), ids, "the fourth goes when one of them ends");
    host.say(over(ids[2]));
    host.say(over(ids[3]));
    frames(&mut a);
    assert!(beside(&a).is_empty() && a.syncing(), "only the first is left");
    assert_eq!(host.accounts().len(), 4, "each once");
}

#[test]
fn the_first_place_is_taken_again_while_others_are_read_beside_it() {
    let (mut a, host) = app();
    let ids: Vec<Id> = ["ada", "bo", "cy", "di"].iter().map(|name| account(&mut a, name, &format!("imap.{name}.example"))).collect();
    round(&mut a);
    host.say(over(ids[0]));
    frames(&mut a);
    assert_eq!(host.accounts(), ids);
    assert_eq!(a.sync_run.map(|(account, ..)| account), Some(ids[3]));
    // An account is never in two runs, whoever asks.
    for asked in [json!({"account": ids[1]}), json!({"account": ids[1], "inTurn": true})] {
        let _ = a.execute("ui.sync", asked);
    }
    host.say(over(ids[3]));
    a.poll_sync();
    let _ = a.start_sync(&json!({"account": ids[1], "inTurn": true}));
    assert_eq!(host.accounts().len(), 4, "the second is still being read");
}

#[test]
fn no_two_runs_sign_in_to_one_server_with_one_user_name() {
    let (mut a, host) = app();
    let first = account(&mut a, "ada", "imap.example.org");
    let same =
        a.execute("account.add", json!({"email": "sales@example.org", "username": "Ada@Example.org", "incoming": {"host": "IMAP.Example.org"}}));
    let same = same.unwrap()["id"].as_u64().unwrap();
    a.passwords.insert(same, "password-of-ada".into());
    let other = account(&mut a, "cy", "imap.example.org");
    round(&mut a);
    assert_eq!(host.accounts(), [first, other], "the one with the same sign-in keeps its place, and the next goes");
    assert_eq!(a.session.driver.round.queue.front(), Some(&(same, false)));
    host.say(over(first));
    frames(&mut a);
    assert_eq!(host.accounts(), [first, other, same]);
}

/// #1556: the mark that the owner has to sign in again goes by the run that was turned down, a run
/// beside the first as well, even one that ends without its last piece.
#[test]
fn a_run_beside_that_is_turned_down_marks_its_own_account() {
    let marked = |a: &MailApp, id: Id| a.session.mailbox.account(id).unwrap().sign_in_needed;
    for died in [false, true] {
        let (mut a, host) = app();
        let (first, second) = (account(&mut a, "ada", "imap.ada.example"), account(&mut a, "bo", "imap.bo.example"));
        round(&mut a);
        host.say(SyncResult { auth_refused: Some(true), partial: died, ..over(second) });
        if died {
            host.runs.lock().unwrap().remove(&second);
        }
        a.poll_sync();
        assert!(marked(&a, second) && !marked(&a, first), "died: {died}");
        assert!(!a.passwords.contains_key(&second) && a.passwords.contains_key(&first), "died: {died}");
        assert!(beside(&a).is_empty(), "died: {died}");
        let going = |id| a.session.sync_progress.accounts.iter().any(|r| r.account == id && r.state.under_way());
        assert!(going(first) && !going(second), "died: {died}: Send/Receive Progress knows that it is over");
        // Let in with another password, the mark goes; the first run is still under way.
        a.passwords.insert(second, "another".into());
        a.session.driver.round.queue.push_back((second, false));
        frames(&mut a);
        assert_eq!(host.accounts(), [first, second, second], "died: {died}");
        host.say(reading(second));
        a.poll_sync();
        assert!(!marked(&a, second), "died: {died}");
    }
}

/// An account whose sign-in was edited while its run beside the first was under way: what the old
/// one's server says is not of the new one.
#[test]
fn a_run_beside_for_the_sign_in_from_before_an_edit_says_nothing_of_the_new_one() {
    let (mut a, host) = app();
    let (_, second) = (account(&mut a, "ada", "imap.ada.example"), account(&mut a, "bo", "imap.bo.example"));
    round(&mut a);
    a.session.mailbox.account_mut(second).unwrap().username = "another-name".into();
    host.say(SyncResult { auth_refused: Some(true), ..over(second) });
    a.poll_sync();
    assert!(!a.session.mailbox.account(second).unwrap().sign_in_needed);
    assert!(a.passwords.contains_key(&second));
}

#[test]
fn what_a_run_beside_says_of_its_password_is_its_own_accounts() {
    let (mut a, host) = app();
    let (first, second) = (account(&mut a, "ada", "imap.ada.example"), account(&mut a, "bo", "imap.bo.example"));
    round(&mut a);
    let asked: Vec<String> = host.asked.lock().unwrap().iter().map(|request| request.password.to_string()).collect();
    assert_eq!(asked, ["password-of-ada", "password-of-bo"]);
    let refused = "The server refused the user name or password".to_string();
    host.say(piece(second, SyncStage::Connecting));
    host.say(SyncResult { account: second, errors: vec![refused], auth_refused: Some(true), ..Default::default() });
    frames(&mut a);
    assert!(!a.passwords.contains_key(&second), "asked for again next time");
    assert!(a.passwords.contains_key(&first) && a.syncing(), "the first goes on with its own");
    host.say(over(first));
    frames(&mut a);
    assert!(a.passwords.contains_key(&first));
}

/// A server that takes only so many connections says no to one more, some with the very words of a
/// wrong password's no code: the account waits until the other is through, and nobody is asked.
#[test]
fn a_connection_too_many_waits_and_is_no_wrong_password() {
    let (mut a, host) = app();
    let (first, second) = (account(&mut a, "ada", "imap.example.org"), account(&mut a, "bo", "imap.example.org"));
    round(&mut a);
    host.say(piece(second, SyncStage::Connecting));
    let said = "LOGIN failed.".to_string();
    host.say(SyncResult {
        account: second,
        errors: vec![said.clone()],
        auth_refused: Some(false),
        sign_in_unclear: Some(SignInNo { said: said.clone(), ask: true }),
        ..Default::default()
    });
    frames(&mut a);
    assert!(a.passwords.contains_key(&second), "the password is kept");
    assert!(a.password_ask_again.is_none() && a.dialog.is_none(), "nobody is asked");
    assert!(a.account_problem_lines(second).is_empty(), "nothing is told of it");
    assert_eq!(a.session.driver.round.queue.iter().copied().collect::<Vec<_>>(), [(second, false)], "it waits its turn");
    assert_eq!(host.accounts(), [first, second], "not again while the first is there");

    host.say(over(first));
    frames(&mut a);
    assert_eq!(host.accounts(), [first, second, second], "alone at its server");
    // Alone, a no is a no, and is told.
    host.say(piece(second, SyncStage::Connecting));
    host.say(SyncResult {
        account: second,
        errors: vec![said.clone()],
        auth_refused: Some(false),
        sign_in_unclear: Some(SignInNo { said, ask: true }),
        ..Default::default()
    });
    frames(&mut a);
    assert!(!a.account_problem_lines(second).is_empty());
    assert_eq!(host.accounts().len(), 3);

    // And that server's accounts go one after another from now on.
    a.session.end_sign_in_wait(second, false);
    round(&mut a);
    assert_eq!(host.accounts()[3..], [first]);
}

/// The same for the run in the first place, when a run beside it holds the connection.
#[test]
fn the_first_run_waits_too_when_its_server_takes_no_more_connections() {
    let (mut a, host) = app();
    let (first, second) = (account(&mut a, "ada", "imap.example.org"), account(&mut a, "bo", "imap.example.org"));
    round(&mut a);
    host.say(piece(first, SyncStage::Connecting));
    host.say(SyncResult { account: first, errors: vec!["The server closed the connection".into()], auth_refused: Some(false), ..Default::default() });
    frames(&mut a);
    assert!(a.account_problem_lines(first).is_empty());
    assert_eq!(host.accounts(), [first, second]);
    host.say(over(second));
    frames(&mut a);
    assert_eq!(host.accounts(), [first, second, first]);
}

#[test]
fn stop_reaches_every_run_and_nothing_goes_again() {
    let (mut a, host) = app();
    let ids: Vec<Id> = ["ada", "bo", "cy", "di"].iter().map(|name| account(&mut a, name, "imap.example.org")).collect();
    round(&mut a);
    a.execute("ui.cancelSync", json!({})).unwrap();
    for id in &ids[..3] {
        assert!(host.stopped(*id), "every run is told");
    }
    // One of them was turned away at the door just then: it isn't put back in line.
    host.say(piece(ids[1], SyncStage::Connecting));
    host.say(SyncResult { account: ids[1], errors: vec!["The server closed the connection".into()], ..Default::default() });
    host.say(SyncResult { stopped: true, ..over(ids[0]) });
    host.say(SyncResult { stopped: true, ..over(ids[2]) });
    frames(&mut a);
    assert!(!a.syncing() && a.ews_extra.is_empty());
    assert_eq!(host.accounts().len(), 3);
}

/// Stopping or calling off one run leaves the others alone.
#[test]
fn what_the_owner_did_calls_off_that_accounts_run_alone() {
    let (mut a, host) = app();
    let (first, second) = (account(&mut a, "ada", "imap.ada.example"), account(&mut a, "bo", "imap.bo.example"));
    round(&mut a);
    host.say(reading(first));
    host.say(reading(second));
    a.poll_sync();
    a.execute("mail.new", json!({"account": second, "to": "zoe@example.org", "subject": "Re: Plan"})).unwrap();
    let sent = a.execute("compose.send", json!({})).unwrap()["id"].as_u64().unwrap();
    a.ews_extra_checked = 0.0;
    a.auto_sync();
    assert!(host.stopped(second) && !host.stopped(first));
    host.say(SyncResult { stopped: true, ..over(second) });
    frames(&mut a);
    let asked = host.asked.lock().unwrap();
    let again: Vec<Id> = asked.iter().filter(|request| request.account.id == second).nth(1).unwrap().outbox.iter().map(|m| m.id).collect();
    assert_eq!(again, [sent], "it goes on beside the first, the message first");
    assert_eq!(asked.len(), 3);
}

/// A message sent after its account's run began and before that run brings mail down isn't in the
/// run: it is called off too, and not left to read every folder first.
#[test]
fn what_the_owner_did_before_a_run_beside_reads_calls_it_off_too() {
    let (mut a, host) = app();
    let (first, second) = (account(&mut a, "ada", "imap.ada.example"), account(&mut a, "bo", "imap.bo.example"));
    round(&mut a);
    host.say(piece(second, SyncStage::Connecting));
    frames(&mut a);
    a.execute("mail.new", json!({"account": second, "to": "zoe@example.org", "subject": "Re: Plan"})).unwrap();
    a.execute("compose.send", json!({})).unwrap();
    a.ews_extra_checked = 0.0;
    a.auto_sync();
    assert!(!host.stopped(second), "not while it tells its server");
    host.say(reading(second));
    a.poll_sync();
    a.ews_extra_checked = 0.0;
    a.auto_sync();
    assert!(host.stopped(second) && !host.stopped(first));
}

/// Nor does it take the place of one the run sent: as many wait as when the run began, and it is
/// another that waits.
#[test]
fn a_message_sent_once_another_went_calls_the_run_off_too() {
    let (mut a, host) = app();
    let (first, second) = (account(&mut a, "ada", "imap.ada.example"), account(&mut a, "bo", "imap.bo.example"));
    let send = |a: &mut MailApp| {
        a.execute("mail.new", json!({"account": second, "to": "zoe@example.org", "subject": "Re: Plan"})).unwrap();
        a.execute("compose.send", json!({})).unwrap()["id"].as_u64().unwrap()
    };
    let went = send(&mut a);
    round(&mut a);
    assert_eq!(host.asked.lock().unwrap()[1].outbox.len(), 1);
    host.say(SyncResult { sent: vec![went], signed_in: true, ..piece(second, SyncStage::Connecting) });
    frames(&mut a);
    assert_eq!(a.waiting_to_go(second), 0);
    send(&mut a);
    host.say(reading(second));
    a.poll_sync();
    a.ews_extra_checked = 0.0;
    a.auto_sync();
    assert!(host.stopped(second) && !host.stopped(first));
}

/// An account whose user name is changed while its run is under way: that run is still at the
/// server with the old one, so another account with the old one waits for it.
#[test]
fn a_run_is_at_the_server_with_the_name_it_went_with() {
    let (mut a, host) = app();
    let first = account(&mut a, "ada", "imap.example.org");
    let same = account(&mut a, "sales", "imap.example.org");
    a.session.mailbox.account_mut(same).unwrap().username = "ada@example.org".into();
    round(&mut a);
    a.session.mailbox.account_mut(first).unwrap().username = "another-name".into();
    frames(&mut a);
    assert_eq!(host.accounts(), [first], "the old name is still in use there");
    host.say(over(first));
    frames(&mut a);
    assert_eq!(host.accounts(), [first, same]);
}

/// A run that only goes up and ends early doesn't show as going on for ever.
#[test]
fn a_run_that_only_goes_up_and_ends_early_is_over_in_the_progress_too() {
    let (mut a, host) = app();
    let (_, second) = (account(&mut a, "ada", "imap.ada.example"), account(&mut a, "bo", "imap.bo.example"));
    round(&mut a);
    a.ews_extra.iter_mut().for_each(|run| run.push_only = true);
    host.say(piece(second, SyncStage::Connecting));
    a.poll_sync();
    let under_way = |a: &MailApp| a.session.sync_progress.accounts.iter().any(|row| row.account == second && row.state.under_way());
    assert!(under_way(&a));
    host.runs.lock().unwrap().remove(&second);
    a.poll_sync();
    assert!(!under_way(&a) && a.syncing());
}

/// A message sent from an account that isn't being read goes at once, beside a long read.
#[test]
fn a_message_goes_beside_a_long_read_of_another_account() {
    let (mut a, host) = app();
    let (first, second) = (account(&mut a, "ada", "imap.ada.example"), account(&mut a, "bo", "imap.bo.example"));
    assert_eq!(a.execute("ui.sync", json!({"account": first})).unwrap()["started"], true);
    a.execute("mail.new", json!({"account": second, "to": "zoe@example.org", "subject": "Re: Plan"})).unwrap();
    a.execute("compose.send", json!({})).unwrap();
    a.ews_push_checked = 0.0;
    a.auto_sync();
    assert_eq!(host.accounts(), [first, second]);
    let asked = host.asked.lock().unwrap();
    assert_eq!((asked[1].outbox.len(), asked[1].push_only), (1, false));
}

#[test]
fn an_account_without_its_password_waits_for_its_own_turn_and_the_next_goes() {
    let (mut a, host) = app();
    let ids: Vec<Id> = ["ada", "bo", "cy"].iter().map(|name| account(&mut a, name, &format!("imap.{name}.example"))).collect();
    a.passwords.remove(&ids[1]);
    round(&mut a);
    assert_eq!(host.accounts(), [ids[0], ids[2]]);
    assert!(a.dialog.is_none(), "nothing is asked while others are read");
    assert_eq!(a.session.driver.round.queue.front(), Some(&(ids[1], false)));
}

#[test]
fn a_token_that_ran_out_is_renewed_while_others_are_read() {
    let (mut a, host) = app();
    let first = account(&mut a, "ada", "imap.ada.example");
    let second = oauth(&mut a, "bo", "imap.bo.example", 60);
    round(&mut a);
    assert_eq!(host.accounts(), [first], "not with a token about to run out");
    let (request, answer) = host.sign_ins.lock().unwrap().pop().expect("renewed");
    assert!(request.quiet && request.account == second, "no page opens for it");
    let line = a.session.sync_status.clone();
    answer.send(Ok(tokens("bo@example.org", "second", 3_600))).unwrap();
    frames(&mut a);
    assert_eq!(host.accounts(), [first, second], "beside the first, once");
    assert_eq!(&*host.asked.lock().unwrap()[1].access_token, "second");
    assert_eq!(a.session.sync_status, line, "the status line is the first run's");
    assert!(a.session.driver.round.queue.is_empty());
}

/// An account whose token has to be renewed first holds up none of those behind it.
#[test]
fn a_renewal_waits_for_those_that_can_go() {
    let (mut a, host) = app();
    let first = account(&mut a, "ada", "imap.ada.example");
    let second = oauth(&mut a, "bo", "imap.bo.example", 60);
    let third = account(&mut a, "cy", "imap.cy.example");
    assert_eq!(a.execute("ui.sync", json!({})).unwrap()["started"], true);
    a.auto_sync();
    assert_eq!(host.accounts(), [first, third]);
    frames(&mut a);
    assert_eq!(host.sign_ins.lock().unwrap().iter().map(|(request, _)| request.account).collect::<Vec<_>>(), [second]);
}

#[test]
fn a_renewal_that_fails_beside_others_is_left_to_the_accounts_own_turn() {
    let (mut a, host) = app();
    let first = account(&mut a, "ada", "imap.ada.example");
    let second = oauth(&mut a, "bo", "imap.bo.example", 60);
    round(&mut a);
    let (_, answer) = host.sign_ins.lock().unwrap().pop().unwrap();
    answer.send(Err("the provider said no".into())).unwrap();
    frames(&mut a);
    assert!(host.sign_ins.lock().unwrap().is_empty(), "not tried again and again");
    assert!(a.account_problem_lines(second).is_empty());
    assert_eq!(a.session.driver.round.queue.front(), Some(&(second, false)), "still in line");
    host.say(over(first));
    frames(&mut a);
    assert_eq!(host.sign_ins.lock().unwrap().iter().map(|(request, _)| (request.account, request.quiet)).collect::<Vec<_>>(), [(second, false)]);
}

#[test]
fn a_token_refused_beside_others_is_renewed_and_tried_once_more() {
    let (mut a, host) = app();
    let first = account(&mut a, "ada", "imap.ada.example");
    let second = oauth(&mut a, "bo", "imap.bo.example", 3_600);
    round(&mut a);
    for (access, runs) in [("second", 3), ("third", 3)] {
        host.say(piece(second, SyncStage::Connecting));
        host.say(SyncResult { account: second, errors: vec!["refused".into()], auth_refused: Some(true), ..Default::default() });
        frames(&mut a);
        if let Some((_, answer)) = host.sign_ins.lock().unwrap().pop() {
            answer.send(Ok(tokens("bo@example.org", access, 3_600))).unwrap();
        }
        frames(&mut a);
        assert_eq!(host.accounts().len(), runs, "one retry, never a second");
    }
    assert_eq!(host.accounts(), [first, second, second]);
}

/// Another mailbox takes the place of the open one: what the runs still bring is nobody's.
#[test]
fn runs_of_a_mailbox_that_is_no_longer_open_bring_nothing() {
    let (mut a, host) = app();
    let (first, second) = (account(&mut a, "ada", "imap.ada.example"), account(&mut a, "bo", "imap.bo.example"));
    round(&mut a);
    a.execute("file.new", json!({})).unwrap();
    for id in [first, second] {
        let _ = host.runs.lock().unwrap()[&id].0.send(reading(id));
    }
    frames(&mut a);
    assert!(host.stopped(second));
    assert!(a.session.mailbox.folders.iter().all(|folder| folder.account != second), "nothing of the old account's is made in the new mailbox");
}

/// The status line is the first run's, and a run whose thread ends early is let go of.
#[test]
fn a_thread_that_ends_early_beside_the_first_is_let_go_of() {
    let (mut a, host) = app();
    let (_, second) = (account(&mut a, "ada", "imap.ada.example"), account(&mut a, "bo", "imap.bo.example"));
    round(&mut a);
    let line = a.session.sync_status.clone();
    host.say(reading(second));
    a.poll_sync();
    assert_eq!(a.session.sync_status, line);
    host.runs.lock().unwrap().remove(&second);
    a.poll_sync();
    assert!(a.ews_extra.is_empty() && a.syncing());
}

/// A background saver that writes nothing and reports each state handed in once asked.
#[derive(Clone, Default)]
struct Saver(Arc<Mutex<Vec<(std::path::PathBuf, u64)>>>);

impl mailcraft_engine::io::BackgroundSave for Saver {
    fn follow(&self, _: &std::path::Path) {}
    fn submit(&self, path: &std::path::Path, _: &Mailbox, rev: u64) {
        self.0.lock().unwrap().push((path.to_path_buf(), rev));
    }
    fn reports(&self) -> Vec<mailcraft_engine::io::SaveReport> {
        let handed = std::mem::take(&mut *self.0.lock().unwrap());
        handed.into_iter().map(|(path, rev)| mailcraft_engine::io::SaveReport { path, rev, result: Ok(()) }).collect()
    }
    fn flush(&self) {}
}

/// A run that sends waits until what it sends is marked so on disk. One stopped meanwhile, the
/// first or one beside it, never goes, and the message is still to be sent.
#[test]
fn a_run_stopped_while_its_marks_are_written_stays_stopped() {
    for beside in [false, true] {
        let (mut a, host) = app();
        let (first, second) = (account(&mut a, "ada", "imap.ada.example"), account(&mut a, "bo", "imap.bo.example"));
        a.services.saver = Some(Box::new(Saver::default()));
        a.session.path = Some(std::path::PathBuf::from("kept.mailcraft"));
        a.autosave = true;
        let sends = if beside { second } else { first };
        a.execute("mail.new", json!({"account": sends, "to": "zoe@example.org", "subject": "Re: Plan"})).unwrap();
        let message = a.execute("compose.send", json!({})).unwrap()["id"].as_u64().unwrap();
        assert_eq!(a.execute("ui.sync", json!({})).unwrap()["started"], true);
        a.auto_sync();
        assert!(a.send_gate.is_some() && !host.accounts().contains(&sends), "it waits for its marks");
        a.execute("ui.cancelSync", json!({})).unwrap();
        let failed = a.collect_saves();
        a.send_gate_tick(failed.as_deref());
        a.poll_sync();
        assert!(!host.accounts().contains(&sends), "beside the first: {beside}");
        assert!(!a.ews_extra_for(sends) && a.sync_rx.is_some() == beside, "its run is over, and the other's is not");
        let outbox = a.session.mailbox.folder_of_kind(sends, FolderKind::Outbox).unwrap();
        assert_eq!(a.session.mailbox.message(message).map(|m| (m.folder, m.held.is_empty())), Some((outbox, true)));
    }
}
