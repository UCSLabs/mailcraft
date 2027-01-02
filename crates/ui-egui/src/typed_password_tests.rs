// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Mail comes in behind an open dialog, and a password typed beside a run waits its turn. The host is
//! a fake that keeps each run it is handed; every address is invented.

use std::sync::{Arc, Mutex, mpsc};

use mailcraft_engine::Session;
use mailcraft_model::Id;
use mailcraft_model::sync::{SyncRequest, SyncResult};
use serde_json::json;

use crate::dialogs::{AboutTab, Dialog};
use crate::typed_password::TypedPassword;
use crate::{MailApp, Services};

/// Each run the host was handed: the account, the password it went with, and where its answer goes.
type Runs = Arc<Mutex<Vec<(Id, String, mpsc::Sender<SyncResult>)>>>;

fn app() -> (MailApp, Runs) {
    let mut a = MailApp::new(Session::empty(), Services::default());
    a.autosave = false;
    a.session.prefs.sync_minutes = 5;
    a.session.driver.set_auto_sync(true);
    let runs: Runs = Default::default();
    let kept = runs.clone();
    a.services.sync = Some(Box::new(move |request: SyncRequest| {
        let (tx, rx) = mpsc::channel();
        kept.lock().unwrap().push((request.account.id, request.password.to_string(), tx));
        rx
    }));
    (a, runs)
}

fn account(a: &mut MailApp, email: &str) -> Id {
    let added = a.execute("account.add", json!({"email": email, "incoming": {"host": "imap.mail.example"}})).unwrap();
    added["id"].as_u64().unwrap()
}

fn started(runs: &Runs) -> Vec<Id> {
    runs.lock().unwrap().iter().map(|(id, ..)| *id).collect()
}

/// A few frames: a round is planned in one and starts in the next.
fn frames(a: &mut MailApp) {
    for _ in 0..4 {
        a.auto_sync();
    }
}

/// The run last handed over ends, and the window looks at what is next.
fn end_run(a: &mut MailApp, runs: &Runs) {
    let last = runs.lock().unwrap().last().map(|(id, _, tx)| (*id, tx.clone())).unwrap();
    last.1.send(SyncResult { account: last.0, ..Default::default() }).unwrap();
    a.poll_sync();
    frames(a);
}

fn typed(a: &MailApp, account: Id, password: &str) -> TypedPassword {
    let asked_for = a.session.mailbox.account(account).cloned().map(Box::new);
    TypedPassword { account, password: password.into(), outgoing: false, asked_for }
}

#[test]
fn mail_comes_in_while_a_dialog_is_open() {
    let (mut a, runs) = app();
    let (one, two) = (account(&mut a, "one@mail.example"), account(&mut a, "two@mail.example"));
    a.passwords.insert(one, "pw-one".into());
    a.passwords.insert(two, "pw-two".into());
    a.set_dialog(Some(Dialog::About(AboutTab::About)));
    frames(&mut a);
    assert_eq!(started(&runs), [one], "the round starts");
    end_run(&mut a, &runs);
    assert_eq!(started(&runs), [one, two], "and goes on to the next account");
    assert!(matches!(a.dialog, Some(Dialog::About(_))), "the dialog stays as it was");
}

#[test]
fn an_account_that_would_ask_waits_for_the_open_dialog() {
    let (mut a, runs) = app();
    let (known, unknown) = (account(&mut a, "one@mail.example"), account(&mut a, "two@mail.example"));
    a.passwords.insert(known, "pw".into());
    a.session.driver.round.begin_round(&[known, unknown], false);
    frames(&mut a);
    crate::secret_read_tests::settle(&mut a);
    assert_eq!(started(&runs), [known]);
    a.set_dialog(Some(Dialog::About(AboutTab::About)));
    end_run(&mut a, &runs);
    frames(&mut a);
    assert!(matches!(a.dialog, Some(Dialog::About(_))), "no box over the open one");
    a.set_dialog(None);
    frames(&mut a);
    crate::secret_read_tests::settle(&mut a);
    assert!(matches!(a.dialog, Some(Dialog::Password { account, .. }) if account == unknown), "asked once it is closed");
}

#[test]
fn a_password_typed_beside_a_run_goes_with_the_next_one() {
    let (mut a, runs) = app();
    let (one, two) = (account(&mut a, "one@mail.example"), account(&mut a, "two@mail.example"));
    a.passwords.insert(one, "pw-one".into());
    frames(&mut a);
    assert_eq!(started(&runs), [one]);
    let answer = typed(&a, two, "pw-typed");
    assert_eq!(a.password_answered(answer).unwrap()["pending"], "sync");
    assert_eq!(started(&runs), [one], "one run at a time");
    end_run(&mut a, &runs);
    crate::secret_read_tests::settle(&mut a);
    let runs = runs.lock().unwrap();
    assert_eq!(runs.last().map(|(id, password, _)| (*id, password.as_str())), Some((two, "pw-typed")));
}

#[test]
fn a_password_that_waited_goes_to_no_other_server() {
    let (mut a, runs) = app();
    let (one, two) = (account(&mut a, "one@mail.example"), account(&mut a, "two@mail.example"));
    a.passwords.insert(one, "pw-one".into());
    frames(&mut a);
    let answer = typed(&a, two, "pw-typed");
    a.password_answered(answer).unwrap();
    a.execute("account.edit", json!({"id": two, "incoming": {"host": "imap.other.example"}})).unwrap();
    end_run(&mut a, &runs);
    crate::secret_read_tests::settle(&mut a);
    assert!(a.typed_passwords.is_empty() && !a.passwords.contains_key(&two), "let go of");
    assert!(runs.lock().unwrap().iter().all(|(_, password, _)| password != "pw-typed"));
}
