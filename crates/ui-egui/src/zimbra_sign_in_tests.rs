// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A Zimbra account's sign-in in the window (part 3 review): the trusted-device token a run
//! brings is kept only for the sign-in that started it, and a fetch refused at sign-in waits for
//! the owner without costing the password or the trusted device.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, mpsc};

use mailcraft_engine::Session;
use mailcraft_engine::sync_driver::SignInFor;
use mailcraft_model::secret::Secret;
use mailcraft_model::sync::{FolderListing, GraphFetchResult, GraphFolder, ZimbraMailResult};
use mailcraft_model::{Account, AccountKind, FolderKind, Id, ZimbraServer};
use serde_json::json;

use crate::zimbra_mail::ZimbraJob;
use crate::{MailApp, SecretStore, Services};

const NOW: i64 = 1_791_993_600;

/// The system's credential store, in memory.
#[derive(Clone, Default)]
struct Store(Arc<Mutex<HashMap<String, String>>>);

impl SecretStore for Store {
    fn get(&self, key: &str) -> Option<String> {
        self.0.lock().unwrap().get(key).cloned()
    }
    fn set(&self, key: &str, secret: &str) -> Result<(), mailcraft_host::SecretError> {
        self.0.lock().unwrap().insert(key.to_string(), secret.to_string());
        Ok(())
    }
    fn delete(&self, key: &str) {
        self.0.lock().unwrap().remove(key);
    }
}

fn app(store: &Store) -> (MailApp, Id) {
    let session = Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0);
    let mut a = MailApp::new(session, Services::default());
    a.autosave = false;
    a.session.zimbra = true;
    a.ui.remember_sign_in = true;
    a.services.secrets = Some(Arc::new(store.clone()));
    let zimbra = Account {
        email: "ada@zimbra.example".into(),
        kind: AccountKind::Zimbra,
        zimbra: Some(ZimbraServer { url: "https://zimbra.example.org/".into(), ..Default::default() }),
        ..Default::default()
    };
    let id = a.session.mailbox.add_account(zimbra);
    (a, id)
}

/// The least listing that says the server took the sign-in.
fn inbox_listing() -> FolderListing {
    FolderListing {
        folders: vec![GraphFolder { id: "2".into(), name: "Inbox".into(), kind: FolderKind::Inbox, ..Default::default() }],
        complete: true,
    }
}

/// A host that signs in, says this computer is to be trusted, and answers one whole last piece.
fn run() -> impl Fn(ZimbraJob) -> mpsc::Receiver<ZimbraMailResult> {
    |job: ZimbraJob| {
        *job.trust.lock().unwrap() = Some((Secret::new("tok"), "dev".to_string()));
        let (tx, rx) = mpsc::channel();
        let r = &job.request;
        tx.send(ZimbraMailResult {
            account: r.account,
            email: r.email.clone(),
            url: r.url.clone(),
            username: r.username.clone(),
            token: "9".into(),
            resume: Some(Vec::new()),
            whole: true,
            ..Default::default()
        })
        .unwrap();
        rx
    }
}

#[test]
fn a_trusted_device_token_is_kept_for_the_sign_in_the_run_started_with() {
    let store = Store::default();
    let (mut a, id) = app(&store);
    a.services.zimbra = Some(Box::new(run()));
    a.start_zimbra_mail(id, false, &json!({"password": "pw"})).unwrap();
    a.poll_zimbra();
    let key = MailApp::secret_key("trust", a.session.mailbox.account(id).unwrap());
    assert_eq!(store.get(&key).as_deref(), Some("tok\ndev"));
}

#[test]
fn a_trusted_device_token_is_not_kept_for_a_server_named_since() {
    let store = Store::default();
    let (mut a, id) = app(&store);
    a.services.zimbra = Some(Box::new(run()));
    a.start_zimbra_mail(id, false, &json!({"password": "pw"})).unwrap();
    // The account's Zimbra server is changed before the run's last piece: what its sign-in
    // brought is another server's now, so nothing is stored — under the old name or the new.
    a.session.mailbox.account_mut(id).unwrap().zimbra.as_mut().unwrap().url = "https://elsewhere.example.org/".into();
    a.poll_zimbra();
    let kept: Vec<String> = store.0.lock().unwrap().keys().filter(|key| key.starts_with("trust:")).cloned().collect();
    assert!(kept.is_empty(), "a token the changed sign-in never asked for stayed: {kept:?}");
}

