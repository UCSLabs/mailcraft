// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Reading the remembered sign-ins off the window's thread (#613).
//!
//! The system's credential store may be locked: asking it then puts its unlock prompt in front of
//! the owner, and the call waits until the prompt is answered (the macOS keychain, GNOME Keyring,
//! KWallet). On the window's own thread that is a window that can't be clicked, scrolled or
//! closed, and a Cancel brings the prompt straight back because the next check asks again.
//!
//! So the window never calls [`SecretStore::get`]. When the mailbox opens, one background thread
//! reads what is remembered for its accounts, and the answers are kept in memory
//! (`MailApp::secret_cache`: what was found; no entry is a miss, a refusal or an answer still to
//! come, which all mean "not ready to sync quietly"). The store is asked again only when the
//! owner acts: Send/Receive is held until it has answered ([`MailApp::hold_for_secrets`]), and a
//! secret written this session goes into the answers as it is written.
//!
//! An IMAP account's secret that 0.19 filed under a name that doesn't say the user is found by the
//! same thread, each time nothing is under the account's own name, unless that old name has ended
//! (`ui.old_names_ended`); so are, once, those from before the names were bound to servers
//! (`ui.sign_ins_bound`). What is found goes to the account's own name.

use std::sync::mpsc;

use serde_json::Value;

use super::{Id, MailApp, SecretStore, StoreTrouble};
use crate::unconfirmed::digest;

/// How many names may be written down as ended; beyond it all of them are.
const MAX_ENDED: usize = 4_000;

/// What one background read of the store brought back.
#[derive(Default)]
pub(crate) struct SecretRead {
    /// Each key asked for, with what the account signs in with (nothing when it isn't there or the
    /// store refused).
    pub(crate) answers: Vec<(String, Option<String>)>,
    /// The new names of secrets moved from an old name, with that one.
    pub(crate) moved: Vec<(String, String)>,
    /// The old names nothing is kept under any more.
    pub(crate) left: Vec<String>,
    /// Whether the move from the oldest names was part of it.
    pub(crate) migrated: bool,
    /// Why the store couldn't be used, when it said.
    pub(crate) trouble: Option<StoreTrouble>,
}

/// One key to read, and the old names to look under when nothing is kept under it, the newest first.
struct Ask {
    key: String,
    old: Vec<String>,
}

/// The reading itself; runs on a thread of its own, and may wait on the store for a long time.
/// `forget`: keys under which nothing is to be kept, removed unread first.
fn read(store: &dyn SecretStore, asks: Vec<Ask>, forget: Vec<String>, migrated: bool) -> SecretRead {
    for key in forget {
        store.delete(&key);
    }
    let mut read = SecretRead { migrated, ..SecretRead::default() };
    for Ask { key, old } in asks {
        let mut answer = None;
        for name in std::iter::once(&key).chain(&old) {
            // (A read that failed says nothing: no older one is taken for it, and it is tried again.)
            let Ok(found) = store.read(name) else { break };
            let Some(mut secret) = found.filter(|s| !s.is_empty()) else { continue };
            // (Written over nothing newer: a part of the store that is shut may hold it, or it was
            // shut when it was asked and has been opened since.)
            let writable = *name != key && key.len() <= crate::MAX_SECRET_NAME;
            let open = writable && store.state() == crate::StoreState::Open;
            let now = open.then(|| store.read(&key));
            if let Some(Ok(Some(newer))) = now {
                secret = newer;
            } else if let Some(Ok(None)) = now {
                if store.set(&key, &secret).is_ok() {
                    read.moved.push((key.clone(), name.clone()));
                    if store.remove(name).is_ok() {
                        read.left.push(name.clone());
                    }
                } else {
                    // (The store may echo the credential in its error; and part of it may be written.)
                    store.delete(&key);
                    log::warn!("couldn't move a remembered sign-in to the operating system's credential store");
                }
            }
            answer = Some(secret);
            break;
        }
        read.answers.push((key, answer));
    }
    read.trouble = store.take_trouble();
    read
}

