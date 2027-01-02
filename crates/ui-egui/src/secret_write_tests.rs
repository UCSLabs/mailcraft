// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What is remembered is written to a credential store that may be locked, off the window's thread
//! and in the order it was asked for (#3285).

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use mailcraft_engine::Session;
use mailcraft_host::SecretError;
use mailcraft_model::sync::Tokens;
use serde_json::json;

use super::*;
use crate::{SecretStore, Services, StoreState};

/// Let the store do what was asked of it, and the window hear of it.
pub(crate) fn settle(a: &mut MailApp) {
    assert!(a.secret_writes.shared().wait_up_to(Duration::from_secs(20)), "the store never answered");
    a.poll_secret_writes();
}

#[derive(Default)]
struct Inside {
    kept: HashMap<String, String>,
    /// Every write and removal, with the thread it was asked from.
    asked: Vec<(ThreadId, String)>,
    /// A prompt is on screen: a write waits.
    prompt: bool,
    /// A write is waiting at it.
    waits: bool,
    /// Another part of the store is locked.
    partly: bool,
    /// The answer to it is no.
    refuses: bool,
    /// Removals fail.
    clings: bool,
    /// A write that is refused leaves a part of the secret there.
    leaves: bool,
    /// The next write it takes is the last: it is locked after that.
    once: bool,
    /// The next write panics.
    breaks: bool,
    /// The next question about its state panics.
    breaks_asked: bool,
}

/// A credential store that can be locked: a write waits at its prompt until that is answered.
#[derive(Clone, Default)]
struct Store(Arc<(Mutex<Inside>, Condvar)>);

impl Store {
    fn change<T>(&self, with: impl FnOnce(&mut Inside) -> T) -> T {
        let done = with(&mut self.0.0.lock().unwrap());
        self.0.1.notify_all();
        done
    }
    /// Until a write waits at the prompt.
    fn at_prompt(&self) {
        let (inside, late) = self.0.1.wait_timeout_while(self.0.0.lock().unwrap(), Duration::from_secs(20), |i| !i.waits).unwrap();
        drop(inside);
        assert!(!late.timed_out(), "nothing was written");
    }
    /// The owner answers the prompt.
    fn answer(&self, yes: bool) {
        self.change(|i| (i.prompt, i.refuses) = (false, !yes));
    }
    fn kept(&self, key: &str) -> Option<String> {
        self.0.0.lock().unwrap().kept.get(key).cloned()
    }
    /// What was asked, in order.
    fn asked(&self) -> Vec<String> {
        self.0.0.lock().unwrap().asked.iter().map(|(_, what)| what.clone()).collect()
    }
}

impl SecretStore for Store {
    fn get(&self, key: &str) -> Option<String> {
        self.kept(key)
    }
    fn set(&self, key: &str, secret: &str) -> Result<(), SecretError> {
        let mut inside = self.0.0.lock().unwrap();
        inside.asked.push((std::thread::current().id(), format!("set {key} {secret}")));
        inside.waits = inside.prompt;
        self.0.1.notify_all();
        // (A bound, so that a window that waits fails instead of hanging.)
        let (mut inside, _) = self.0.1.wait_timeout_while(inside, Duration::from_secs(10), |i| i.prompt).unwrap();
        inside.waits = false;
        if std::mem::take(&mut inside.breaks) {
            drop(inside);
            panic!("a store that breaks");
        }
        if inside.refuses {
            if inside.leaves {
                inside.kept.insert(key.into(), "a part".into());
                return Err(SecretError::Refused);
            }
            return Err(SecretError::Untouched);
        }
        inside.refuses = std::mem::take(&mut inside.once);
        inside.kept.insert(key.into(), secret.into());
        Ok(())
    }
    fn delete(&self, key: &str) {
        let _ = self.remove(key);
    }
    fn remove(&self, key: &str) -> Result<(), SecretError> {
        self.change(|i| {
            i.asked.push((std::thread::current().id(), format!("remove {key}")));
            if i.clings {
                return Err(SecretError::Refused);
            }
            i.kept.remove(key);
            Ok(())
        })
    }
    fn state(&self) -> StoreState {
        assert!(!self.change(|i| std::mem::take(&mut i.breaks_asked)), "a store that breaks when asked");
        match self.change(|i| (i.refuses, i.partly)) {
            (true, _) => StoreState::Shut,
            (_, true) => StoreState::PartlyShut,
            _ => StoreState::Open,
        }
    }
}