#[test]
fn a_zimbra_fetch_refused_at_sign_in_waits_for_the_owner_and_keeps_the_sign_in() {
    let store = Store::default();
    let (mut a, id) = app(&store);
    a.passwords.insert(id, "pw".into());
    a.secret_cache.insert(MailApp::secret_key("trust", a.session.mailbox.account(id).unwrap()), "tok\ndev".into());
    // (What the fetch under way went with — recorded when it began.)
    a.fetching.with.insert(SignInFor::Background, Secret::new("pw"));
    let result = GraphFetchResult { account: id, auth_refused: true, ..Default::default() };
    a.fetch_sign_in_refused(&result, SignInFor::Background);
    // No fetch of its own goes back, but a wanted code is not a wrong password: what was typed
    // and the trusted device stay, for the Send/Receive that sorts it out.
    assert!(a.jmap_refused.contains(&id));
    assert!(a.passwords.contains_key(&id), "the password is kept");
    assert!(!a.secret_cache.is_empty(), "the trusted device is kept");
    // A result that wasn't refused marks nothing.
    let result = GraphFetchResult { account: id, ..Default::default() };
    a.jmap_refused.clear();
    a.fetch_sign_in_refused(&result, SignInFor::Background);
    assert!(a.jmap_refused.is_empty());
}

/// A host whose run's last piece says the sign-in was turned down.
fn refused() -> impl Fn(ZimbraJob) -> mpsc::Receiver<ZimbraMailResult> {
    |job: ZimbraJob| {
        let (tx, rx) = mpsc::channel();
        let r = &job.request;
        tx.send(ZimbraMailResult {
            account: r.account,
            email: r.email.clone(),
            url: r.url.clone(),
            username: r.username.clone(),
            auth_refused: true,
            errors: vec!["the Zimbra server turned the sign-in down".into()],
            ..Default::default()
        })
        .unwrap();
        rx
    }
}

/// A host whose run's last piece says a code of the owner's authenticator app is wanted.
fn wants_code() -> impl Fn(ZimbraJob) -> mpsc::Receiver<ZimbraMailResult> {
    |job: ZimbraJob| {
        let (tx, rx) = mpsc::channel();
        let r = &job.request;
        tx.send(ZimbraMailResult {
            account: r.account,
            email: r.email.clone(),
            url: r.url.clone(),
            username: if r.username.trim().is_empty() { r.email.clone() } else { r.username.clone() },
            code_needed: true,
            errors: vec!["this Zimbra account wants the code from your authenticator app".into()],
            ..Default::default()
        })
        .unwrap();
        rx
    }
}

/// A refusal a run of the sign-in before this one brings costs the sign-in now there nothing:
/// its typed password, its trusted device and its right to be asked for again all stay.
#[test]
fn a_refusal_for_a_server_named_since_costs_the_new_one_nothing() {
    let store = Store::default();
    let (mut a, id) = app(&store);
    a.services.zimbra = Some(Box::new(refused()));
    a.start_zimbra_mail(id, false, &json!({"password": "pw"})).unwrap();
    // The account's Zimbra server is changed before the run's last piece; under the new
    // sign-in's name the credential store holds its trusted device.
    a.session.mailbox.account_mut(id).unwrap().zimbra.as_mut().unwrap().url = "https://elsewhere.example.org/".into();
    let key = MailApp::secret_key("trust", a.session.mailbox.account(id).unwrap());
    store.0.lock().unwrap().insert(key.clone(), "tok\ndev".into());
    a.secret_cache.insert(key.clone(), "tok\ndev".into());
    a.poll_zimbra();
    assert!(!a.sync_refused);
    assert!(a.passwords.contains_key(&id), "the new sign-in's typed password stays");
    assert_eq!(store.0.lock().unwrap().get(&key).map(|s| s.as_str()), Some("tok\ndev"), "its trusted device stays");
    assert_eq!(a.secret_cache.get(&key).map(|s| s.as_str()), Some("tok\ndev"));
    assert!(!a.jmap_refused.contains(&id), "no mark for a refusal that is nobody's here");
}

