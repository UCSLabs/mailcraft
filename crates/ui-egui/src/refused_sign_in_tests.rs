// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Having the system forget a refused password, and nothing else (CodeRabbit on #1270).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier, Mutex};

use mailcraft_engine::Session;

use super::*;
use crate::secret_read::SecretRead;
use crate::{SecretStore, Services, StoreState};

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

/// A server accepts a password just while the store removes the refused one, another or the very same:
/// it is written after that, and the window doesn't wait for either.
#[test]
fn a_password_accepted_while_the_refused_one_is_forgotten_is_remembered() {
    for accepted in ["new", "old"] {
        let store = Arc::new(Kept(Mutex::default(), Some(Barrier::new(2)), false));
        let (mut a, account, refused) = app(&store);
        let key = refused.key.clone();
        a.forget_refused_sign_in(refused);
        let gate = store.1.as_ref().unwrap();
        // (It looked, and is about to remove.)
        gate.wait();
        a.passwords.insert(account, accepted.into());
        a.keep_password_sent(account, accepted);
        assert_eq!(a.secret_cache.get(&key).map(|kept| kept.as_str()), Some(accepted));
        assert_eq!(store.get(&key).as_deref(), Some("old"), "{accepted}: the store is busy yet");
        gate.wait();
        crate::secret_write::tests::settle(&mut a);
        settle(&mut a);
        assert_eq!(store.get(&key).as_deref(), Some(accepted));
        assert!(!a.is_refused_sign_in(&key, accepted), "a read may bring it");
    }
}

/// The owner mistypes the password of an account over IMAP while the store hasn't been read yet, and
/// the server refuses it: the good one the store holds stays, that of the outgoing server as well.
/// One that is the refused one goes, and is good again once a server accepts it.
#[test]
fn a_slip_does_not_cost_a_good_password_that_was_not_read_yet() {
    for (outgoing, kind) in [(false, "password"), (true, "smtp")] {
        let store = Arc::new(Kept::default());
        let (mut a, account, _) = app(&store);
        let first = &mut a.session.mailbox.accounts[0];
        (first.kind, first.ews) = (mailcraft_model::AccountKind::Imap, None);
        first.outgoing_own_sign_in = outgoing;
        let key = MailApp::secret_key(kind, first);
        store.0.lock().unwrap().insert(key.clone(), "good".into());
        a.type_password(account, outgoing, "slip".into());
        a.forget_wrong_password(account, outgoing, "slip");
        settle(&mut a);
        assert_eq!(store.get(&key).as_deref(), Some("good"), "{kind}");
        a.forget_wrong_password(account, outgoing, "good");
        settle(&mut a);
        assert_eq!(store.get(&key), None, "{kind}");
        a.type_password(account, outgoing, "good".into());
        a.forget_wrong_password(account, outgoing, "good");
        a.remember(kind, account, "good");
        assert!(!a.is_refused_sign_in(&key, "good"), "{kind}: a read may bring it");
        crate::secret_write::tests::settle(&mut a);
        assert_eq!(store.get(&key).as_deref(), Some("good"), "{kind}");
    }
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

/// A store that is locked, wholly or in part, and says it finds nothing: as it is before it is asked,
/// and after.
struct Hiding(StoreState, StoreState, AtomicBool);

impl SecretStore for Hiding {
    fn get(&self, _: &str) -> Option<String> {
        self.2.store(true, Ordering::SeqCst);
        None
    }
    fn set(&self, _: &str, _: &str) -> Result<(), mailcraft_host::SecretError> {
        Err(mailcraft_host::SecretError::Refused)
    }
    fn delete(&self, _: &str) {}
    fn state(&self) -> StoreState {
        if self.2.load(Ordering::SeqCst) { self.1 } else { self.0 }
    }
}

/// A store that finds nothing has forgotten the refused password only when it is open: a locked one may
/// still hold it, also one that is locked or unlocked just while it is asked, and a read after it was
/// unlocked doesn't bring it back (CodeRabbit on #3243).
#[test]
fn a_locked_store_that_finds_nothing_has_not_forgotten_the_refused_password() {
    use StoreState::{Open, PartlyShut, Shut};
    for (before, after) in [(Open, Open), (PartlyShut, PartlyShut), (Shut, Shut), (Open, Shut), (Shut, Open)] {
        let (mut a, _, refused) = app(&Arc::new(Kept::default()));
        a.services.secrets = Some(Arc::new(Hiding(before, after, AtomicBool::new(false))));
        let key = refused.key.clone();
        a.forget_refused_sign_in(refused);
        settle(&mut a);
        assert_eq!(a.is_refused_sign_in(&key, "old"), (before, after) != (Open, Open), "{before:?} {after:?}");
    }
}
