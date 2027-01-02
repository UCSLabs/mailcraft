// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Writing what is remembered to the system's credential store off the window's thread (#3285).
//!
//! The store may be locked: a write then waits until the owner has answered its unlock prompt, as
//! a read does ([`crate::secret_read`]). A sign-in is renewed whenever a run needs it, so the
//! window would stop with nobody having touched it.
//!
//! So the window only says what is to be written or removed, and one thread does it, in that
//! order: an older secret never replaces a newer one. The secret is in `MailApp::secret_cache` from
//! the moment it is asked for, so the session goes on with it whatever the store does, and its
//! entry's name is noted then too, so that Remove all data finds it.
//!
//! What the owner has removed (an account, all remembered sign-ins) is asked of the store where it
//! always was. A write for such an entry that is still waiting is taken back first
//! ([`MailApp::take_back_writes`]), and one the store is busy with is undone once it is through.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc};
#[cfg(not(target_arch = "wasm32"))]
use std::time::{Duration, Instant};

use mailcraft_model::secret::Secret;

use super::{Id, MailApp, Overtaken, SecretError, SecretStore, StoreState};

/// How long the window that closes waits for the store: a store that is open takes a moment, and one
/// that is locked may have a prompt on screen that nobody answers.
#[cfg(not(target_arch = "wasm32"))]
const AT_EXIT: Duration = if cfg!(test) { Duration::from_secs(1) } else { Duration::from_secs(3) };

/// What is done with one entry.
enum What {
    /// Write this secret, and once it is there remove the entry an earlier version kept under the
    /// older name, if one is given.
    Keep(Secret, Option<String>),
    /// Remove the entry, whatever is in it.
    Remove,
    /// Remove the entry if this is what it holds, and answer: an error where it can't be told that
    /// the store has it no longer.
    RemoveIf(Secret, mpsc::Sender<Result<(), ()>>),
}

struct Job {
    number: u64,
    key: String,
    what: What,
    store: Arc<dyn SecretStore>,
}

/// The entry the store is busy with.
struct Busy {
    key: String,
    number: u64,
    /// What is being written, for a write.
    secret: Option<Secret>,
    /// The entry is to go: it is being removed, or a write that is undone once it is through.
    goes: bool,
    /// The secret that was turned down, while the store is asked to remove just that.
    turned_down: Option<Secret>,
}

/// How a write ended.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Ended {
    Kept,
    /// The store didn't take it, and nothing of it is left there.
    Refused,
    /// The store didn't take it, nor say that nothing of it is left there: it may hold a part.
    Left,
    /// It was taken back too late, and the store didn't remove it again: it may still be there.
    Stayed,
}

#[derive(Default)]
struct State {
    waiting: VecDeque<Job>,
    busy: Option<Busy>,
    /// A thread is at work.
    running: bool,
    ended: Vec<(u64, String, Ended)>,
    /// Older names something newer is kept instead of now, each with whether the store let go of it.
    superseded: Vec<(String, bool)>,
}

/// What is still to be done. Asked under one lock: the thread goes on between two.
impl State {
    /// The entries still to be written, each with its newest secret.
    fn unwritten(&self) -> HashMap<String, Secret> {
        let busy = self.busy.iter().filter(|busy| !busy.goes);
        let mut unwritten: HashMap<String, Secret> = busy.filter_map(|busy| Some((busy.key.clone(), busy.secret.clone()?))).collect();
        for job in &self.waiting {
            match &job.what {
                What::Keep(secret, _) => {
                    unwritten.insert(job.key.clone(), secret.clone());
                }
                What::RemoveIf(secret, _) if unwritten.get(&job.key) != Some(secret) => {}
                What::Remove | What::RemoveIf(..) => {
                    unwritten.remove(&job.key);
                }
            }
        }
        unwritten
    }