/// A window with a Microsoft account and an IMAP one, sign-ins remembered in `store`, and the names
/// of the first one's refresh token and the second one's password.
fn window(store: &Store) -> (MailApp, Id, Id, String, String) {
    let mut a = MailApp::new(Session::empty(), Services::default());
    a.autosave = false;
    a.ui.remember_sign_in = true;
    a.ui.sign_ins_bound = true;
    let mut add = |params: serde_json::Value| a.execute("account.add", params).unwrap()["id"].as_u64().unwrap();
    let microsoft = add(json!({"email": "me@example.org", "kind": "microsoft"}));
    let imap = add(json!({
        "email": "avery@mail.example",
        "incoming": {"host": "imap.mail.example", "port": 993},
        "outgoing": {"host": "smtp.mail.example", "port": 465}
    }));
    a.services.secrets = Some(Arc::new(store.clone()));
    a.services.sign_in = Some(Box::new(|_| mpsc::channel().1));
    let name = |kind: &str, id: Id| MailApp::secret_key(kind, a.session.mailbox.account(id).unwrap());
    let (refresh, password) = (name("refresh", microsoft), name("password", imap));
    (a, microsoft, imap, refresh, password)
}

/// A renewed sign-in, with the store's unlock prompt on screen: the window goes on, the session has the
/// sign-in at once, and the store gets it when the owner has answered.
#[test]
fn a_write_that_waits_for_an_unlock_never_stops_the_window() {
    let store = Store::default();
    store.change(|i| i.prompt = true);
    let (mut a, microsoft, _, refresh, _) = window(&store);
    a.remember("refresh", microsoft, "renewed");
    store.at_prompt();
    let ctx = egui::Context::default();
    for _ in 0..50 {
        a.logic(&ctx);
        assert_eq!(a.remembered("refresh", microsoft).as_deref(), Some("renewed"), "the session's from the start");
    }
    assert!(a.can_sync_quietly(microsoft));
    assert!(a.writes_sign_ins(), "so the mailbox stays locked if the window goes on to another");
    assert!(a.ui.remembered_keys.contains(&refresh), "noted before it is written, for Remove all data");
    assert_eq!(store.kept(&refresh), None);
    store.answer(true);
    settle(&mut a);
    assert!(!a.writes_sign_ins());
    assert_eq!(store.kept(&refresh).as_deref(), Some("renewed"));
    let window = std::thread::current().id();
    assert!(store.0.0.lock().unwrap().asked.iter().all(|(who, _)| *who != window), "the window's own thread asked the store");
}

/// While a write waits, only the newest of those behind it is written, and it is what stays.
#[test]
fn an_older_secret_never_replaces_a_newer_one() {
    let store = Store::default();
    store.change(|i| i.prompt = true);
    let (mut a, microsoft, _, refresh, _) = window(&store);
    a.remember("refresh", microsoft, "one");
    store.at_prompt();
    for secret in ["two", "three"] {
        a.remember("refresh", microsoft, secret);
    }
    store.answer(true);
    settle(&mut a);
    assert_eq!(store.asked(), [format!("set {refresh} one"), format!("set {refresh} three")]);
    assert_eq!(store.kept(&refresh).as_deref(), Some("three"));
    assert_eq!(a.remembered("refresh", microsoft).as_deref(), Some("three"));
    assert!(a.ui.remembered_keys.contains(&refresh));
}

