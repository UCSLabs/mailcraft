// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A Zimbra account's sign-in in the window (part 3 review): the trusted-device token a run
//! brings is kept only for the sign-in that started it, and a fetch refused at sign-in waits for
//! the owner without costing the password or the trusted device.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, mpsc};

use mailcraft_engine::Session;
use mailcraft_engine::sync_driver::SignInFor;
use mailcraft_model::sync::{GraphFetchResult, ZimbraMailResult};
use mailcraft_model::{Account, AccountKind, Id, ZimbraServer};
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

/// A host that signs in, says this computer is to be trusted, and answers one whole last piece.
fn run() -> impl Fn(ZimbraJob) -> mpsc::Receiver<ZimbraMailResult> {
    |job: ZimbraJob| {
        *job.trust.lock().unwrap() = Some(("tok".to_string(), "dev".to_string()));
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