    /// The secrets turned down that the store is still to remove, each with its entry's name.
    fn turned_down(&self) -> Vec<(String, Secret)> {
        let busy = self.busy.iter().filter_map(|busy| Some((busy.key.clone(), busy.turned_down.clone()?)));
        let waiting = self.waiting.iter().filter_map(|job| match &job.what {
            What::RemoveIf(secret, _) => Some((job.key.clone(), secret.clone())),
            What::Keep(..) | What::Remove => None,
        });
        busy.chain(waiting).collect()
    }

    /// The entries still to be removed, and not written again after that.
    fn unremoved(&self) -> HashSet<String> {
        let mut unremoved: HashSet<String> = self.busy.iter().filter(|busy| busy.goes).map(|busy| busy.key.clone()).collect();
        // (What an entry is to hold once the writes ahead are through.)
        let writing = self.busy.iter().filter(|busy| !busy.goes);
        let mut pending: HashMap<&str, &Secret> = writing.filter_map(|busy| Some((busy.key.as_str(), busy.secret.as_ref()?))).collect();
        for job in &self.waiting {
            match &job.what {
                What::Remove => {
                    pending.remove(job.key.as_str());
                    unremoved.insert(job.key.clone());
                }
                What::Keep(secret, _) => {
                    pending.insert(&job.key, secret);
                    unremoved.remove(&job.key);
                }
                // (What it removes is a sign-in that was turned down, and only while the store holds
                // that one. Where that is what waits to be written, the entry goes, and what it held
                // before with it (CodeRabbit on #3287). Else another may have come through meanwhile,
                // which a read is to bring back.)
                What::RemoveIf(secret, _) => {
                    if pending.get(job.key.as_str()) == Some(&secret) {
                        pending.remove(job.key.as_str());
                        unremoved.insert(job.key.clone());
                    }
                }
            }
        }
        unremoved
    }
}

/// What the window and the thread share.
#[derive(Default)]
pub(crate) struct Shared {
    state: Mutex<State>,
    idle: Condvar,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Wait until no thread is at work: nothing is left to do then, unless a store panicked or no thread
    /// is to be had. Gives the entries that were taken back too late and that the store didn't let go of:
    /// their names may be noted nowhere else (CodeRabbit on #3287).
    #[must_use]
    pub(crate) fn wait(&self) -> Vec<String> {
        let state = self.idle.wait_while(self.state(), |state| state.running).unwrap_or_else(PoisonError::into_inner);
        state.ended.iter().filter(|(.., ended)| *ended == Ended::Stayed).map(|(_, key, _)| key.clone()).collect()
    }

    /// [`Self::wait`] for `most` at most; whether nothing is left to do.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn wait_up_to(&self, most: Duration) -> bool {
        let state = self.idle.wait_timeout_while(self.state(), most, |state| state.running).unwrap_or_else(PoisonError::into_inner).0;
        !state.running && state.waiting.is_empty()
    }

    /// Do what is waiting, one after another, until nothing is.
    fn work(&self) {
        let _end = End(self);
        // (The owner said no to unlocking the store: the writes waiting behind that one don't each
        // ask again.)
        let mut refused = false;
        while let Some(Job { number, key, what, store }) = self.next() {
            match what {
                What::Keep(secret, old) => {
                    refused = refused && store.state() == StoreState::Shut;
                    let ended = if refused { Ended::Refused } else { keep(&*store, &key, &secret) };
                    refused |= ended != Ended::Kept;
                    if self.through(number, &key, ended) {
                        if let Some(old) = old.filter(|_| ended == Ended::Kept) {
                            let gone = store.remove(&old).is_ok();
                            self.state().superseded.push((old, gone));
                        }
                        continue;
                    }
                    // (What was removed for good may have looked for it before the store had any of it:
                    // a part that is left has its name noted here or nowhere, CodeRabbit on #3287.)
                    let gone = match ended {
                        Ended::Kept => store.remove(&key).is_ok(),
                        ended => ended == Ended::Refused,
                    };
                    let mut state = self.state();
                    state.busy = None;
                    if !gone {
                        state.ended.push((number, key, Ended::Stayed));
                    }
                }
                What::Remove => {
                    store.delete(&key);
                    self.state().busy = None;
                }
                What::RemoveIf(secret, answer) => {
                    // (Looked at before and after: it may be unlocked just between.)
                    let open = store.state() == StoreState::Open;
                    let gone = match store.read(&key) {
                        Ok(Some(held)) if held == *secret => store.remove(&key),
                        Ok(Some(_)) => Ok(()),
                        // (A store that is locked may only leave it out of what it finds, CodeRabbit
                        // on #3243.)
                        Ok(None) if open && store.state() == StoreState::Open => Ok(()),
                        Ok(None) => Err(SecretError::Refused),
                        Err(e) => Err(e),
                    };
                    let _ = answer.send(gone.map_err(|_| ()));
                    self.state().busy = None;
                }
            }
        }
    }

    fn next(&self) -> Option<Job> {
        let mut state = self.state();
        let Some(job) = state.waiting.pop_front() else {
            // (Said under the same lock: what is asked for after this starts a thread of its own.)
            state.running = false;
            return None;
        };
        let secret = if let What::Keep(secret, _) = &job.what { Some(secret.clone()) } else { None };
        let turned_down = if let What::RemoveIf(secret, _) = &job.what { Some(secret.clone()) } else { None };
        state.busy = Some(Busy { key: job.key.clone(), number: job.number, secret, goes: matches!(job.what, What::Remove), turned_down });
        Some(job)
    }

    /// The write in hand ended so. Not if it was taken back meanwhile: then it is to be undone.
    fn through(&self, number: u64, key: &str, ended: Ended) -> bool {
        let mut state = self.state();
        if state.busy.as_ref().is_some_and(|busy| busy.goes) {
            return false;
        }
        state.busy = None;
        state.ended.push((number, key.to_string(), ended));
        true
    }
}