/// An account is removed while its sign-in is written, and another's waits: neither is in the store
/// afterwards, and the settings don't name them.
#[test]
fn what_was_removed_does_not_come_back_with_a_late_write() {
    for all in [false, true] {
        let store = Store::default();
        store.change(|i| i.prompt = true);
        let (mut a, microsoft, imap, refresh, password) = window(&store);
        a.remember("refresh", microsoft, "renewed");
        store.at_prompt();
        a.remember("password", imap, "typed");
        if all {
            a.ui.remember_sign_in = false;
            a.stop_remembering();
        } else {
            for id in [microsoft, imap] {
                let gone = a.session.mailbox.account(id).cloned().unwrap();
                a.forget_account_secrets(&gone);
            }
        }
        store.answer(true);
        settle(&mut a);
        assert_eq!((store.kept(&refresh), store.kept(&password)), (None, None), "all: {all}");
        assert!(!store.asked().contains(&format!("set {password} typed")), "never begun: {:?}", store.asked());
        assert_eq!(a.ui.remembered_keys, Vec::<String>::new(), "all: {all}");
        assert_eq!(a.remembered("refresh", microsoft), None);
    }
}

/// A write that was never begun leaves no name behind either, where the store can't show that there is
/// nothing: a part of it is locked.
#[test]
fn a_write_never_begun_leaves_no_name() {
    let store = Store::default();
    store.change(|i| (i.prompt, i.partly) = (true, true));
    let (mut a, microsoft, imap, refresh, password) = window(&store);
    a.remember("refresh", microsoft, "renewed");
    store.at_prompt();
    a.remember("password", imap, "typed");
    assert!(a.ui.remembered_keys.contains(&password));
    let gone = a.session.mailbox.account(imap).cloned().unwrap();
    a.forget_account_secrets(&gone);
    assert_eq!(a.ui.remembered_keys, [refresh]);
    store.answer(true);
}

/// The store took a secret whose account had gone, and doesn't let go of it: its name is noted again, so
/// that Remove all data finds it.
#[test]
fn a_late_write_the_store_keeps_is_noted_again() {
    let store = Store::default();
    store.change(|i| i.prompt = true);
    let (mut a, microsoft, _, refresh, _) = window(&store);
    a.remember("refresh", microsoft, "renewed");
    store.at_prompt();
    let gone = a.session.mailbox.account(microsoft).cloned().unwrap();
    a.forget_account_secrets(&gone);
    assert!(!a.ui.remembered_keys.contains(&refresh));
    store.change(|i| i.clings = true);
    store.answer(true);
    settle(&mut a);
    assert_eq!(store.kept(&refresh).as_deref(), Some("renewed"));
    assert!(a.ui.remembered_keys.contains(&refresh));
}

/// The same, with the account back and signed in again before that: the name is there for the first write
/// by then, and doesn't go with the second one, which the store doesn't take.
#[test]
fn a_late_write_the_store_keeps_stays_noted_when_the_next_one_fails() {
    let store = Store::default();
    store.change(|i| i.prompt = true);
    let (mut a, microsoft, _, refresh, _) = window(&store);
    a.remember("refresh", microsoft, "first");
    store.at_prompt();
    let gone = a.session.mailbox.account(microsoft).cloned().unwrap();
    a.forget_account_secrets(&gone);
    assert!(!a.ui.remembered_keys.contains(&refresh));
    a.remember("refresh", microsoft, "second");
    store.change(|i| (i.clings, i.once) = (true, true));
    store.answer(true);
    settle(&mut a);
    assert!(store.asked().contains(&format!("set {refresh} second")), "both were tried");
    assert_eq!(store.kept(&refresh).as_deref(), Some("first"));
    assert!(a.ui.remembered_keys.contains(&refresh));
}

/// A write fails half-way, and the store doesn't let go of the part it has: the name stays noted, or is
/// noted again when its account has gone meanwhile, so that Remove all data finds it. Though the store is
/// locked again by then: it was open while it took the part (CodeRabbit on #3287).
#[test]
fn a_failed_write_that_leaves_a_part_stays_noted() {
    for removed in [true, false] {
        let store = Store::default();
        // (Locked before and after, where the account stays.)
        store.change(|i| (i.prompt, i.leaves, i.refuses) = (true, true, !removed));
        let (mut a, microsoft, _, refresh, _) = window(&store);
        a.remember("refresh", microsoft, "renewed");
        store.at_prompt();
        if removed {
            let gone = a.session.mailbox.account(microsoft).cloned().unwrap();
            a.forget_account_secrets(&gone);
            assert!(!a.ui.remembered_keys.contains(&refresh));
        }
        store.change(|i| i.clings = true);
        store.answer(false);
        settle(&mut a);
        assert_eq!(store.state(), StoreState::Shut);
        assert!(store.kept(&refresh).is_some() && a.ui.remembered_keys.contains(&refresh), "account removed: {removed}");
        let still = a.tokens.get(&microsoft).map(|t| t.refresh.as_str());
        assert_eq!(still, (!removed).then_some("renewed"), "and the session goes on with it while there is an account");
    }
}

