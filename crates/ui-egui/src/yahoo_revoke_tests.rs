// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Removing a Yahoo or AOL account gives its refresh token back (#1101): from memory or the
//! credential store, with the build's client for its namespace, and from a sign-in that answers
//! after the removal; never for an account whose servers are another provider's, nor one another
//! account still signs in as. Tokens, clients and addresses are invented; the host's call is a
//! recorder.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, mpsc};

use mailcraft_engine::Session;
use mailcraft_model::sync::Tokens;
use mailcraft_model::{OAuth, OAuthProvider};
use serde_json::json;

use super::*;

#[derive(Clone, Default)]
struct Store(Arc<Mutex<HashMap<String, String>>>);

impl SecretStore for Store {
    fn get(&self, key: &str) -> Option<String> {
        self.0.lock().unwrap().get(key).cloned()
    }
    fn set(&self, key: &str, value: &str) -> Result<(), mailcraft_host::SecretError> {
        self.0.lock().unwrap().insert(key.to_string(), value.to_string());
        Ok(())
    }
    fn delete(&self, key: &str) {
        self.0.lock().unwrap().remove(key);
    }
}

/// What the host was handed: the provider, the client id, the secret, the refresh token.
type Sent = Arc<Mutex<Vec<(OAuthProvider, String, String, String)>>>;

fn app(store: &Store) -> (MailApp, Sent) {
    let mut app = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(1_791_993_600, 0), 1_791_993_600, 0), Services::default());
    app.autosave = false;
    app.session.driver.set_auto_sync(false);
    app.services.secrets = Some(Arc::new(store.clone()));
    app.services.yahoo_client_id = "stand-in-yahoo-client".into();
    app.services.yahoo_client_secret = "stand-in-yahoo-secret".into();
    app.services.aol_client_id = "stand-in-aol-client".into();
    app.services.aol_client_secret = "stand-in-aol-secret".into();
    let sent = Sent::default();
    let recorded = sent.clone();
    app.services.revoke_sign_in = Some(Box::new(move |oauth: OAuth, secret, refresh| {
        recorded.lock().unwrap().push((oauth.provider, oauth.client_id, secret, refresh));
    }));
    (app, sent)
}

fn add(app: &mut MailApp, email: &str, provider: &str, imap: &str, smtp: &str) -> Id {
    let params = json!({"email": email, "auth": "oauth2", "provider": provider,
        "incoming": {"host": imap, "port": 993, "security": "tls"},
        "outgoing": {"host": smtp, "port": 465, "security": "tls"}});
    app.execute("account.add", params).unwrap()["id"].as_u64().unwrap()
}

fn yahoo(app: &mut MailApp, email: &str) -> Id {
    add(app, email, "yahoo", "imap.mail.yahoo.com", "smtp.mail.yahoo.com")
}

fn tokens(email: &str, refresh: &str) -> Tokens {
    Tokens {
        email: email.into(),
        access: format!("{refresh}-access"),
        refresh: refresh.into(),
        expires_at: mailcraft_time::now() + 3600,
        ..Default::default()
    }
}

fn sent_one(provider: OAuthProvider, client: &str, secret: &str, refresh: &str) -> Vec<(OAuthProvider, String, String, String)> {
    vec![(provider, client.into(), secret.into(), refresh.into())]
}

#[test]
fn removal_gives_the_token_back_with_the_builds_client_for_its_namespace() {
    let store = Store::default();
    let (mut a, sent) = app(&store);
    let id = yahoo(&mut a, "avery@yahoo.example");
    a.adopt_tokens(id, tokens("avery@yahoo.example", "give-back-yahoo"));
    a.execute("account.remove", json!({"id": id})).unwrap();
    assert_eq!(*sent.lock().unwrap(), sent_one(OAuthProvider::Yahoo, "stand-in-yahoo-client", "stand-in-yahoo-secret", "give-back-yahoo"));
    assert!(!a.tokens.contains_key(&id) && store.0.lock().unwrap().is_empty());

    let (mut a, sent) = app(&store);
    let id = add(&mut a, "avery@aol.example", "aol", "imap.aol.com", "smtp.aol.com");
    a.adopt_tokens(id, tokens("avery@aol.example", "give-back-aol"));
    a.execute("account.remove", json!({"id": id})).unwrap();
    assert_eq!(*sent.lock().unwrap(), sent_one(OAuthProvider::Aol, "stand-in-aol-client", "stand-in-aol-secret", "give-back-aol"));
}