/// The end of a thread's work, however it ends: a store that panics doesn't leave the window waiting,
/// nor the next write without a thread.
struct End<'a>(&'a Shared);

impl Drop for End<'_> {
    fn drop(&mut self) {
        // (Otherwise [`Shared::next`] has said it, and another thread may be at work already.)
        if std::thread::panicking() {
            let mut state = self.0.state();
            if let Some(busy) = state.busy.take()
                && busy.secret.is_some()
            {
                let ended = if busy.goes { Ended::Stayed } else { Ended::Left };
                state.ended.push((busy.number, busy.key, ended));
            }
            state.running = false;
        }
        self.0.idle.notify_all();
    }
}

/// Have `store` keep `secret`; whether it does, and if not, whether anything of it is left there.
fn keep(store: &dyn SecretStore, key: &str, secret: &str) -> Ended {
    let Err(e) = store.set(key, secret) else { return Ended::Kept };
    // A store error can echo its input; never put it in diagnostics. A partial store write must not
    // leave a credential that appears successfully saved.
    log::warn!("couldn't keep a sign-in in the operating system's credential store");
    // (No name is noted for what was never there. Only the write itself can say so: a store locked before
    // and after may have been open in between, CodeRabbit on #3287.)
    if store.remove(key).is_ok() || e == SecretError::Untouched { Ended::Refused } else { Ended::Left }
}

/// The last write asked for of an entry, while how it ended isn't known.
struct Latest {
    number: u64,
    /// The entry's name was noted for this: it goes again if nothing is kept under it.
    named: bool,
    /// The mailbox it was asked for is still the open one.
    here: bool,
    /// The account whose refresh token it is.
    refresh_of: Option<Id>,
}

/// The writes under way, as the window knows them.
#[derive(Default)]
pub(crate) struct SecretWrites {
    shared: Arc<Shared>,
    latest: HashMap<String, Latest>,
    number: u64,
    /// No thread is to be had.
    #[cfg(test)]
    threadless: bool,
}

impl SecretWrites {
    /// What a thread waits on for the writes to be through ([`Shared::wait`]).
    pub(crate) fn shared(&self) -> Arc<Shared> {
        self.shared.clone()
    }