/// A refusal of the fetch that went with what the account still signs in with marks it; one a
/// fetch of the password typed before brings back late costs the new one nothing.
#[test]
fn a_late_refusal_of_a_fetch_with_the_old_password_costs_the_new_one_nothing() {
    let store = Store::default();
    let (mut a, id) = app(&store);
    a.fetching.with.insert(SignInFor::Background, Secret::new("old"));
    a.passwords.insert(id, "new".into());
    let result = GraphFetchResult { account: id, auth_refused: true, ..Default::default() };
    a.fetch_sign_in_refused(&result, SignInFor::Background);
    assert!(a.jmap_refused.is_empty(), "that refusal isn't the new password's");
    a.fetching.with.insert(SignInFor::Background, Secret::new("new"));
    a.fetch_sign_in_refused(&result, SignInFor::Background);
    assert!(a.jmap_refused.contains(&id));
}

/// A run that wants a code marks the account the same whether the owner asked for it or a quiet
/// round ran it — but only an asked-for one opens the dialog.
#[test]
fn a_quiet_run_that_wants_a_code_opens_no_dialog() {
    let store = Store::default();
    let (mut a, id) = app(&store);
    a.services.zimbra = Some(Box::new(wants_code()));
    let key = MailApp::secret_key("trust", a.session.mailbox.account(id).unwrap());
    store.0.lock().unwrap().insert(key.clone(), "tok\ndev".into());
    a.secret_cache.insert(key.clone(), "tok\ndev".into());
    // A quiet run: marked and the trusted device let go of, all the same, and no dialog — the
    // code's question already reached the window with the run's problems.
    a.start_zimbra_mail(id, true, &json!({"password": "pw"})).unwrap();
    a.poll_zimbra();
    assert!(a.jmap_refused.contains(&id));
    assert!(!a.secret_cache.contains_key(&key) && !store.0.lock().unwrap().contains_key(&key));
    assert!(a.dialog.is_none() && a.dialog_next.is_none());
    // One the owner asked for opens it.
    a.services.zimbra = Some(Box::new(wants_code()));
    a.start_zimbra_mail(id, false, &json!({"password": "pw"})).unwrap();
    a.poll_zimbra();
    let asks = matches!(a.dialog, Some(crate::dialogs::Dialog::ZimbraCode { .. }))
        || matches!(&a.dialog_next, Some(next) if matches!(next.dialog, crate::dialogs::Dialog::ZimbraCode { .. }));
    assert!(asks, "the code is asked for");
}

/// A run that wants a code marks the account for the panel's Enter Code button: a quiet one
/// too (which opens no dialog itself), and its row says so.
#[test]
fn a_quiet_run_that_wants_a_code_offers_it_on_the_row() {
    let store = Store::default();
    let (mut a, id) = app(&store);
    a.services.zimbra = Some(Box::new(wants_code()));
    a.start_zimbra_mail(id, true, &json!({"password": "pw"})).unwrap();
    a.poll_zimbra();
    assert!(a.zimbra_code_wanted.contains(&id), "the panel's mark is set");
    assert!(a.dialog.is_none() && a.dialog_next.is_none(), "a quiet run still opens no dialog");
    let row = crate::sync_panel::rows(&a).into_iter().find(|row| row.account == id);
    assert!(row.is_some_and(|row| row.code_wanted), "its row offers the code's question");
}

/// An owner-asked run marks the account the same way — and still opens the dialog itself.
#[test]
fn an_asked_for_run_that_wants_a_code_marks_it_too() {
    let store = Store::default();
    let (mut a, id) = app(&store);
    a.services.zimbra = Some(Box::new(wants_code()));
    a.start_zimbra_mail(id, false, &json!({"password": "pw"})).unwrap();
    a.poll_zimbra();
    assert!(a.zimbra_code_wanted.contains(&id));
    let asks = matches!(a.dialog, Some(crate::dialogs::Dialog::ZimbraCode { .. }))
        || matches!(&a.dialog_next, Some(next) if matches!(next.dialog, crate::dialogs::Dialog::ZimbraCode { .. }));
    assert!(asks, "the code is asked for");
}