/// A store that says it took nothing, though it can't remove anything either: no name is noted for what
/// was never there.
#[test]
fn a_store_that_took_nothing_leaves_no_name() {
    for removed in [false, true] {
        let store = Store::default();
        store.change(|i| (i.prompt, i.clings) = (true, true));
        let (mut a, microsoft, _, refresh, _) = window(&store);
        a.remember("refresh", microsoft, "renewed");
        store.at_prompt();
        if removed {
            // (As removing the account does, whose own look at the store is another matter.)
            a.take_back_writes(Some(std::slice::from_ref(&refresh)));
            a.ui.remembered_keys.clear();
        }
        store.answer(false);
        settle(&mut a);
        assert_eq!(a.ui.remembered_keys, Vec::<String>::new(), "removed: {removed}");
    }
}

/// The owner says no: the session keeps the sign-in, nothing looks remembered that isn't, and the
/// writes waiting behind don't each ask again. The next one does.
#[test]
fn a_refused_unlock_is_not_asked_again_for_each_write_waiting() {
    let store = Store::default();
    store.change(|i| i.prompt = true);
    let (mut a, microsoft, imap, refresh, password) = window(&store);
    a.remember("refresh", microsoft, "renewed");
    store.at_prompt();
    a.remember("password", imap, "typed");
    store.answer(false);
    settle(&mut a);
    assert_eq!(store.asked(), [format!("set {refresh} renewed"), format!("remove {refresh}")]);
    assert_eq!(a.tokens.get(&microsoft).map(|t| t.refresh.as_str()), Some("renewed"));
    assert!(!a.tokens.contains_key(&imap), "a password is no token");
    assert_eq!((a.remembered("refresh", microsoft), a.remembered("password", imap)), (None, None));
    assert_eq!(a.ui.remembered_keys, Vec::<String>::new());
    store.change(|i| i.refuses = false);
    a.remember("password", imap, "typed");
    settle(&mut a);
    assert_eq!(store.kept(&password).as_deref(), Some("typed"));
}

/// The first of two writes of an entry fails and the second doesn't, or the other way round: the name
/// is noted exactly while something is kept under it.
#[test]
fn a_name_is_noted_while_something_is_kept_under_it() {
    for (first, second) in [(true, false), (false, true), (false, false), (true, true)] {
        let store = Store::default();
        let (mut a, microsoft, _, refresh, _) = window(&store);
        for (n, takes) in [first, second].into_iter().enumerate() {
            store.change(|i| (i.prompt, i.refuses) = (true, false));
            a.remember("refresh", microsoft, &format!("token {n}"));
            store.at_prompt();
            store.answer(takes);
            settle(&mut a);
        }
        // (A write that fails removes what was there: it may be half of the new one. The name of an
        // entry that was there before stays, as nothing shows that it went.)
        assert_eq!(store.kept(&refresh).is_some(), second, "{first} {second}");
        assert_eq!(a.ui.remembered_keys.contains(&refresh), first || second, "{first} {second}");
    }
}

/// A read of the store that was under way brings the secret from before: the newer one stays.
#[test]
fn a_read_under_way_does_not_bring_the_older_secret_back() {
    let store = Store::default();
    let (mut a, microsoft, _, refresh, _) = window(&store);
    let (tx, rx) = mpsc::channel();
    a.secret_read = Some((a.session.openings(), rx));
    a.remember("refresh", microsoft, "renewed");
    settle(&mut a);
    let answers = vec![(refresh, Some("before".to_string()))];
    tx.send(crate::secret_read::SecretRead { answers, moved: Vec::new(), left: Vec::new(), migrated: false, trouble: None }).unwrap();
    a.poll_secret_read();
    assert_eq!(a.remembered("refresh", microsoft).as_deref(), Some("renewed"));
}