    fn ask(&mut self, store: Arc<dyn SecretStore>, key: String, what: What) -> u64 {
        self.number = self.number.wrapping_add(1);
        let number = self.number;
        let mut state = self.shared.state();
        // (A write of the same entry still waiting would only be written over, or removed.)
        if !matches!(what, What::RemoveIf(..)) {
            state.waiting.retain(|job| job.key != key || !matches!(job.what, What::Keep(..)));
        }
        state.waiting.push_back(Job { number, key, what, store });
        drop(state);
        self.start();
        number
    }

    /// See to it that a thread is at work while anything is waiting; whether one is. When none is to be
    /// had, what waits goes on waiting, and is tried again with the next frame: the window never does
    /// it itself, as the store may be waiting for its owner.
    fn start(&self) -> bool {
        let mut state = self.shared.state();
        if state.waiting.is_empty() || std::mem::replace(&mut state.running, true) {
            return state.running;
        }
        drop(state);
        let shared = self.shared.clone();
        if let Err(e) = self.spawn(move || shared.work()) {
            log::debug!("couldn't start a thread for the credential store: {e}");
            self.shared.state().running = false;
            self.shared.idle.notify_all();
            return false;
        }
        true
    }

    fn spawn(&self, work: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
        #[cfg(test)]
        if self.threadless {
            return Err(std::io::Error::other("no thread is to be had"));
        }
        std::thread::Builder::new().name("secret-write".into()).spawn(work).map(drop)
    }

    /// Have `store` forget `secret`, if that is still what it holds under `key`; answers when it has.
    pub(crate) fn remove_if(&mut self, store: Arc<dyn SecretStore>, key: String, secret: Secret) -> mpsc::Receiver<Result<(), ()>> {
        let (send, receive) = mpsc::channel();
        self.ask(store, key, What::RemoveIf(secret, send));
        receive
    }

    /// These entries are being removed: what is still to be written to them isn't, and what is being
    /// written now is removed again once it is. All of them for `None`. Gives the names noted for a
    /// write that was never begun.
    fn take_back(&mut self, keys: Option<&HashSet<&String>>) -> Vec<String> {
        let gone = |key: &String| keys.is_none_or(|keys| keys.contains(key));
        let mut state = self.shared.state();
        let (back, waiting): (VecDeque<_>, _) =
            std::mem::take(&mut state.waiting).into_iter().partition(|job| gone(&job.key) && matches!(job.what, What::Keep(..)));
        state.waiting = waiting;
        let busy = state.busy.as_mut().filter(|busy| gone(&busy.key)).map(|busy| {
            busy.goes = true;
            busy.key.clone()
        });
        // (An earlier write of the same entry the window hasn't heard the end of: it may be there.)
        let ended: HashSet<String> = state.ended.iter().filter(|(.., ended)| *ended != Ended::Refused).map(|(_, key, _)| key.clone()).collect();
        drop(state);
        let named = |key: &String| self.latest.get(key).is_some_and(|latest| latest.named);
        let never = back.into_iter().map(|job| job.key).filter(|key| busy.as_ref() != Some(key) && !ended.contains(key) && named(key)).collect();
        self.latest.retain(|key, _| !gone(key));
        never
    }

    /// Another mailbox is open: what becomes of the writes no longer changes what is in memory.
    pub(crate) fn mailbox_replaced(&mut self) {
        for latest in self.latest.values_mut() {
            latest.here = false;
        }
    }
}

#[cfg(test)]
#[path = "secret_write_tests.rs"]
pub(crate) mod tests;

impl MailApp {
    /// Have the credential store keep `secret` under `key`, and have it at hand for the session now.
    /// `refresh_of`: the account whose refresh token it is. The caller has seen to it that the owner
    /// lets sign-ins be remembered. `old`: the name an earlier version kept it under, which ends once
    /// this is written.
    pub(crate) fn keep_in_store(&mut self, key: String, secret: &str, old: Option<String>, refresh_of: Option<Id>) {
        let Some(store) = self.services.secrets.clone() else { return };
        self.secret_cache.insert(key.clone(), secret.into());
        // (A read of the store under way may bring the one from before.)
        if self.secret_read.is_some() {
            self.read_forgotten.insert(key.clone(), Overtaken::Written);
        }
        let noted = self.ui.remembered_keys.len();
        self.index_secret_key(key.clone());
        let named = self.ui.remembered_keys.len() > noted || self.secret_writes.latest.get(&key).is_some_and(|latest| latest.named);
        let old = old.filter(|name| !self.ui.old_names_ended.contains(&crate::unconfirmed::digest(name.as_bytes())));
        let number = self.secret_writes.ask(store, key.clone(), What::Keep(secret.into(), old));
        self.secret_writes.latest.insert(key, Latest { number, named, here: true, refresh_of });
    }