impl MailApp {
    /// Start reading the store for this mailbox's accounts, unless a read is under way.
    /// `migrate`: move secrets kept under their old names first.
    pub(crate) fn start_secret_read(&mut self, migrate: bool) {
        // (Nothing is read for a mailbox whose servers nobody has confirmed: one from a file, or
        // one where two accounts have the same address, AU3-03.)
        if self.secret_read.is_some() || self.unconfirmed {
            return;
        }
        let Some(store) = self.services.secrets.clone() else { return };
        // (Two accounts that could have made one old entry: it is neither's.)
        let mut made_by = std::collections::HashMap::<String, usize>::new();
        for old in self.session.mailbox.each_account().filter_map(|a| mailcraft_host::secrets::nameless_secret_key("password", a)) {
            let made_by = made_by.entry(old).or_default();
            *made_by = made_by.saturating_add(1);
        }
        let own = self.opened_own_mailbox();
        let mut asks: Vec<Ask> = self
            .session
            .mailbox
            .accounts
            .iter()
            // (A JMAP account's secret is held in memory alone, M6: nothing is read for it, and no
            // password kept under an old name moves to it.)
            .filter(|a| a.kind != mailcraft_model::AccountKind::Jmap)
            .filter(|a| a.goa.is_none())
            .flat_map(|a| {
                // The outgoing server's own password is read only where the account has one
                // (#1089): an account without it never asks the store for a name it can't have.
                let kinds: &[&str] = if a.outgoing_own_sign_in { &["password", "refresh", "smtp"] } else { &["password", "refresh"] };
                kinds.iter().map(|kind| {
                    let kind = *kind;
                    let key = Self::secret_key(kind, a);
                    // (Only in the owner's own mailbox: a file's account is the owner's by nobody's word.)
                    let nameless = mailcraft_host::secrets::nameless_secret_key(kind, a);
                    let alone = mailcraft_host::secrets::nameless_secret_key("password", a).is_none_or(|old| made_by.get(&old) == Some(&1));
                    let lives = own && alone && nameless.as_ref().is_none_or(|old| self.old_name_lives(old));
                    // (An Exchange server account is newer than the old names: nothing moves to it;
                    // nor to either of two accounts with one address: the old name doesn't say
                    // whose it was, AU3-03.)
                    let legacy = (migrate && kind != "smtp" && !self.address_shared(&a.email))
                        .then(|| mailcraft_host::secrets::legacy_secret_key_for(kind, a))
                        .flatten();
                    Ask { key, old: nameless.into_iter().chain(legacy).filter(|_| lives).collect() }
                })
            })
            .collect();
        // The client secret of an account that signs in with an own identity provider and has one.
        let clients = self
            .session
            .mailbox
            .accounts
            .iter()
            .filter(|a| a.goa.is_none())
            .filter(|a| a.oauth.as_ref().is_some_and(|o| o.has_secret && o.provider == mailcraft_model::OAuthProvider::Custom));
        asks.extend(clients.map(|a| Ask { key: Self::secret_key(mailcraft_host::secrets::OAUTH_CLIENT, a), old: Vec::new() }));
        // What an earlier version filed under a JMAP account's names (a password moved there from
        // its old name, before the filter above) is removed unread, so that none of it stays.
        let forget: Vec<String> = self
            .session
            .mailbox
            .accounts
            .iter()
            .filter(|a| a.kind == mailcraft_model::AccountKind::Jmap)
            .flat_map(|a| ["password", "refresh", "smtp"].map(|kind| Self::secret_key(kind, a)))
            .collect();
        // The addresses of the calendars subscribed to, which may hold a secret (#209): kept like a password.
        let subscribed = self
            .session
            .mailbox
            .calendars
            .iter()
            .filter_map(|c| c.subscription.as_ref().map(|sub| (c.id, sub)))
            .take(mailcraft_model::subscription::MAX_SUBSCRIBED);
        asks.extend(subscribed.map(|(id, sub)| Ask { key: sub.secret_name(id), old: Vec::new() }));
        let (send, receive) = mpsc::channel();
        let job = std::thread::Builder::new().name("secret-read".into()).spawn(move || {
            let _ = send.send(read(&*store, asks, forget, migrate));
        });
        match job {
            Ok(_) => self.secret_read = Some((self.session.openings(), receive)),
            Err(e) => log::warn!("couldn't start reading the credential store: {e}"),
        }
    }