/// The mailbox is opened again while its sign-in still waits to be written: the read that brings the
/// remembered ones takes the one still to be written, not the store's older one.
#[test]
fn a_read_begun_while_a_write_waits_goes_by_what_is_to_be_written() {
    let store = Store::default();
    let (mut a, microsoft, imap, refresh, password) = window(&store);
    store.change(|i| {
        i.prompt = true;
        i.kept.extend([(refresh.clone(), "before".to_string()), (password.clone(), "refused".to_string())]);
    });
    a.remember("refresh", microsoft, "renewed");
    store.at_prompt();
    a.remember("password", imap, "refused");
    // (A server turns that one down: it is on its way out, and isn't at hand again.)
    let refused = a.secret_writes.remove_if(Arc::new(store.clone()), password.clone(), "refused".into());
    a.secret_cache.clear();
    a.secret_writes.mailbox_replaced();
    a.start_secret_read(false);
    assert_eq!(a.remembered("refresh", microsoft).as_deref(), Some("renewed"));
    assert_eq!(a.remembered("password", imap), None);
    crate::secret_read_tests::settle(&mut a);
    assert_eq!(a.remembered("refresh", microsoft).as_deref(), Some("renewed"));
    // The store refuses in the end: this mailbox goes on with it all the same.
    store.answer(false);
    settle(&mut a);
    assert_eq!(a.remembered("refresh", microsoft).as_deref(), Some("renewed"));
    assert!(refused.recv().is_ok());
}

/// The same for the removal of a refused password, which goes only while the store still holds
/// that one: a read under way, or begun while the removal waits at a prompt, doesn't bring it
/// back.
#[test]
fn a_refused_password_is_not_read_back_while_the_store_is_asked_to_forget_it() {
    for before in [true, false] {
        let store = Store::default();
        let (mut a, microsoft, imap, _, password) = window(&store);
        store.change(|i| {
            i.prompt = true;
            i.kept.insert(password.clone(), "refused".into());
        });
        a.remember("refresh", microsoft, "renewed");
        store.at_prompt();
        let (tx, rx) = mpsc::channel();
        if before {
            a.secret_read = Some((a.session.openings(), rx));
        }
        a.forget_kept_secret(password.clone(), "refused");
        if before {
            let answers = vec![(password.clone(), Some("refused".to_string()))];
            tx.send(crate::secret_read::SecretRead { answers, moved: Vec::new(), left: Vec::new(), migrated: false, trouble: None }).unwrap();
            a.poll_secret_read();
        } else {
            a.start_secret_read(false);
            crate::secret_read_tests::settle(&mut a);
        }
        assert_eq!(a.remembered("password", imap), None, "read begun before the removal: {before}");
        store.answer(true);
        settle(&mut a);
    }
}

/// A server turned the remembered password down, and its removal waits behind a write at the store's
/// prompt: a read of the store, begun before or after that, doesn't bring it back to be sent again.
#[test]
fn a_password_still_to_be_removed_is_not_read_back() {
    for before in [true, false] {
        let store = Store::default();
        let (mut a, microsoft, imap, _, password) = window(&store);
        store.change(|i| {
            i.prompt = true;
            i.kept.insert(password.clone(), "refused".into());
        });
        a.remember("refresh", microsoft, "renewed");
        store.at_prompt();
        if before {
            a.start_secret_read(false);
        }
        a.remove_from_store(password.clone());
        if !before {
            a.start_secret_read(false);
        }
        crate::secret_read_tests::settle(&mut a);
        assert_eq!(store.kept(&password).as_deref(), Some("refused"), "the read could find it");
        assert_eq!(a.remembered("password", imap), None, "begun before: {before}");
        // One typed since is the one that counts.
        a.remember("password", imap, "typed");
        a.start_secret_read(false);
        crate::secret_read_tests::settle(&mut a);
        assert_eq!(a.remembered("password", imap).as_deref(), Some("typed"), "begun before: {before}");
        store.answer(true);
        settle(&mut a);
        assert_eq!(store.kept(&password).as_deref(), Some("typed"));
    }
}