/// The client id a mailbox file names is never the one the build's secret goes with.
#[test]
fn a_files_own_client_id_is_never_used() {
    let store = Store::default();
    let (mut a, sent) = app(&store);
    let id = yahoo(&mut a, "avery@yahoo.example");
    if let Some(o) = a.session.mailbox.accounts.iter_mut().find(|x| x.id == id).and_then(|x| x.oauth.as_mut()) {
        o.client_id = "a-files-own-client".into();
    }
    a.adopt_tokens(id, tokens("avery@yahoo.example", "give-back-yahoo"));
    a.execute("account.remove", json!({"id": id})).unwrap();
    assert_eq!(*sent.lock().unwrap(), sent_one(OAuthProvider::Yahoo, "stand-in-yahoo-client", "stand-in-yahoo-secret", "give-back-yahoo"));
}

/// A token the credential store alone holds (the background read hasn't brought it yet) is read
/// before the entry is deleted, and given back; not for a mailbox nobody has confirmed.
#[test]
fn a_token_held_only_by_the_credential_store_is_given_back_too() {
    for unconfirmed in [false, true] {
        let store = Store::default();
        let (mut a, sent) = app(&store);
        let id = yahoo(&mut a, "avery@yahoo.example");
        let key = MailApp::secret_key("refresh", a.session.mailbox.account(id).unwrap());
        store.set(&key, "give-back-stored").unwrap();
        a.unconfirmed = unconfirmed;
        a.execute("account.remove", json!({"id": id})).unwrap();
        let expected = if unconfirmed {
            Vec::new()
        } else {
            sent_one(OAuthProvider::Yahoo, "stand-in-yahoo-client", "stand-in-yahoo-secret", "give-back-stored")
        };
        assert_eq!(*sent.lock().unwrap(), expected, "unconfirmed: {unconfirmed}");
        assert!(store.0.lock().unwrap().is_empty());
    }
}

/// A mailbox file that pairs a Yahoo sign-in with another provider's servers has nothing given
/// back (its tokens would be the other provider's).
#[test]
fn a_yahoo_sign_in_on_another_providers_servers_gives_nothing_back() {
    let store = Store::default();
    let (mut a, sent) = app(&store);
    let id = yahoo(&mut a, "avery@yahoo.example");
    for x in a.session.mailbox.accounts.iter_mut().filter(|x| x.id == id) {
        x.incoming.as_mut().unwrap().host = "imap.gmail.com".into();
        x.outgoing.as_mut().unwrap().host = "smtp.gmail.com".into();
    }
    a.adopt_tokens(id, tokens("avery@yahoo.example", "someone-elses"));
    a.execute("account.remove", json!({"id": id})).unwrap();
    assert!(sent.lock().unwrap().is_empty());
}

#[test]
fn a_sign_in_another_account_still_uses_is_not_given_back() {
    let store = Store::default();
    let (mut a, sent) = app(&store);
    let id = yahoo(&mut a, "avery@yahoo.example");
    let mut twin = a.session.mailbox.account(id).unwrap().clone();
    twin.id = 900_001;
    twin.email = "AVERY@yahoo.example".into();
    a.session.mailbox.accounts.push(twin);
    a.adopt_tokens(id, tokens("avery@yahoo.example", "still-used"));
    a.execute("account.remove", json!({"id": id})).unwrap();
    assert!(sent.lock().unwrap().is_empty());
}

fn pending(a: &mut MailApp, account: Id) -> mpsc::Sender<Result<Tokens, String>> {
    let (tx, rx) = mpsc::channel();
    let snapshot = a.session.mailbox.account(account).cloned();
    a.signing_in = Some(crate::SigningIn {
        graph: false,
        favorites: false,
        quiet: false,
        account,
        snapshot,
        shared: None,
        sync: false,
        browser: true,
        opening: a.session.openings(),
        client: String::new(),
        rx,
        cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
    });
    tx
}

/// A sign-in under way when the account is removed is called off, and what it brings later is
/// given back, never adopted.
#[test]
fn a_sign_in_that_answers_after_removal_is_given_back_never_adopted() {
    let store = Store::default();
    let (mut a, sent) = app(&store);
    let id = yahoo(&mut a, "avery@yahoo.example");
    let tx = pending(&mut a, id);
    a.execute("account.remove", json!({"id": id})).unwrap();
    assert!(a.signing_in.is_none() && sent.lock().unwrap().is_empty());
    tx.send(Ok(tokens("avery@yahoo.example", "give-back-late"))).unwrap();
    a.poll_sign_in();
    a.poll_revoking();
    assert_eq!(*sent.lock().unwrap(), sent_one(OAuthProvider::Yahoo, "stand-in-yahoo-client", "stand-in-yahoo-secret", "give-back-late"));
    assert!(!a.tokens.contains_key(&id) && a.revoking_sign_ins.is_empty());
    assert!(store.0.lock().unwrap().is_empty());
}
