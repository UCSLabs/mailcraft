// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! IMAP accounts sent and received side by side (#1119): which go together, what stays each run's
//! own, and what a server that takes only so many connections comes to. The host is a fake that
//! keeps each run it is handed; every address and password is invented.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use mailcraft_engine::Session;
use mailcraft_engine::sync_driver::{PUSH_LOOK_MS, PUSH_RETRY_MS, Waiting};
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
        answered_no: true,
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

/// A run that only goes up counts once the first is over too: its account doesn't switch to
/// Microsoft Graph under it.
#[test]
fn no_account_switches_to_graph_under_a_run_that_only_goes_up() {
    let (mut a, host) = app();
    let (first, second) = (account(&mut a, "ada", "imap.ada.example"), account(&mut a, "bo", "imap.bo.example"));
    a.session.mailbox.account_mut(second).unwrap().oauth = Some(mailcraft_model::OAuth::default());
    a.session.mailbox_changed();
    a.tokens.insert(second, tokens("bo@example.org", "first", 3600));
    round(&mut a);
    a.ews_extra.iter_mut().for_each(|run| run.push_only = true);
    host.say(over(first));
    a.poll_sync();
    assert_eq!((a.syncing(), beside(&a)), (false, vec![second]));
    let switch = |a: &mut MailApp| a.execute("account.graphSwitch", json!({"account": second, "answer": "switchWithout"})).unwrap_err();
    assert!(switch(&mut a).contains("is under way"));
    host.say(over(second));
    a.poll_sync();
    assert!(beside(&a).is_empty());
    let why = switch(&mut a);
    assert!(why.contains("save the mailbox to a file first"), "{why}");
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

/// Stop leaves the sign-in itself, which is good for the next run, but nothing starts after it.
#[test]
fn stop_keeps_a_sign_in_under_way_and_starts_nothing_after_it() {
    let (mut a, host) = app();
    let first = account(&mut a, "ada", "imap.ada.example");
    let second = oauth(&mut a, "bo", "imap.bo.example", 60);
    let third = account(&mut a, "cy", "imap.cy.example");
    round(&mut a);
    assert_eq!(host.accounts(), [first, third]);
    let (_, answer) = host.sign_ins.lock().unwrap().pop().unwrap();
    answer.send(Err("the provider said no".into())).unwrap();
    frames(&mut a);
    host.say(over(first));
    frames(&mut a);
    let (request, answer) = host.sign_ins.lock().unwrap().pop().expect("its own turn, the third still being read");
    assert_eq!(request.account, second);
    a.execute("ui.cancelSync", json!({})).unwrap();
    host.say(SyncResult { stopped: true, ..over(third) });
    answer.send(Ok(tokens("bo@example.org", "second", 3_600))).unwrap();
    frames(&mut a);
    assert_eq!(host.accounts(), [first, third], "nothing starts after Stop");
    assert!(!a.syncing() && !a.signing_in());
    // The next one the owner asks for goes with what the sign-in brought.
    a.execute("ui.sync", json!({"account": second})).unwrap();
    assert_eq!(host.accounts(), [first, third, second]);
    assert_eq!(&*host.asked.lock().unwrap()[2].access_token, "second");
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

/// The password box can open while other accounts are still being read: the password is kept, and
/// the account goes with it, at once or in its turn.
#[test]
fn a_password_typed_while_others_are_read_is_kept_and_the_account_goes_with_it() {
    let (mut a, host) = app();
    let ids: Vec<Id> = ["ada", "bo", "cy"].iter().map(|name| account(&mut a, name, &format!("imap.{name}.example"))).collect();
    a.passwords.remove(&ids[1]);
    round(&mut a);
    host.say(over(ids[0]));
    frames(&mut a);
    assert!(a.dialog.is_some() && beside(&a) == [ids[2]], "asked in its turn, the third still being read");
    a.dialog = None;
    a.execute("ui.sync", json!({"account": ids[1], "password": "typed"})).unwrap();
    frames(&mut a);
    assert_eq!(host.accounts(), [ids[0], ids[2], ids[1]]);
    assert_eq!(&*host.asked.lock().unwrap()[2].password, "typed");
}

#[test]
fn an_account_whose_password_was_typed_waits_in_line_for_a_run_in_the_first_place() {
    let (mut a, host) = app();
    let first = account(&mut a, "ada", "imap.ada.example");
    round(&mut a);
    let second = account(&mut a, "bo", "imap.bo.example");
    a.passwords.remove(&second);
    // (A Send/Receive alone is told that one is running, as before.)
    assert!(a.execute("ui.sync", json!({"account": second})).is_err());
    // In line already, as an account of a round that started by itself.
    a.session.driver.round.queue.push_back((second, true));
    a.execute("ui.sync", json!({"account": second, "password": "typed"})).unwrap();
    assert_eq!(a.session.driver.round.queue, [(second, false)], "the owner's now, and the account alone is in the line");
    frames(&mut a);
    assert_eq!(host.accounts(), [first, second]);
    assert_eq!(&*host.asked.lock().unwrap()[1].password, "typed");
}

/// What waits in line is the account, not what was typed for it: one removed meanwhile never goes,
/// and one whose server was changed is asked for its password again.
#[test]
fn an_account_changed_or_removed_while_it_waits_is_not_started_with_what_it_had() {
    for removed in [false, true] {
        let (mut a, host) = app();
        let first = account(&mut a, "ada", "imap.example.org");
        let second = account(&mut a, "bo", "imap.example.org");
        a.session.mailbox.account_mut(second).unwrap().username = "ada@example.org".into();
        a.execute("ui.sync", json!({"account": first})).unwrap();
        a.execute("ui.sync", json!({"account": second, "password": "typed"})).unwrap();
        assert!(a.session.driver.round.is_queued(second), "removed: {removed}");
        if removed {
            a.execute("account.remove", json!({"id": second})).unwrap();
        } else {
            a.execute("account.edit", json!({"id": second, "incoming": {"host": "imap.elsewhere.example"}})).unwrap();
        }
        host.say(over(first));
        frames(&mut a);
        assert_eq!(host.accounts(), [first], "removed: {removed}");
        assert_eq!(a.dialog.is_some(), !removed, "asked for the new server's");
    }
}

#[test]
fn stop_stops_an_account_that_waits_after_its_password_was_typed() {
    let (mut a, host) = app();
    let first = account(&mut a, "ada", "imap.example.org");
    round(&mut a);
    let second = account(&mut a, "bo", "imap.example.org");
    a.session.mailbox.account_mut(second).unwrap().username = "ada@example.org".into();
    a.execute("ui.sync", json!({"account": second, "password": "typed"})).unwrap();
    a.execute("ui.cancelSync", json!({})).unwrap();
    host.say(SyncResult { stopped: true, ..over(first) });
    frames(&mut a);
    assert_eq!(host.accounts(), [first]);
    assert!(!a.syncing());
}

type GraphJobs = Arc<Mutex<Vec<(Id, mpsc::Sender<crate::GraphResult>)>>>;

/// A Microsoft account kept in step through Graph, a mailbox shared with it, and what their host
/// was asked for.
fn microsoft(a: &mut MailApp) -> (Id, Id, GraphJobs) {
    let owner = a.execute("account.add", json!({"email": "noor@example.org", "kind": "microsoft"})).unwrap()["id"].as_u64().unwrap();
    a.tokens.insert(owner, tokens("noor@example.org", "own", 3_600));
    let shared = a.execute("account.addSharedMailbox", json!({"account": owner, "address": "support@example.org"})).unwrap()["id"].as_u64().unwrap();
    let jobs = GraphJobs::default();
    let kept = jobs.clone();
    a.services.graph = Some(Box::new(move |request: crate::GraphRequest| {
        let (tx, rx) = mpsc::channel();
        kept.lock().unwrap().push((request.account.id, tx));
        rx
    }));
    (owner, shared, jobs)
}

fn asked_for(jobs: &GraphJobs) -> Vec<Id> {
    jobs.lock().unwrap().iter().map(|(account, _)| *account).collect()
}

/// The owner signed in with Microsoft for the calendar and contacts.
fn connects(a: &mut MailApp, host: &Host, owner: Id) {
    let oauth = a.session.mailbox.account(owner).unwrap().oauth.clone().unwrap_or_default();
    a.begin_sign_in(owner, oauth, "noor@example.org", String::new(), false, true).unwrap();
    let (_, answer) = host.sign_ins.lock().unwrap().pop().unwrap();
    answer.send(Ok(tokens("noor@example.org", "connected", 3_600))).unwrap();
    a.poll_sign_in();
}

/// What the owner allowed, or added, starts a run that nobody would ask for again: it goes in the
/// first place while others are still read beside it, and is not turned away as one too many.
#[test]
fn what_the_owner_allowed_or_added_goes_while_others_are_read() {
    type Act = fn(&mut MailApp, &Host, Id, Id);
    let acts: [(&str, bool, Act); 4] = [
        ("a shared mailbox added", true, |a, _, _, shared| a.begin_shared_check(shared).unwrap()),
        ("shared mailboxes allowed", true, |a, _, owner, shared| assert_eq!(a.shared_sync_allowed(owner, Some(shared)), None)),
        ("sending allowed", false, |a, _, owner, _| {
            a.smtp_send_waits.insert(owner);
            assert_eq!(a.smtp_send_answered(owner, true), None);
        }),
        ("calendar connected", false, |a, host, owner, _| connects(a, host, owner)),
    ];
    for (what, of_shared, act) in acts {
        for first_free in [true, false] {
            let (mut a, host) = app();
            let (first, second) = (account(&mut a, "ada", "imap.ada.example"), account(&mut a, "bo", "imap.bo.example"));
            round(&mut a);
            let (owner, shared, jobs) = microsoft(&mut a);
            if first_free {
                host.say(over(first));
                a.poll_sync();
            }
            assert_eq!((beside(&a), a.sync_rx.is_none()), (vec![second], first_free));
            act(&mut a, &host, owner, shared);
            if !first_free {
                assert!(asked_for(&jobs).is_empty(), "{what}");
                host.say(over(first));
                frames(&mut a);
                a.shared_check_tick();
            }
            let expected = if of_shared { shared } else { owner };
            assert_eq!(asked_for(&jobs), [expected], "{what}, the first place free: {first_free}");
            assert!(a.session.mailbox.account(shared).is_some(), "{what}");
            // (Turned down now, its run sends nobody to Microsoft's page again.)
            assert_eq!(a.graph_after_sign_in == Some(owner), what == "calendar connected", "{what}");
            // (So does the first, called off for a mailbox being added.)
            assert!(beside(&a).contains(&second), "{what}: the other goes on");
        }
    }
}

/// Nor does what the owner allows on the page start one when Stop was pressed meanwhile: neither the
/// shared mailbox that was to be read nor the mail that waited to go. What was allowed is kept, and
/// the mail is left as a stopped run leaves it: not for the next look, but for a later run.
#[test]
fn a_permission_given_after_stop_starts_nothing() {
    for stop in [false, true] {
        let (mut a, host) = app();
        let (first, second) = (account(&mut a, "ada", "imap.ada.example"), account(&mut a, "bo", "imap.bo.example"));
        round(&mut a);
        let (owner, shared, jobs) = microsoft(&mut a);
        host.say(over(first));
        a.poll_sync();
        a.smtp_send_waits.insert(owner);
        a.execute("mail.new", json!({"account": shared, "to": "zoe@example.org", "subject": "Re: Plan"})).unwrap();
        a.execute("compose.send", json!({})).unwrap();
        a.session.driver.sending.waits.insert(shared);
        a.begin_shared_sign_in(shared).unwrap();
        let (_, answer) = host.sign_ins.lock().unwrap().pop().unwrap();
        if stop {
            a.execute("ui.cancelSync", json!({})).unwrap();
            host.say(SyncResult { stopped: true, ..over(second) });
        }
        answer.send(Ok(tokens("noor@example.org", "allowed", 3_600))).unwrap();
        a.poll_sign_in();
        assert_eq!(asked_for(&jobs).is_empty(), stop, "{:?}", asked_for(&jobs));
        assert!(!a.signing_in() && a.shared_page_given.contains(&owner) && !a.smtp_send_waiting(owner));
        let waits = [Waiting { account: shared, count: a.waiting_looked(shared) }];
        assert!(!a.session.shared_send_waits(shared) && waits[0].count == 1);
        let due = |after: f64| a.session.driver.round.pushes_due(&waits, crate::now_ms() + after);
        assert_eq!(due(PUSH_LOOK_MS).is_empty(), stop, "the next look");
        assert_eq!(due(PUSH_RETRY_MS + 1_000.0), [shared], "a later one");
    }
}

/// A run beside the others waits for its marks to be written: the mailbox being added waits for that
/// moment too, and is not taken off again.
#[test]
fn a_shared_mailbox_added_while_marks_are_written_waits_for_them() {
    let (mut a, host) = app();
    let (first, second) = (account(&mut a, "ada", "imap.ada.example"), account(&mut a, "bo", "imap.bo.example"));
    let (_, shared, jobs) = microsoft(&mut a);
    a.services.saver = Some(Box::new(Saver::default()));
    a.session.path = Some(std::path::PathBuf::from("kept.mailcraft"));
    a.autosave = true;
    a.execute("mail.new", json!({"account": second, "to": "zoe@example.org", "subject": "Re: Plan"})).unwrap();
    a.execute("compose.send", json!({})).unwrap();
    a.execute("ui.sync", json!({"account": first})).unwrap();
    a.session.driver.round.queue.push_back((second, false));
    a.auto_sync();
    host.say(over(first));
    a.poll_sync();
    assert!(a.send_gate.is_some() && a.sync_rx.is_none());
    a.begin_shared_check(shared).unwrap();
    assert!(a.session.mailbox.account(shared).is_some() && asked_for(&jobs).is_empty());
    let failed = a.collect_saves();
    a.send_gate_tick(failed.as_deref());
    a.shared_check_tick();
    assert_eq!(asked_for(&jobs), [shared]);
}

/// Send pressed in a JMAP account whose password isn't at hand: it is asked for while others are
/// read too, for it is asked once.
#[test]
fn a_jmap_accounts_password_is_asked_for_while_others_are_read() {
    let (mut a, host) = app();
    let first = account(&mut a, "ada", "imap.ada.example");
    account(&mut a, "bo", "imap.bo.example");
    round(&mut a);
    host.say(over(first));
    a.poll_sync();
    a.services.jmap = Some(Box::new(|_| mpsc::channel().1));
    let jmap = json!({"email": "di@example.org", "kind": "jmap", "jmap": {"session": "https://jmap.example.org/jmap/session"}});
    let jmap = a.execute("account.add", jmap).unwrap()["id"].as_u64().unwrap();
    a.execute("mail.new", json!({"account": jmap, "to": "zoe@example.org", "subject": "Re: Plan"})).unwrap();
    a.execute("compose.send", json!({})).unwrap();
    a.jmap_send_asks.insert(jmap);
    assert!(a.ask_for_jmap_send());
    assert!(a.dialog.is_some());
}

/// The run couldn't reach its server: no answer of the server's.
fn out_of_reach(host: &Host, account: Id) {
    host.say(piece(account, SyncStage::Connecting));
    let errors = vec!["Couldn't check for new mail: can't find imap.example.org".to_string()];
    host.say(SyncResult { account, errors, auth_refused: Some(false), ..Default::default() });
}

/// A laptop that wakes without its network: nobody's server said that it takes one account at a
/// time, so they go side by side again once it is back.
#[test]
fn a_network_that_is_away_doesnt_make_a_servers_accounts_go_one_after_another() {
    let (mut a, host) = app();
    let ids: Vec<Id> = ["ada", "bo", "cy"].iter().map(|name| account(&mut a, name, "imap.example.org")).collect();
    round(&mut a);
    assert_eq!(host.accounts(), ids);
    let mut answered = 0;
    while answered < host.accounts().len() {
        out_of_reach(&host, host.accounts()[answered]);
        answered += 1;
        frames(&mut a);
        assert!(answered <= 2 * ids.len(), "each is tried once more, alone, and no more: {:?}", host.accounts());
    }
    assert!(!a.syncing() && a.session.driver.round.queue.is_empty());
    for id in &ids {
        assert_eq!(a.account_problem_lines(*id).len(), 1, "told of each, once");
    }
    let before = host.accounts().len();
    round(&mut a);
    assert_eq!(host.accounts()[before..], ids, "together again");
}

/// An account put back in line waits its turn, and Send/Receive Progress says so: Skip leaves it
/// out, and Stop stops it.
#[test]
fn an_account_put_back_in_line_can_be_skipped_and_stopped() {
    use mailcraft_engine::cmd::sync_progress::RunState;
    for skip in [false, true] {
        let (mut a, host) = app();
        let (first, second) = (account(&mut a, "ada", "imap.example.org"), account(&mut a, "bo", "imap.example.org"));
        round(&mut a);
        host.say(reading(first));
        host.say(piece(second, SyncStage::Connecting));
        host.say(SyncResult { account: second, errors: vec!["The server closed the connection".into()], ..Default::default() });
        frames(&mut a);
        let state = |a: &MailApp| a.session.sync_progress.accounts.iter().find(|r| r.account == second).map(|r| r.state);
        assert_eq!(state(&a), Some(RunState::Waiting), "skip: {skip}");
        if skip {
            a.execute("ui.skipSync", json!({"account": second})).unwrap();
            host.say(over(first));
        } else {
            a.execute("ui.cancelSync", json!({})).unwrap();
            host.say(SyncResult { stopped: true, ..over(first) });
        }
        frames(&mut a);
        assert_eq!(state(&a), Some(if skip { RunState::Skipped } else { RunState::Stopped }));
        assert_eq!(host.accounts(), [first, second], "skip: {skip}");
    }
}

/// With as many whole runs as may go, a message in yet another account waits for one of them to
/// end, and nothing is made ready for it at every look meanwhile.
#[test]
fn a_message_that_has_to_wait_for_a_run_to_end_isnt_made_ready_again_and_again() {
    let (mut a, host) = app();
    let ids: Vec<Id> = ["ada", "bo", "cy"].iter().map(|name| account(&mut a, name, &format!("imap.{name}.example"))).collect();
    round(&mut a);
    let fourth = account(&mut a, "di", "imap.di.example");
    // (Its password is where the system remembers it: a run made ready takes it from there.)
    let password = a.passwords.remove(&fourth).unwrap();
    let key = MailApp::secret_key("password", a.session.mailbox.account(fourth).unwrap());
    a.ui.remember_sign_in = true;
    a.secret_cache.insert(key, password);
    a.execute("mail.new", json!({"account": fourth, "to": "zoe@example.org", "subject": "Re: Plan"})).unwrap();
    a.execute("compose.send", json!({})).unwrap();
    for _ in 0..3 {
        a.ews_push_checked = 0.0;
        a.auto_sync();
        assert!(!a.passwords.contains_key(&fourth), "nothing is made ready");
    }
    host.say(over(ids[1]));
    a.poll_sync();
    a.ews_push_checked = 0.0;
    a.auto_sync();
    assert_eq!(host.accounts(), [ids[0], ids[1], ids[2], fourth]);
    assert_eq!(host.asked.lock().unwrap()[3].outbox.len(), 1);
}