/// A password turned down before the store has written it: what the entry held before goes with
/// both, and a read begun meanwhile brings none of it back (CodeRabbit on #3287).
#[test]
fn a_password_refused_before_it_is_written_does_not_bring_the_older_one_back() {
    let store = Store::default();
    let (mut a, microsoft, imap, _, password) = window(&store);
    store.change(|i| {
        i.prompt = true;
        i.kept.insert(password.clone(), "older".into());
    });
    a.remember("refresh", microsoft, "renewed");
    store.at_prompt();
    a.remember("password", imap, "typed");
    let refused = a.secret_writes.remove_if(Arc::new(store.clone()), password.clone(), "typed".into());
    a.secret_cache.clear();
    a.secret_writes.mailbox_replaced();
    a.start_secret_read(false);
    crate::secret_read_tests::settle(&mut a);
    assert_eq!(a.remembered("password", imap), None);
    store.answer(true);
    settle(&mut a);
    assert_eq!(store.kept(&password), None);
    assert!(refused.recv().is_ok());
}

/// An entry is written, and before the window has heard of it a newer secret for it waits: taking
/// that one back doesn't lose the name of what is there.
#[test]
fn the_name_of_an_entry_written_before_stays_when_a_later_write_is_taken_back() {
    let store = Store::default();
    let (mut a, microsoft, imap, _, password) = window(&store);
    a.remember("password", imap, "first");
    assert!(a.secret_writes.shared().wait_up_to(Duration::from_secs(20)));
    store.change(|i| i.prompt = true);
    a.remember("refresh", microsoft, "renewed");
    store.at_prompt();
    a.remember("password", imap, "second");
    a.take_back_writes(Some(std::slice::from_ref(&password)));
    assert!(store.kept(&password).is_some() && a.ui.remembered_keys.contains(&password));
    store.answer(true);
}

/// Removing all data waits for the write the store is busy with, which would come back after it.
#[test]
fn removing_all_data_waits_for_the_write_in_hand() {
    for by_hand in [true, false] {
        let store = Store::default();
        let (mut a, microsoft, _, refresh, _) = window(&store);
        let host = crate::data_removal::tests::Host::default();
        a.services.data_wipe = Some(Box::new(host.clone()));
        store.change(|i| i.prompt = true);
        a.remember("refresh", microsoft, "renewed");
        store.at_prompt();
        if by_hand {
            a.run("ui.removeAllData", json!({"confirmed": true})).unwrap();
            let begun = Instant::now();
            while begun.elapsed() < Duration::from_millis(300) {
                a.poll_data_removal();
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(a.data_removal.is_some(), "it didn't wait for the write");
            assert!(host.asked.lock().unwrap().is_empty(), "the settings, which name the entries, went before the wait was over");
            store.answer(true);
            crate::data_removal::tests::finish(&mut a);
        } else {
            let owner = store.clone();
            let asked = host.asked.clone();
            let answers = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(200));
                assert!(asked.lock().unwrap().is_empty(), "the settings, which name the entries, went before the wait was over");
                owner.answer(true);
            });
            a.execute("ui.removeAllData", json!({})).unwrap();
            assert!(!store.change(|i| i.waits), "it didn't wait for the write");
            answers.join().unwrap();
        }
        assert_eq!(store.kept(&refresh), None, "by hand: {by_hand}");
    }
}

/// How a removal goes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    /// A script asks for it: the call waits.
    Script,
    ByHand,
    /// The thread at the files dies, and one of recovery takes the entries out.
    Dies,
    /// So does that one.
    DiesTwice,
    /// There is none of recovery to be had: the window takes them out itself.
    DiesAlone,
}

/// A host that removes nothing: the store lets go of its entries from then on, or the thread dies.
struct Files {
    store: Store,
    lets_go: bool,
    way: Way,
}

impl crate::data_removal::DataWipe for Files {
    fn erase(&self, _: Option<&std::path::Path>) -> crate::data_removal::WipeReport {
        self.store.change(|i| (i.clings, i.breaks_asked) = (i.clings && !self.lets_go, self.way == Way::DiesTwice));
        assert!(matches!(self.way, Way::Script | Way::ByHand), "a removal that dies");
        Default::default()
    }
}

