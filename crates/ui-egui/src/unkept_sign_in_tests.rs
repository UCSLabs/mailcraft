// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A sign-in the credential store wouldn't keep is still the session's (#2328): when the store
//! refuses the refresh token an Inbox pass brought, Send/Receive goes on by itself with it, from
//! memory, and nothing looks remembered that isn't.

use std::sync::{Arc, Mutex, mpsc};

use mailcraft_engine::Session;
use mailcraft_model::sync::Tokens;
use serde_json::json;

use crate::{GraphResult, MailApp, SecretStore, Services};

/// A credential store that answers what it was given at the start and refuses every write.
#[derive(Clone, Default)]
struct Refusing {
    deleted: Arc<Mutex<Vec<String>>>,
}

impl SecretStore for Refusing {
    fn get(&self, _: &str) -> Option<String> {
        None
    }
    fn set(&self, _: &str, _: &str) -> Result<(), mailcraft_host::SecretError> {
        Err(mailcraft_host::SecretError::Refused)
    }
    fn delete(&self, key: &str) {
        self.deleted.lock().unwrap().push(key.to_string());
    }
}

/// A window with a Microsoft account whose refresh token was read from the store at the start,
/// as a window opened with remembered sign-ins has it, and no sign-in of its own this session.
fn window(store: &Refusing) -> (MailApp, u64, String) {
    let mut a = MailApp::new(Session::empty(), Services::default());
    a.autosave = false;
    a.ui.remember_sign_in = true;
    a.ui.sign_ins_bound = true;
    let id = a.execute("account.add", json!({"email": "me@example.org", "kind": "microsoft"})).unwrap()["id"].as_u64().unwrap();
    a.services.sign_in = Some(Box::new(|_| mpsc::channel().1));
    a.services.graph = Some(Box::new(|_| mpsc::channel().1));
    a.services.secrets = Some(Arc::new(store.clone()));
    let key = MailApp::secret_key("refresh", a.session.mailbox.account(id).unwrap());
    a.secret_cache.insert(key.clone(), "remembered-at-start".to_string());
    (a, id, key)
}

#[test]
fn a_refresh_token_the_store_refuses_keeps_send_receive_going_from_memory() {
    let store = Refusing::default();
    let (mut a, id, key) = window(&store);
    assert!(a.can_sync_quietly(id), "the remembered sign-in lets Send/Receive start by itself");
    assert!(!a.tokens.contains_key(&id), "nobody signed in on the provider's page this session");

    // The Inbox pass comes back with a new refresh token, and the store won't keep it.
    let now = mailcraft_time::now();
    let tokens = Tokens { access: "access-new".into(), refresh: "refresh-new".into(), expires_at: now + 3_600, ..Default::default() };
    a.finish_inbox_pass(id, GraphResult { account: id, tokens: Some(tokens), ..Default::default() });

    // Nothing looks remembered that isn't: the store's entry and the copy read from it are gone.
    assert_eq!(store.deleted.lock().unwrap().as_slice(), [key]);
    assert_eq!(a.remembered("refresh", id), None);
    // But the session keeps the new token, and the next rounds and Inbox checks, which all ask
    // `can_sync_quietly` first, start by themselves.
    assert_eq!(a.tokens.get(&id).map(|t| t.refresh.as_str()), Some("refresh-new"));
    assert!(a.can_sync_quietly(id), "left out of every quiet round after one refused write");
}

#[test]
fn a_password_the_store_refuses_is_not_kept_as_a_token() {
    let store = Refusing::default();
    let (mut a, id, _) = window(&store);
    a.remember("password", id, "typed");
    assert!(!a.tokens.contains_key(&id));
}