/// The next run for the account takes the mark down again — whoever starts it.
#[test]
fn the_next_zimbra_run_takes_the_code_mark_down() {
    let store = Store::default();
    let (mut a, id) = app(&store);
    a.services.zimbra = Some(Box::new(wants_code()));
    a.start_zimbra_mail(id, true, &json!({"password": "pw"})).unwrap();
    a.poll_zimbra();
    assert!(a.zimbra_code_wanted.contains(&id));
    a.services.zimbra = Some(Box::new(run()));
    a.start_zimbra_mail(id, true, &json!({"password": "pw"})).unwrap();
    assert!(!a.zimbra_code_wanted.contains(&id), "the new run answers the question itself");
}

/// The account going takes the mark with it.
#[test]
fn removing_the_account_takes_the_code_mark_with_it() {
    let store = Store::default();
    let (mut a, id) = app(&store);
    a.services.zimbra = Some(Box::new(wants_code()));
    a.start_zimbra_mail(id, true, &json!({"password": "pw"})).unwrap();
    a.poll_zimbra();
    assert!(a.zimbra_code_wanted.contains(&id));
    a.execute("account.remove", json!({"id": id})).unwrap();
    assert!(!a.zimbra_code_wanted.contains(&id));
}

/// A trusted-device token a fetch's sign-in brought back — a server rolling the token on use
/// says only the new one — is kept for the sign-in the fetch went with; for an account whose
/// sign-in changed meanwhile it is not.
#[test]
fn a_trusted_device_token_a_fetch_brought_is_kept_for_its_own_sign_in() {
    let store = Store::default();
    let (mut a, id) = app(&store);
    let key = MailApp::secret_key("trust", a.session.mailbox.account(id).unwrap());
    let trust = crate::zimbra_mail::TrustSlot::default();
    *trust.lock().unwrap() = Some((Secret::new("rolled"), "dev".to_string()));
    let before = a.session.mailbox.account(id).unwrap().clone();
    a.fetching.zimbra_slots.insert(id, (trust, before));
    a.keep_zimbra_trust();
    assert_eq!(store.get(&key).as_deref(), Some("rolled\ndev"));
    // A brought token is not kept under a sign-in named since.
    let trust = crate::zimbra_mail::TrustSlot::default();
    *trust.lock().unwrap() = Some((Secret::new("rolled2"), "dev".to_string()));
    let mut before = a.session.mailbox.account(id).unwrap().clone();
    before.zimbra.as_mut().unwrap().url = "https://elsewhere.example.org/".into();
    a.fetching.zimbra_slots.insert(id, (trust, before));
    a.keep_zimbra_trust();
    assert_eq!(store.get(&key).as_deref(), Some("rolled\ndev"), "a rolled token landed under another server's name");
}

/// An agent's `command`, as the bridge sends it, and where its answer comes.
fn agent(a: &mut MailApp, command: &str, params: serde_json::Value) -> (crate::control::Outcome, mpsc::Receiver<serde_json::Value>) {
    let (request, answer) = crate::control::ControlRequest::new("engine.execute", json!({"command": command, "params": params}));
    let request = request.from_agent(Vec::new());
    (crate::agent_gate::screen(a, &request, &[]).unwrap(), answer)
}