    /// Nothing kept under these names from before an IMAP account's said the user is used any more:
    /// the account they were for is another now, or gone, or has a newer entry. Written down, since
    /// the store may not let go of them. Gives whether any of them wasn't yet.
    pub(crate) fn end_old_names(&mut self, names: impl IntoIterator<Item = String>) -> bool {
        let before = self.ui.old_names_ended.len();
        if self.services.secrets.is_some() {
            for name in names.into_iter().map(|name| digest(name.as_bytes())) {
                if self.ui.old_names_ended.len() < MAX_ENDED && !self.ui.old_names_ended.contains(&name) {
                    self.ui.old_names_ended.push(name);
                }
            }
        }
        self.ui.old_names_ended.len() > before
    }

    /// Whether what is kept under this old name may be used. (Not when that can't be known: the
    /// settings that say so can't be read, or say as much as they can hold.)
    fn old_name_lives(&self, name: &str) -> bool {
        let ended = &self.ui.old_names_ended;
        self.settings_unread.is_none() && !self.has_sealed_settings() && ended.len() < MAX_ENDED && !ended.contains(&digest(name.as_bytes()))
    }

    /// Once a frame: take in what the read brought, and start the read for a mailbox that has
    /// not had one (and again when remembering is switched on).
    pub(crate) fn secrets_tick(&mut self) {
        self.poll_dav_forgetting();
        self.poll_secret_read();
        // (The settings say which old names have ended: once they are read, or can't be.)
        let waits = self.settings_awaited();
        if self.secret_read.is_some() || self.data_removed || self.unconfirmed || self.services.secrets.is_none() || waits {
            return;
        }
        let (opening, remember) = (self.session.openings(), self.ui.remember_sign_in);
        // The mailbox the window started with: secrets kept the old way are filed under its servers.
        let migrate = opening == 0 && !self.ui.sign_ins_bound;
        if (remember || migrate) && self.secrets_asked != Some((opening, remember)) {
            self.secrets_asked = Some((opening, remember));
            self.start_secret_read(migrate);
        } else if !self.sync_after_secrets.is_empty() {
            // (Held for the settings, which are here now.)
            self.start_secret_read(false);
        }
    }