    /// Have the credential store remove what it keeps under `key`, after what was asked of it before.
    pub(crate) fn remove_from_store(&mut self, key: String) {
        self.secret_cache.remove(&key);
        let Some(store) = self.services.secrets.clone() else { return };
        // (A read of the store under way may bring it all the same.)
        self.read_overtaken([&key], Overtaken::Gone);
        self.secret_writes.latest.remove(&key);
        self.secret_writes.ask(store, key, What::Remove);
    }

    /// Have the credential store forget `secret` under `key`, and only while it still holds exactly
    /// that: a sign-in that came through meanwhile keeps its own. What is held in memory for it goes
    /// with it. Whether the store had it isn't followed up — a removal of a turned-down sign-in is
    /// what #1556's [`MailApp::ews_password_refused`] does outright, and a store that can't say it
    /// forgot is left to say so itself.
    pub(crate) fn forget_kept_secret(&mut self, key: String, secret: &str) {
        if self.secret_cache.get(&key).is_some_and(|kept| **kept == *secret) {
            self.secret_cache.remove(&key);
        }
        let Some(store) = self.services.secrets.clone() else { return };
        // (A read of the store under way may bring it all the same.)
        if self.secret_read.is_some() {
            self.read_turned_down.push((key.clone(), secret.into()));
        }
        self.secret_writes.remove_if(store, key, secret.into());
    }

    /// These entries are about to be removed (all of them for `None`): no write brings one back
    /// ([`SecretWrites::take_back`]), and a name noted for one that was never begun isn't noted.
    pub(crate) fn take_back_writes(&mut self, keys: Option<&[String]>) {
        let never = self.secret_writes.take_back(keys.map(|keys| keys.iter().collect()).as_ref());
        self.ui.remembered_keys.retain(|key| !never.contains(key));
    }

    /// The store is about to be read for `keys`: what is still to be written to it is the newer, and
    /// at hand from here on. Gives the names of those.
    pub(crate) fn take_unwritten(&mut self, keys: &HashSet<String>) -> Vec<String> {
        let unwritten = self.secret_writes.shared.state().unwritten();
        self.at_hand(unwritten, keys)
    }

    /// Have what is still to be written at hand, of `keys`. Gives their names.
    fn at_hand(&mut self, unwritten: HashMap<String, Secret>, keys: &HashSet<String>) -> Vec<String> {
        let unwritten = unwritten.into_iter().filter(|(key, _)| keys.contains(key));
        unwritten
            .map(|(key, secret)| {
                self.secret_cache.entry(key.clone()).or_insert(secret);
                key
            })
            .collect()
    }

    /// The store is about to be read for `keys`: what the read may bring that is out of date by then,
    /// as it is still to be written or removed ([`Self::take_unwritten`]). Asked before the read
    /// begins: what is done after that, the read may have missed.
    pub(crate) fn overtaken_before_read(&mut self, keys: &HashSet<String>) -> HashMap<String, Overtaken> {
        // (All as of one moment: between two, the thread may have written again what was turned
        // down, and the read's own copy of it would be taken for the refused one.)
        let (turned_down, unwritten, unremoved) = {
            let state = self.secret_writes.shared.state();
            (state.turned_down(), state.unwritten(), state.unremoved())
        };
        // (A secret turned down goes by its value: the entry may hold another by now, which the
        // read is to bring.)
        self.read_turned_down = turned_down;
        let written = self.at_hand(unwritten, keys).into_iter().map(|key| (key, Overtaken::Written));
        let gone = unremoved.into_iter().filter(|key| keys.contains(key)).map(|key| (key, Overtaken::Gone));
        gone.chain(written).collect()
    }