/// A window with a Zimbra account whose Inbox holds `n` old messages of which only the headers
/// and preview are here, signed in, and a fetch host that keeps every job for the test to answer.
fn fetch_window(
    store: &Store,
    n: usize,
) -> (MailApp, Id, Vec<Id>, Arc<Mutex<Vec<(crate::zimbra_mail::ZimbraFetchJob, mpsc::Sender<GraphFetchResult>)>>>) {
    let (mut a, id) = app(store);
    a.session.driver.set_auto_sync(false);
    a.session.sync_progress.full_paused = true;
    a.passwords.insert(id, "pw".into());
    let inbox = a.session.mailbox.folder_of_kind(id, FolderKind::Inbox).unwrap();
    let ids = (0..n)
        .map(|k| {
            let message = mailcraft_model::Message {
                account: id,
                folder: inbox,
                subject: "Old".into(),
                date: NOW - 400 * 86_400,
                received: NOW - 400 * 86_400,
                unfetched: true,
                body: mailcraft_model::Body { text: "A preview".into(), html: None },
                server: Some(mailcraft_model::sync::ServerMessage {
                    id: format!("OLD{k}"),
                    folder: "inbox".into(),
                    size: 2_000,
                    ..Default::default()
                }),
                ..Default::default()
            };
            a.session.mailbox.add_message(message).unwrap()
        })
        .collect();
    let jobs: Arc<Mutex<Vec<(crate::zimbra_mail::ZimbraFetchJob, mpsc::Sender<GraphFetchResult>)>>> = Default::default();
    let kept = jobs.clone();
    a.services.zimbra_fetch = Some(Box::new(move |job: crate::zimbra_mail::ZimbraFetchJob| {
        let (tx, rx) = mpsc::channel();
        kept.lock().unwrap().push((job, tx));
        rx
    }));
    (a, id, ids, jobs)
}

/// Several reads by agents of one account under way at once share the account's slot: the first
/// to end takes nothing of the other's, and a token a still-running fetch's sign-in brings after
/// that is kept for it.
#[test]
fn each_fetch_keeps_the_trust_its_own_sign_in_brought() {
    let store = Store::default();
    let (mut a, id, ids, jobs) = fetch_window(&store, 2);
    let (first, _) = agent(&mut a, "mail.get", json!({"id": ids[0]}));
    let (second, _) = agent(&mut a, "mail.get", json!({"id": ids[1]}));
    assert!(matches!(first, crate::control::Outcome::Pending) && matches!(second, crate::control::Outcome::Pending));
    let slot = {
        let jobs = jobs.lock().unwrap();
        let [(one, _), (two, _)] = jobs.as_slice() else { panic!("two fetches, not {}", jobs.len()) };
        assert!(Arc::ptr_eq(&one.trust, &two.trust), "one shared slot for the account, whatever asks");
        one.trust.clone()
    };
    // The first ends with nothing brought: the shared slot stays the second fetch's too.
    let (job, tx) = jobs.lock().unwrap().remove(0);
    let _ = tx.send(GraphFetchResult { account: job.request.account, email: job.request.email.clone(), ..Default::default() });
    a.poll_agent_reads();
    assert!(Arc::ptr_eq(&a.zimbra_slot(id).unwrap(), &slot), "the running fetch keeps its slot");
    // Its sign-in brings a rolled token while it is still under way: it is kept for that sign-in.
    *slot.lock().unwrap() = Some((Secret::new("rolled"), "dev".to_string()));
    a.keep_zimbra_trust();
    let key = MailApp::secret_key("trust", a.session.mailbox.account(id).unwrap());
    assert_eq!(store.get(&key).as_deref(), Some("rolled\ndev"));
    assert_eq!(a.zimbra_trusted(id).map(|(t, d)| (t.as_str().to_string(), d)), Some(("rolled".to_string(), "dev".to_string())));
}

/// A token the shared slot has while its fetch is still under way is kept by the next frame —
/// no answer needed first — and the fetch handed over after it goes with it.
#[test]
fn a_token_in_the_slot_is_kept_while_the_fetch_runs_and_goes_with_the_next() {
    let store = Store::default();
    let (mut a, id, ids, jobs) = fetch_window(&store, 2);
    let (out, _) = agent(&mut a, "mail.get", json!({"id": ids[0]}));
    assert!(matches!(out, crate::control::Outcome::Pending));
    let slot = jobs.lock().unwrap()[0].0.trust.clone();
    *slot.lock().unwrap() = Some((Secret::new("rolled"), "dev".to_string()));
    a.drive_fetch();
    let key = MailApp::secret_key("trust", a.session.mailbox.account(id).unwrap());
    assert_eq!(store.get(&key).as_deref(), Some("rolled\ndev"), "kept with the frame, not the fetch's end");
    // The next fetch of the account goes with it.
    let (out, _) = agent(&mut a, "mail.get", json!({"id": ids[1]}));
    assert!(matches!(out, crate::control::Outcome::Pending));
    let jobs = jobs.lock().unwrap();
    let [_, (next, _)] = jobs.as_slice() else { panic!("a second fetch, not {}", jobs.len()) };
    assert_eq!(next.trusted.as_ref().map(|(t, d)| (t.as_str().to_string(), d.clone())), Some(("rolled".to_string(), "dev".to_string())));
}