    pub(crate) fn poll_secret_read(&mut self) {
        let Some((opening, receive)) = &self.secret_read else { return };
        let opening = *opening;
        let brought = match receive.try_recv() {
            Ok(read) => Some(read),
            Err(mpsc::TryRecvError::Empty) => return,
            // The thread ended without an answer (the store panicked): nothing was found.
            Err(mpsc::TryRecvError::Disconnected) => None,
        };
        self.secret_read = None;
        let forgotten = std::mem::take(&mut self.read_forgotten);
        // What was moved is moved, whichever mailbox is open.
        for (key, old) in brought.iter().flat_map(|brought| &brought.moved) {
            // (Written or forgotten here while the read was out: that holds, in the store too.)
            if let (Some(became), Some(store)) = (forgotten.get(key), &self.services.secrets) {
                let newer = self.secret_cache.get(key).filter(|_| *became == crate::Overtaken::Written);
                if newer.is_none_or(|newer| store.set(key, newer).is_err()) {
                    store.delete(key);
                }
            }
            self.index_secret_key(key.clone());
            self.end_old_names([old.clone()]);
        }
        self.ui.remembered_keys.retain(|key| brought.as_ref().is_none_or(|brought| !brought.left.contains(key)));
        // A mailbox took the place of the one it was started for: its accounts are not these.
        if opening == self.session.openings()
            && let Some(brought) = brought
        {
            // (A calendar and contacts server's password is read where it is used. One that a read
            // brings anyway, started before its settings changed, is let go if no account's
            // settings give that name, as a password of the servers' own, any more.)
            let dav_now = self.dav_own_secret_keys();
            let asked = !brought.answers.is_empty();
            for (key, secret) in brought.answers {
                let stale = key.starts_with(mailcraft_host::secrets::DAV_PASSWORD) && !dav_now.contains(&key);
                if let Some(secret) = secret.filter(|_| !stale) {
                    // Noted, as one written here is, so that Remove all data finds it whichever
                    // mailbox is open then (AU3-18).
                    // (Forgotten since: gone, or kept by the store and then noted alone.)
                    let overtaken = forgotten.get(&key);
                    // (A longer name has nothing in the store: this came from the old one.)
                    if matches!(overtaken, None | Some(crate::Overtaken::Stayed)) && key.len() <= crate::MAX_SECRET_NAME {
                        self.index_secret_key(key.clone());
                    }
                    if overtaken.is_none() {
                        self.secret_cache.insert(key, secret.into());
                    }
                }
            }
            if brought.migrated {
                self.ui.sign_ins_bound = true;
            }
            if let Some(trouble) = brought.trouble {
                self.note_secret_trouble(trouble);
            } else if asked {
                // (The store answers: what it said before is over.)
                self.secrets_trouble = None;
            }
        }
        // The Send/Receive the owner pressed while it was out goes on, with the answer in.
        // (One that has to ask the owner for a password isn't asked over by the next: the accounts of
        // those after it wait in line until it has its answer, CodeRabbit on #1270.)
        let asks = |said: &Value| matches!(said.get("pending").and_then(Value::as_str), Some("password" | "outgoingPassword"));
        let mut asking: Option<Vec<Id>> = None;
        let mut in_line: Vec<Id> = Vec::new();
        let held = std::mem::take(&mut self.sync_after_secrets);
        // (What was typed goes to no other address or server than the account's it was asked for: a
        // run whose account changed since doesn't start, and a listing it would have read fails.)
        let mut held: Vec<Value> = held
            .into_iter()
            .filter_map(|(p, asked_for)| {
                let account = mailcraft_engine::p::u64(&p, "smtpAccount").or_else(|| mailcraft_engine::p::u64(&p, "account")).unwrap_or_default();
                if p.get("smtpPassword").is_some() && !self.still_asked_for(account, asked_for.as_deref()) {
                    self.status(crate::of_the_mailbox::changed_since());
                    self.held_run_stopped(&p);
                    return None;
                }
                Some(p)
            })
            .collect();
        // (The outgoing server's password one came with is its account's from here on, also when the run
        // is put in line, which only knows accounts, or can't start: CodeRabbit on #3287. Behind Work
        // Offline it stays in the request: the gate `start_sync` first refuses every run at is the same
        // one credential install waits behind — a replay that can't send anything doesn't replace the
        // password a later admitted run signs in with (CodeRabbit on #1270).)
        if !self.offline() {
            for p in &mut held {
                if let Some(account) = p.get("smtpAccount").and_then(Value::as_u64) {
                    self.take_typed_passwords(account, p);
                    p.as_object_mut().and_then(|p| p.remove("smtpPassword"));
                }
            }
        }
        for mut p in held {
            if let Some(asked_for) = &asking {
                in_line.extend(self.accounts_of_run(&p).into_iter().filter(|account| !asked_for.contains(account)));
                continue;
            }
            if let Some(object) = p.as_object_mut() {
                object.insert("secretsAsked".into(), Value::Bool(true));
            }
            match self.start_sync(&p) {
                Ok(said) if asks(&said) => asking = Some(self.accounts_of_run(&p)),
                Ok(_) => {}
                Err(e) => {
                    in_line.extend(self.browses_without_a_run(&p));
                    self.status(e);
                }
            }
        }
        self.first_in_line(&in_line, false);
    }

    /// Whether the store could still say something about what the account needs to sign in that
    /// this session doesn't have: remembered sign-ins are on, and neither memory nor the answers
    /// so far hold its secret.
    pub(crate) fn store_may_know(&self, account: Id) -> bool {
        if !self.ui.remember_sign_in || self.services.secrets.is_none() {
            return false;
        }
        let account = self.session.mailbox.owner_of(account).map_or(account, |owner| owner.id);
        let Some(a) = self.session.mailbox.account(account) else { return false };
        // (A JMAP account's secret is never with the store; an Exchange server account's is, under
        // the name that holds its server's address and its user name, #252.)
        if a.kind == mailcraft_model::AccountKind::Jmap || a.goa.is_some() {
            return false;
        }
        if let Some(oauth) = &a.oauth {
            let kept = self.tokens.get(&account).or(self.graph_tokens.get(&account)).is_some_and(|t| !t.refresh.is_empty());
            // An own provider's client secret is asked for too: a refresh token alone can't be used.
            let client_missing = oauth.provider == mailcraft_model::OAuthProvider::Custom
                && oauth.has_secret
                && !self.client_secrets.contains_key(&account)
                && !self.secret_cache.contains_key(&Self::secret_key(mailcraft_host::secrets::OAUTH_CLIENT, a));
            client_missing || !kept && !self.secret_cache.contains_key(&Self::secret_key("refresh", a))
        } else {
            !self.passwords.contains_key(&account) && !self.secret_cache.contains_key(&Self::secret_key("password", a))
        }
    }

