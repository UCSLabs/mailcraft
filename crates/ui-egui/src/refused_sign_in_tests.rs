// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Having the system forget a refused password, and nothing else (CodeRabbit on #1270).

use std::collections::HashMap;
use std::sync::{Arc, Barrier, Mutex};

use mailcraft_engine::Session;

use super::*;
use crate::secret_read::SecretRead;
use crate::{SecretStore, Services};

/// The passwords a system remembers, for the tests; with a barrier before each removal, or one that
/// removes nothing.
#[derive(Default)]
pub(crate) struct Kept(pub(crate) Mutex<HashMap<String, String>>, Option<Barrier>, bool);

impl SecretStore for Kept {
    fn get(&self, key: &str) -> Option<String> {
        self.0.lock().unwrap().get(key).cloned()
    }
    fn set(&self, key: &str, secret: &str) -> Result<(), mailcraft_host::SecretError> {
        self.0.lock().unwrap().insert(key.into(), secret.into());
        Ok(())
    }
    fn delete(&self, key: &str) {
        // (Between the look and the removal: once to say it is there, once to go on.)
        if let Some(barrier) = &self.1 {
            barrier.wait();
            barrier.wait();
        }
        self.0.lock().unwrap().remove(key);
    }
    fn remove(&self, key: &str) -> Result<(), mailcraft_host::SecretError> {
        if self.2 {
            return Err(mailcraft_host::SecretError::Refused);
        }
        self.delete(key);
        Ok(())
    }
}

/// Wait until the store has answered.
pub(crate) fn settle(a: &mut MailApp) {
    for _ in 0..2_000 {
        a.poll_refused_sign_ins();
        if a.refused_sign_ins.iter().all(|f| f.answer.is_none()) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("the store never answered");
}

const NOW: i64 = 1_790_000_000;

/// An app whose first account is on an Exchange server, with `store` remembering "old" for it.
fn app(store: &Arc<Kept>) -> (MailApp, Id, RunSignIn) {
    let mut a = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
    a.autosave = false;
    let first = &mut a.session.mailbox.accounts[0];
    first.kind = mailcraft_model::AccountKind::Exchange;
    first.ews = Some(mailcraft_model::EwsServer { url: "https://exchange.example.org/EWS/Exchange.asmx".into(), ..Default::default() });
    let account = first.id;
    a.services.secrets = Some(store.clone());
    let refused = a.ews_run_sign_in(account, "old").unwrap();
    store.0.lock().unwrap().insert(refused.key.clone(), "old".into());
    (a, account, refused)
}

/// A server accepts another password just while the store removes the refused one: it is written
/// after that, before anything else is done, so closing the window doesn't lose it.
#[test]
fn a_password_accepted_while_the_refused_one_is_forgotten_is_remembered() {
    let store = Arc::new(Kept(Mutex::default(), Some(Barrier::new(2)), false));
    let (mut a, account, refused) = app(&store);
    let key = refused.key.clone();
    a.forget_refused_sign_in(refused);
    let gate = store.1.as_ref().unwrap();
    // (It looked, and is about to remove.)
    gate.wait();
    a.passwords.insert(account, "new".into());
    // Where nothing is remembered, nothing is waited for: this would never come back.
    a.ui.remember_sign_in = false;
    a.keep_password_sent(account, "new");
    a.ui.remember_sign_in = true;
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(100));
            gate.wait();
        });
        a.keep_password_sent(account, "new");
        assert_eq!(store.get(&key).as_deref(), Some("new"), "written once the refused one is gone");
    });
    settle(&mut a);
    assert_eq!(store.get(&key).as_deref(), Some("new"), "and left there");
}

/// A store that notes whether the thread that forgets could have come between while it was written.
struct Watched(Arc<Mutex<bool>>, Mutex<Vec<bool>>);

impl SecretStore for Watched {
    fn get(&self, _: &str) -> Option<String> {
        None
    }
    fn set(&self, _: &str, _: &str) -> Result<(), mailcraft_host::SecretError> {
        self.1.lock().unwrap().push(self.0.try_lock().is_ok());
        Ok(())
    }
    fn delete(&self, _: &str) {}
}