    /// Once a frame: how the writes ended.
    pub(crate) fn poll_secret_writes(&mut self) {
        // (After a store that panicked, or while no thread was to be had.)
        self.secret_writes.start();
        // (Removing all data goes by them itself: [`Shared::wait`].)
        if self.data_removed {
            return;
        }
        let superseded = std::mem::take(&mut self.secret_writes.shared.state().superseded);
        for (old, gone) in superseded {
            self.end_old_names([old.clone()]);
            if gone {
                self.ui.remembered_keys.retain(|key| *key != old);
            }
        }
        let ended = std::mem::take(&mut self.secret_writes.shared.state().ended);
        for (number, key, ended) in ended {
            if ended == Ended::Stayed {
                // (For Remove all data to find. No newer write takes the name along: it is this one's now.)
                if let Some(latest) = self.secret_writes.latest.get_mut(&key) {
                    latest.named = false;
                }
                self.index_secret_key(key);
                continue;
            }
            let Some(latest) = self.secret_writes.latest.get_mut(&key) else { continue };
            if latest.number != number {
                // (A newer one is on its way. This one's entry is there.)
                latest.named &= ended == Ended::Refused;
                continue;
            }
            let Some(latest) = self.secret_writes.latest.remove(&key) else { continue };
            if ended == Ended::Kept {
                continue;
            }
            // (The name of what may be there in part stays, for Remove all data to find.)
            if latest.named && ended == Ended::Refused {
                self.ui.remembered_keys.retain(|named| *named != key);
            }
            if !latest.here {
                continue;
            }
            // The sign-in is still good for this session: kept in memory, as it is when the owner
            // doesn't let MailCraft remember it, so Send/Receive goes on by itself (#2328). The new
            // refresh token, not the one the store had: that may be spent.
            let secret = self.secret_cache.remove(&key);
            let still = |account: &Id| self.session.mailbox.account(*account).is_some_and(|a| Self::secret_key("refresh", a) == key);
            if let (Some(account), Some(secret)) = (latest.refresh_of.filter(still), secret) {
                self.tokens.entry(account).or_default().refresh = secret;
                // (Trouble with the store itself is told of by [`Self::check_secret_store`].)
                if self.secrets_trouble.is_none() {
                    self.status(tl!("The renewed sign-in could not be saved. It is kept for this session only."));
                }
            }
        }
    }

    /// Whether anything is still to be written to the credential store, or removed from it. (The
    /// passwords of calendar and contacts servers are removed on threads of their own.)
    pub fn writes_sign_ins(&self) -> bool {
        if !self.dav_forget_queue.is_empty() || !self.dav_forgetting.is_empty() {
            return true;
        }
        let state = self.secret_writes.shared.state();
        state.running || !state.waiting.is_empty()
    }

    /// The window is going away: wait a moment for what is still to be written to the credential
    /// store. A sign-in that isn't written by then is asked for again at the next start; a refused one
    /// that isn't removed by then stays in the store, and the next start uses it as any other. Gives whether the names noted in the settings
    /// changed over it, so that they are to be saved again.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn finish_secret_writes(&mut self) -> bool {
        if self.data_removed {
            return false;
        }
        let begun = Instant::now();
        while !self.secret_writes.shared.wait_up_to(AT_EXIT.saturating_sub(begun.elapsed())) {
            // (A store that panicked leaves the rest to a new thread, for what is left of the time.)
            if begun.elapsed() >= AT_EXIT || !self.secret_writes.start() {
                log::warn!("closing without waiting any longer for the credential store: it may lack a sign-in, or keep a refused one");
                break;
            }
        }
        let noted = (self.ui.remembered_keys.clone(), self.ui.old_names_ended.clone());
        self.poll_secret_writes();
        (&self.ui.remembered_keys, &self.ui.old_names_ended) != (&noted.0, &noted.1)
    }
}