    /// The outgoing server's password of `account` was typed, or that server is another one now: the one a
    /// held run came with isn't its password any more (CodeRabbit on #3184 and #1270).
    pub(crate) fn held_outgoing_password_is_old(&mut self, account: Id) {
        let of_it = |p: &&mut Value| p.get("smtpAccount").and_then(Value::as_u64) == Some(account);
        for p in self.sync_after_secrets.iter_mut().map(|(p, _)| p).filter(of_it) {
            p.as_object_mut().and_then(|p| p.remove("smtpPassword"));
        }
    }

    /// The accounts a Send/Receive asked for with `p` is of: the one it names, or all of them.
    pub(crate) fn accounts_of_run(&self, p: &Value) -> Vec<Id> {
        p.get("account").and_then(Value::as_u64).map_or_else(|| self.server_accounts(), |account| vec![account])
    }

    /// The accounts of the Send/Receive asked for with `p` whose public folders are still asked for
    /// and that no run under way reads.
    pub(crate) fn browses_without_a_run(&self, p: &Value) -> Vec<Id> {
        let waits =
            |account: &Id| self.session.public_folders.get(account).is_some_and(|listing| listing.asked) && !self.public_listing_reading(*account);
        self.accounts_of_run(p).into_iter().filter(waits).collect()
    }

    /// The Send/Receive asked for with `p` couldn't start after all: accounts whose public folders are
    /// still asked for get a turn in line, or nothing would read them (CodeRabbit on #1270).
    pub(crate) fn browse_keeps_its_turn(&mut self, p: &Value) {
        let quiet = p.get("quiet").and_then(Value::as_bool).unwrap_or(false);
        self.first_in_line(&self.browses_without_a_run(p), quiet);
    }

    /// Put `accounts` first in line, in their order. One that already waits moves up with them; a turn
    /// the owner asked for stays his.
    fn first_in_line(&mut self, accounts: &[Id], quiet: bool) {
        if self.data_removed {
            return;
        }
        // (Each goes to the front, so the last one there is first: from the end. One named twice counts
        // where it is named first.)
        let line = &mut self.session.driver.round.queue;
        for (at, account) in accounts.iter().enumerate().rev() {
            if !accounts.iter().take(at).any(|earlier| earlier == account) {
                let waited = line.iter().position(|(there, _)| there == account).and_then(|there| line.remove(there));
                line.push_front((*account, waited.is_none_or(|(_, unasked)| unasked) && quiet));
            }
        }
    }

    /// Send/Receive started by the owner: when the store might know a sign-in nothing here has,
    /// ask it again (this is the owner's act: a locked store may ask to be unlocked) and hold the
    /// run until it has answered. Gives whether the run was held.
    pub(crate) fn hold_for_secrets(&mut self, p: &Value) -> bool {
        if p.get("secretsAsked").and_then(Value::as_bool).unwrap_or(false) || p.get("password").is_some() {
            return false;
        }
        if !self.accounts_of_run(p).into_iter().any(|a| self.store_may_know(a)) {
            return false;
        }
        // (The settings say which old names may be looked at: `secrets_tick` reads once they are here.)
        let waits = self.settings_awaited();
        if !waits {
            self.start_secret_read(false);
        }
        // (Few: a button pressed again and again holds one run, not a queue of them.)
        if !waits && self.secret_read.is_none() || self.sync_after_secrets.len() >= 4 {
            return false;
        }
        // (The outgoing server's password it came with is of the account it starts with, settled now: by
        // the time the store answers another may be the first, CodeRabbit on #1270.)
        let mut held = p.clone();
        let first = self.accounts_of_run(p).first().copied();
        if let (Some(held), Some(account)) = (held.as_object_mut(), first) {
            held.insert("smtpAccount".into(), account.into());
        }
        // (The account as it is now: what was typed is sent to it only as it was asked for.)
        let of = mailcraft_engine::p::u64(p, "account").or(first.filter(|_| p.get("smtpPassword").is_some()));
        let asked_for = of.and_then(|a| self.session.mailbox.account(a)).cloned().map(Box::new);
        self.sync_after_secrets.push((held, asked_for));
        true
    }
}