/// A thread that hasn't begun to forget yet can't do so while an accepted password is written.
#[test]
fn nothing_is_forgotten_while_an_accepted_password_is_written() {
    let (mut a, account, refused) = app(&Arc::new(Kept::default()));
    let wanted = Arc::new(Mutex::new(true));
    let store = Arc::new(Watched(wanted.clone(), Mutex::default()));
    a.services.secrets = Some(store.clone());
    let (_send, receive) = mpsc::channel();
    a.refused_sign_ins.push(Forgetting { refused, answer: Some(receive), stays: false, wanted: wanted.clone() });
    a.passwords.insert(account, "new".into());
    a.keep_password_sent(account, "new");
    assert_eq!(*store.1.lock().unwrap(), [false], "written once, with the lock held");
    assert!(*wanted.lock().unwrap(), "the refused one is still to go");
}

/// The server accepts the very password it refused before the store was asked to forget it: it
/// stays.
#[test]
fn a_refused_password_that_is_accepted_after_all_is_not_forgotten() {
    let store = Arc::new(Kept::default());
    let (mut a, account, refused) = app(&store);
    let wanted = Arc::new(Mutex::new(true));
    let (_send, receive) = mpsc::channel();
    a.refused_sign_ins.push(Forgetting { refused: refused.clone(), answer: Some(receive), stays: false, wanted: wanted.clone() });
    a.passwords.insert(account, "old".into());
    a.keep_password_sent(account, "old");
    assert!(a.refused_sign_ins.is_empty(), "a read may bring it");
    assert_eq!(forget(&*store, &refused, &wanted), Ok(()));
    assert_eq!(store.get(&refused.key).as_deref(), Some("old"));
}

/// A read of the store that was under way brings the refused password: it isn't taken in, and any
/// other is.
#[test]
fn a_read_under_way_does_not_bring_the_refused_password_back() {
    for brought in ["old", "new"] {
        let store = Arc::new(Kept::default());
        let (mut a, _, refused) = app(&store);
        let key = refused.key.clone();
        let (tx, rx) = mpsc::channel();
        a.secret_read = Some((a.session.openings(), rx));
        a.forget_refused_sign_in(refused);
        settle(&mut a);
        assert!(store.get(&key).is_none(), "forgotten before the read is taken in");
        let answers = vec![(key.clone(), Some(brought.to_string()))];
        tx.send(SecretRead { answers, moved: Vec::new(), migrated: false, trouble: None }).unwrap();
        a.poll_secret_read();
        assert_eq!(a.secret_cache.contains_key(&key), brought == "new", "{brought}");
        a.poll_refused_sign_ins();
        assert!(a.refused_sign_ins.is_empty(), "{brought}: nothing more is waited for");
    }
}

/// A store that can't remove the refused password: no read brings it back this session, unless a
/// server accepts it after all.
#[test]
fn a_refused_password_the_store_keeps_is_not_read_again() {
    let store = Arc::new(Kept(Mutex::default(), None, true));
    let (mut a, account, refused) = app(&store);
    let key = refused.key.clone();
    let read = |a: &mut MailApp| {
        let (tx, rx) = mpsc::channel();
        a.secret_read = Some((a.session.openings(), rx));
        let answers = vec![(key.clone(), store.get(&key))];
        tx.send(SecretRead { answers, moved: Vec::new(), migrated: false, trouble: None }).unwrap();
        a.poll_refused_sign_ins();
        a.poll_secret_read();
    };
    a.forget_refused_sign_in(refused);
    settle(&mut a);
    assert_eq!(store.get(&key).as_deref(), Some("old"), "the store kept it");
    for _ in 0..2 {
        read(&mut a);
        assert!(!a.secret_cache.contains_key(&key), "not at hand again");
    }
    a.passwords.insert(account, "old".into());
    a.keep_password_sent(account, "old");
    a.secret_cache.clear();
    read(&mut a);
    assert!(a.secret_cache.contains_key(&key), "accepted after all");
}