/// An account goes while its sign-in is being written, Remove all data comes before the store has
/// answered, and the store then doesn't let go of the entry: the removal tries it once more, and the
/// report names it if it stays, also when the store is locked by then (CodeRabbit on #3287).
#[test]
fn removing_all_data_knows_of_a_late_write_the_store_keeps() {
    // (The store lets go of it later; it is locked after the write.)
    let cases = [
        (Way::ByHand, false, false),
        (Way::ByHand, true, false),
        (Way::ByHand, false, true),
        (Way::Dies, false, false),
        (Way::Dies, true, false),
        (Way::Dies, false, true),
        (Way::DiesTwice, false, false),
        (Way::DiesAlone, false, false),
        (Way::DiesAlone, true, false),
        (Way::DiesAlone, false, true),
        (Way::Script, false, false),
        (Way::Script, true, false),
        (Way::Script, false, true),
    ];
    for case @ (way, lets_go, once) in cases {
        let store = Store::default();
        let (mut a, microsoft, _, refresh, _) = window(&store);
        a.services.data_wipe = Some(Box::new(Files { store: store.clone(), lets_go, way }));
        store.change(|i| i.prompt = true);
        a.remember("refresh", microsoft, "renewed");
        store.at_prompt();
        let gone = a.session.mailbox.account(microsoft).cloned().unwrap();
        a.forget_account_secrets(&gone);
        a.session.mailbox.accounts.retain(|account| account.id != microsoft);
        assert!(!a.ui.remembered_keys.contains(&refresh));
        store.change(|i| (i.clings, i.once) = (true, once));
        if way != Way::Script {
            a.run("ui.removeAllData", json!({"confirmed": true})).unwrap();
            store.answer(true);
            // (The window goes on meanwhile, and hears how the write ended before the removal does.)
            assert!(a.secret_writes.shared().wait_up_to(Duration::from_secs(20)));
            a.poll_secret_writes();
            crate::data_removal::NO_THREAD.with(|n| n.set(way == Way::DiesAlone));
            crate::data_removal::tests::finish(&mut a);
            crate::data_removal::NO_THREAD.with(|n| n.set(false));
        } else {
            let owner = store.clone();
            let answers = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(100));
                owner.answer(true);
            });
            a.execute("ui.removeAllData", json!({})).unwrap();
            answers.join().unwrap();
        }
        let said = match &a.dialog {
            Some(crate::dialogs::Dialog::Report { lines, .. }) => lines.join("\n"),
            _ => String::new(),
        };
        assert_eq!(store.kept(&refresh).is_some(), !lets_go, "{case:?}");
        assert_eq!(said.contains(&refresh), !lets_go, "{case:?}: {said}");
        assert_eq!(a.ui.remembered_keys.contains(&refresh), !lets_go, "{case:?}");
    }
}

/// The mailbox was replaced by another whose account has the same number: a sign-in the store didn't
/// take isn't given to that one.
#[test]
fn a_refused_write_of_another_mailbox_changes_nothing_in_this_one() {
    let store = Store::default();
    store.change(|i| i.prompt = true);
    let (mut a, microsoft, _, refresh, _) = window(&store);
    a.remember("refresh", microsoft, "renewed");
    store.at_prompt();
    a.secret_cache.clear();
    a.secret_writes.mailbox_replaced();
    a.secret_cache.insert(refresh, "this one's".into());
    store.answer(false);
    settle(&mut a);
    assert!(!a.tokens.contains_key(&microsoft));
    assert_eq!(a.remembered("refresh", microsoft).as_deref(), Some("this one's"));
}

/// A removal comes after the write it follows, and before the write that follows it.
#[test]
fn removals_and_writes_keep_their_order() {
    let store = Store::default();
    store.change(|i| i.prompt = true);
    let (mut a, _, imap, _, password) = window(&store);
    a.remember("password", imap, "one");
    store.at_prompt();
    a.remove_from_store(password.clone());
    assert_eq!(a.remembered("password", imap), None);
    a.remember("password", imap, "two");
    store.answer(true);
    settle(&mut a);
    // (The name an earlier version gave it, without the user, ends once one is written.)
    let old = password.rsplit_once("|user=").map_or_else(|| password.clone(), |(old, _)| old.to_owned());
    assert_eq!(
        store.asked(),
        [
            format!("set {password} one"),
            format!("remove {old}"),
            format!("remove {password}"),
            format!("set {password} two"),
            format!("remove {old}")
        ]
    );
    assert_eq!(a.remembered("password", imap).as_deref(), Some("two"));
}