/// A slot is its sign-in's: one the account's sign-in left behind keeps nothing, and the next
/// fetch gets a fresh one.
#[test]
fn a_slot_of_a_sign_in_the_account_left_keeps_nothing_and_is_replaced() {
    let store = Store::default();
    let (mut a, id) = app(&store);
    let key = MailApp::secret_key("trust", a.session.mailbox.account(id).unwrap());
    let old = crate::zimbra_mail::TrustSlot::default();
    *old.lock().unwrap() = Some((Secret::new("rolled"), "dev".to_string()));
    let before = a.session.mailbox.account(id).unwrap().clone();
    a.fetching.zimbra_slots.insert(id, (old.clone(), before));
    // The account's sign-in named since: the old slot's token is nobody's.
    a.session.mailbox.account_mut(id).unwrap().zimbra.as_mut().unwrap().url = "https://elsewhere.example.org/".into();
    a.keep_zimbra_trust();
    assert!(store.get(&key).is_none(), "nothing kept under a sign-in named since");
    assert!(!a.fetching.zimbra_slots.contains_key(&id));
    let fresh = a.zimbra_slot(id).unwrap();
    assert!(!Arc::ptr_eq(&fresh, &old), "a fresh slot for the new sign-in");
}

/// The trust the sign-in brought is kept with the first piece, not only when the run is over:
/// a run whose thread ends without a last piece (closed in between, cut off) kept it all the
/// same.
#[test]
fn the_trust_a_sign_in_brought_is_kept_with_the_first_piece() {
    let store = Store::default();
    let (mut a, id) = app(&store);
    a.services.zimbra = Some(Box::new(|job: ZimbraJob| {
        *job.trust.lock().unwrap() = Some((Secret::new("tok"), "dev".to_string()));
        let (tx, rx) = mpsc::channel();
        // One piece, then the thread is gone: no last piece ever comes.
        tx.send(ZimbraMailResult {
            account: job.request.account,
            email: job.request.email.clone(),
            url: job.request.url.clone(),
            username: job.request.username.clone(),
            partial: true,
            ..Default::default()
        })
        .unwrap();
        rx
    }));
    a.start_zimbra_mail(id, false, &json!({"password": "pw"})).unwrap();
    a.poll_zimbra();
    let key = MailApp::secret_key("trust", a.session.mailbox.account(id).unwrap());
    assert_eq!(store.get(&key).as_deref(), Some("tok\ndev"), "kept with the first piece");
    a.poll_zimbra();
    assert_eq!(store.get(&key).as_deref(), Some("tok\ndev"), "still there after the run stopped short");
}

/// Problems kept from earlier runs of the account — a wanted code said twice — are gone once a
/// run of it is past the sign-in: the first piece that needs none clears them.
#[test]
fn a_run_past_the_sign_in_drops_the_problems_earlier_runs_kept() {
    let store = Store::default();
    let (mut a, id) = app(&store);
    a.services.zimbra = Some(Box::new(wants_code()));
    for _ in 0..2 {
        a.start_zimbra_mail(id, false, &json!({"password": "pw"})).unwrap();
        a.poll_zimbra();
    }
    assert_eq!(a.account_problem_lines(id).len(), 2);
    // A run that signs in and brings a first piece: the stale lines are gone with it.
    a.services.zimbra = Some(Box::new(|job: ZimbraJob| {
        let (tx, rx) = mpsc::channel();
        tx.send(ZimbraMailResult {
            account: job.request.account,
            email: job.request.email.clone(),
            url: job.request.url.clone(),
            username: if job.request.username.trim().is_empty() { job.request.email.clone() } else { job.request.username.clone() },
            listing: Some(inbox_listing()),
            partial: true,
            ..Default::default()
        })
        .unwrap();
        rx
    }));
    a.start_zimbra_mail(id, false, &json!({"password": "pw"})).unwrap();
    a.poll_zimbra();
    assert!(a.account_problem_lines(id).is_empty());
}