/// The window closes: a store that is open gets what it was to keep, and one nobody unlocks isn't
/// waited for long.
#[test]
fn closing_waits_for_the_store_and_not_for_an_unlock() {
    let store = Store::default();
    let (mut a, microsoft, _, refresh, _) = window(&store);
    a.remember("refresh", microsoft, "renewed");
    a.finish_secret_writes();
    assert_eq!(store.kept(&refresh).as_deref(), Some("renewed"));
    store.change(|i| i.prompt = true);
    a.remember("refresh", microsoft, "again");
    store.at_prompt();
    let begun = Instant::now();
    a.finish_secret_writes();
    assert!(begun.elapsed() < Duration::from_secs(8), "waited {:?}", begun.elapsed());
    assert_eq!(store.kept(&refresh).as_deref(), Some("renewed"));
    store.answer(true);
}

/// What the last writes change in the names noted is heard of at the end, and said, so that the
/// settings are saved with it.
#[test]
fn closing_says_when_the_names_noted_changed() {
    let store = Store::default();
    let (mut a, microsoft, _, refresh, _) = window(&store);
    assert!(!a.finish_secret_writes(), "nothing was written");
    store.change(|i| (i.prompt, i.clings) = (true, true));
    a.remember("refresh", microsoft, "renewed");
    store.at_prompt();
    a.take_back_writes(None);
    a.ui.remembered_keys.clear();
    store.answer(true);
    assert!(a.secret_writes.shared().wait_up_to(Duration::from_secs(20)));
    assert!(a.finish_secret_writes(), "the store didn't remove it again");
    assert_eq!(a.ui.remembered_keys, [refresh]);
}

/// No thread is to be had for a while: the window doesn't do the write itself, which could wait for the
/// owner, and it isn't lost.
#[test]
fn without_a_thread_a_write_waits_for_one() {
    let store = Store::default();
    let (mut a, microsoft, _, refresh, _) = window(&store);
    a.secret_writes.threadless = true;
    a.remember("refresh", microsoft, "renewed");
    a.poll_secret_writes();
    assert!(store.asked().is_empty(), "{:?}", store.asked());
    assert_eq!(a.remembered("refresh", microsoft).as_deref(), Some("renewed"));
    let begun = Instant::now();
    a.finish_secret_writes();
    assert!(begun.elapsed() < Duration::from_millis(900), "waited for nobody");
    a.secret_writes.threadless = false;
    a.poll_secret_writes();
    settle(&mut a);
    assert_eq!(store.kept(&refresh).as_deref(), Some("renewed"));
}

/// The store panics while MailCraft closes: what waited behind that write is still written.
#[test]
fn closing_goes_on_after_a_store_that_panics() {
    let store = Store::default();
    store.change(|i| (i.breaks, i.prompt) = (true, true));
    let (mut a, microsoft, imap, _, password) = window(&store);
    // (Held at the prompt until both are asked for, then it breaks.)
    a.remember("refresh", microsoft, "renewed");
    store.at_prompt();
    a.remember("password", imap, "typed");
    store.answer(true);
    a.finish_secret_writes();
    assert_eq!(store.kept(&password).as_deref(), Some("typed"));
}

/// A store that panics loses its write, not the ones after it, and nothing waits for it for ever.
#[test]
fn a_store_that_panics_does_not_stop_the_writes_after_it() {
    let store = Store::default();
    store.change(|i| i.breaks = true);
    let (mut a, microsoft, imap, refresh, password) = window(&store);
    a.tokens.insert(microsoft, Tokens::default());
    a.remember("refresh", microsoft, "renewed");
    a.remember("password", imap, "typed");
    a.secret_writes.shared().wait_up_to(Duration::from_secs(20));
    a.poll_secret_writes();
    settle(&mut a);
    assert_eq!((store.kept(&refresh), store.kept(&password).as_deref()), (None, Some("typed")));
    assert_eq!(a.tokens.get(&microsoft).map(|t| t.refresh.as_str()), Some("renewed"));
    assert!(a.ui.remembered_keys.contains(&refresh), "it may have a part of it");
}