/// A run that was called off before its sign-in went through — its only piece says `stopped`,
/// no listing, no page — is not past the sign-in: the lines earlier runs kept stay.
#[test]
fn a_run_stopped_before_its_sign_in_keeps_the_problems_earlier_runs_kept() {
    let store = Store::default();
    let (mut a, id) = app(&store);
    a.services.zimbra = Some(Box::new(wants_code()));
    for _ in 0..2 {
        a.start_zimbra_mail(id, false, &json!({"password": "pw"})).unwrap();
        a.poll_zimbra();
    }
    assert_eq!(a.account_problem_lines(id).len(), 2);
    a.services.zimbra = Some(Box::new(|job: ZimbraJob| {
        let (tx, rx) = mpsc::channel();
        tx.send(ZimbraMailResult {
            account: job.request.account,
            email: job.request.email.clone(),
            url: job.request.url.clone(),
            username: if job.request.username.trim().is_empty() { job.request.email.clone() } else { job.request.username.clone() },
            partial: true,
            stopped: true,
            ..Default::default()
        })
        .unwrap();
        rx
    }));
    a.start_zimbra_mail(id, false, &json!({"password": "pw"})).unwrap();
    a.poll_zimbra();
    assert_eq!(a.account_problem_lines(id).len(), 2, "a run that never signed in wipes nothing");
}

/// The earlier runs' lines go once, with the first piece past the sign-in: a problem this run's
/// own pieces bring is not wiped by the clean piece after it.
#[test]
fn a_run_keeps_the_problems_its_own_pieces_bring() {
    let store = Store::default();
    let (mut a, id) = app(&store);
    a.services.zimbra = Some(Box::new(|job: ZimbraJob| {
        let (tx, rx) = mpsc::channel();
        for errors in [vec!["a first folder couldn't be read".to_string()], Vec::new()] {
            tx.send(ZimbraMailResult {
                account: job.request.account,
                email: job.request.email.clone(),
                url: job.request.url.clone(),
                username: if job.request.username.trim().is_empty() { job.request.email.clone() } else { job.request.username.clone() },
                listing: Some(inbox_listing()),
                partial: true,
                errors,
                ..Default::default()
            })
            .unwrap();
        }
        rx
    }));
    a.start_zimbra_mail(id, false, &json!({"password": "pw"})).unwrap();
    a.poll_zimbra();
    let lines = a.account_problem_lines(id);
    assert!(lines.iter().any(|line| line.contains("a first folder couldn't be read")), "{lines:?}");
}

/// A trust the run brought while the store was being read is newer than what the read answers:
/// the read's older answer replaces neither the cache nor the store (#1540 review).
#[test]
fn a_trust_written_while_the_store_is_read_is_not_replaced_by_the_reads_older_answer() {
    let store = Store::default();
    let (mut a, id) = app(&store);
    let account = a.session.mailbox.account(id).unwrap();
    let trust_key = MailApp::secret_key("trust", account);
    let password_key = MailApp::secret_key("password", account);
    let (send, receive) = mpsc::channel();
    send.send(crate::secret_read::SecretRead {
        answers: vec![(trust_key.clone(), Some("T0\ndevice-a".to_string())), (password_key.clone(), Some("p0".to_string()))],
        moved: Vec::new(),
        migrated: false,
        trouble: None,
    })
    .unwrap();
    a.secret_read = Some((a.session.openings(), receive));
    let slot = a.zimbra_slot(id).unwrap();
    *slot.lock().unwrap() = Some((Secret::new("T1"), "device-a".to_string()));
    a.keep_zimbra_trust();
    a.poll_secret_read();
    assert_eq!(
        a.zimbra_trusted(id).map(|(token, device)| (token.as_str().to_string(), device)),
        Some(("T1".to_string(), "device-a".to_string())),
        "the newer trust stays"
    );
    assert_eq!(store.get(&trust_key).as_deref(), Some("T1\ndevice-a"));
    assert_eq!(a.secret_cache.get(&password_key).map(|s| s.as_str()), Some("p0"), "another key's answer still lands");
}
