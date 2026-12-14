// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Keeping an account's calendars from a CalDAV server current, by itself (#209, spec C9): the
//! window asks the engine what to read (`sync.davRequest`), hands the host one job
//! ([`Services::dav`](crate::Services::dav)), and takes in what it brought (`sync.applyDav`). One
//! job at a time, never in the mail run, after the answer or the wait the server asked for.
//!
//! **Passwords.** The job is handed the password of each origin of the account's homes, resolved
//! here and nowhere else (`MailApp::dav_password_from`): the one held for that origin in this session,
//! else the one the credential store gave for it, else, only when the owner didn't give these
//! servers a password of their own and the origin is one the settings name
//! ([`mailcraft_model::DavServer::may_use_mail_password`]), the account's mail password. The host
//! sends one only in answer to that origin's own challenge. A password that was accepted is held
//! for the session under its origin, unless a forget is pending for its name
//! ([`MailApp::dav_forget_pending`]), and kept in the credential store when the owner lets
//! sign-ins be remembered (`MailApp::remember_dav_password`, `dav_secret_read.rs`). A password
//! the server refused is not kept to compare with: only a keyed hash of it, with the settings it
//! was sent under, so that the same password under the same settings is not sent again (a
//! lockout) and a password or user name put right is.
//!
//! **Trouble** holds up only the account that has it, with a back-off that grows to fifteen
//! minutes; a run that stopped at its own limits is not trouble (it goes on at the next run). The
//! owner is told of trouble once for each account and kind, naming the account as the folder pane
//! does and nothing of the server.
//!
//! Switched off ([`mailcraft_engine::Session::dav_enabled`]) it does nothing.

use std::collections::HashMap;
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::sync::mpsc::Receiver;

use mailcraft_model::{DavAsk, DavDownload, DavProblem, DavUpload, DavUploaded, Id};
use serde_json::{Value, json};

use crate::{MailApp, now_ms};

/// How long between two jobs when all is well, and the longest wait after trouble (milliseconds).
const EVERY: f64 = 60_000.0;
const LONGEST: f64 = 900_000.0;
/// How long until the next job while an account has more than one run brings (milliseconds), and
/// for how many such runs in a row: what an account's calendars hold here at most comes in fewer,
/// and a server that has something new every time is then read in its turn.
const SOON: f64 = 5_000.0;
const MOST_SOON: u32 = 100;
/// How long a server that refused the passwords it was given is left alone (milliseconds), unless
/// the account has others by then.
const REFUSED_FOR: f64 = 4.0 * 3_600_000.0;

/// How long an account that came to trouble `failing` times in a row is left alone, when its
/// server asked for `wait` (milliseconds).
pub(crate) fn backoff(failing: u32, wait: f64) -> f64 {
    wait.max((EVERY * 2f64.powi(i32::try_from(failing).unwrap_or(10).min(10))).min(LONGEST))
}

/// What the host is to do: ask the server of one account, with these passwords (by origin).
pub struct DavJob {
    pub ask: DavAsk,
    /// The passwords the account has for its origins, which the host sends only in answer to that
    /// origin's own challenge.
    pub passwords: HashMap<String, String>,
}

/// Shows nothing of the asking and no password.
impl std::fmt::Debug for DavJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DavJob").field("passwords", &self.passwords.len()).finish()
    }
}

/// What the host read.
#[derive(Debug)]
pub struct DavDone {
    pub download: DavDownload,
}

/// What the host is to upload: local calendar and contacts changes for one account, with its
/// passwords by origin.
pub struct DavPushJob {
    pub upload: DavUpload,
    /// The passwords the account has for its origins, which the host sends only in answer to that
    /// origin's own challenge.
    pub passwords: HashMap<String, String>,
}

/// Shows nothing of the changes and no password.
impl std::fmt::Debug for DavPushJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DavPushJob").field("passwords", &self.passwords.len()).finish()
    }
}

/// What the host uploaded.
#[derive(Debug)]
pub struct DavPushDone {
    pub uploaded: DavUploaded,
}

/// What the window remembers of the job.
#[derive(Default)]
pub(crate) struct DavSync {
    opening: u64,
    /// The download job in flight: its account, and the answer to come.
    job: Option<(Id, Receiver<DavDone>)>,
    /// The upload job in flight: its account, and the answer to come.
    push_job: Option<(Id, Receiver<DavPushDone>)>,
    /// Alternates upload and download turns so neither starves the other when both have work.
    pub(crate) push_last: bool,
    /// Last account for which an upload job was started, so a failing account doesn't starve others.
    push_last_account: Option<Id>,
    /// When the next job may start (milliseconds), whichever account it is for.
    pub(crate) next: f64,
    /// While an account has more to come (of its calendars, or of its contacts), jobs for that come
    /// before the next that any account may have: when that one is due. (`next` at 0, for what the owner just set, is for any.)
    pub(crate) turn: f64,
    /// For each account: jobs in a row that came to trouble, and when it may be asked again
    /// (milliseconds). One account's trouble holds up that account alone.
    pub(crate) trouble: HashMap<Id, (u32, f64)>,
    /// What the job in flight was given, by origin: the password, and whether it is the account's
    /// mail password (which is looked up at every job and never held).
    sent: HashMap<String, (String, bool)>,
    /// For each account whose server refused the passwords it was given: a keyed hash of them with
    /// the settings they were sent under ([`DavSync::mark`]), and when. The account is left alone
    /// (nothing is sent again, so no lockout) until it has other passwords or settings, or for
    /// [`REFUSED_FOR`].
    pub(crate) refused: HashMap<Id, (u64, f64)>,
    /// For each account whose last job (of its contacts, when `true`) needed a password it wasn't
    /// given: such a hash of what it was given. Its back-off ends as soon as the account has other
    /// passwords.
    needed: HashMap<(Id, bool), u64>,
    /// For each account whose last job (of its contacts, when `true`) brought something and stopped
    /// at its limits: how many in a row did.
    more: HashMap<(Id, bool), u32>,
    /// The key of those hashes: this window's own, never written anywhere.
    key: RandomState,
    /// The settings the job in flight was asked under ([`mailcraft_model::DavServer::identity`]).
    sent_under: String,
    /// Whether the account's servers had a password of their own when the job in flight was
    /// asked: one that comes back under the other rule says nothing of what to hold.
    sent_own: bool,
    /// The generation of the account's settings the job in flight was asked under: a job whose
    /// thread died answers with it.
    sent_generation: u64,
    /// The generation of each account's settings ([`mailcraft_engine::Session::dav_generation`])
    /// the back-off is for, and whether its servers had a password of their own, to see them change.
    settings: HashMap<Id, (u64, bool)>,
    /// The trouble each account was last told to the owner for, so that it is said once.
    pub(crate) shown: HashMap<Id, DavProblem>,
    /// Whether each account's servers have a password of their own, to see it change.
    separate: HashMap<Id, bool>,
    /// The accounts the owner was told are full ([`DavProblem::Full`]), with the generation of
    /// their settings then: said once while runs keep finding it so, again after a run that
    /// didn't or once the settings were put away or changed.
    pub(crate) full_said: HashMap<Id, u64>,
    /// The contacts' turn (`dav_contacts_job.rs`).
    pub(crate) contacts: crate::dav_contacts_job::ContactsTurn,
    /// Exact contact origins currently refused for each account.
    refused_contact_origins: HashMap<Id, Vec<String>>,
    /// Whether the download job in flight had at least one `contact_home` omitted by refusal filtering.
    sent_omitted_contact_homes: bool,
    /// The reads of the store for the passwords the jobs need (`dav_secret_read.rs`).
    pub(crate) secrets: crate::dav_secret_read::DavSecretRead,
}

impl MailApp {
    /// The trouble the account's last job came to, as it was told to the owner; `None` when its
    /// last job went well or none has come to trouble.
    pub(crate) fn dav_trouble(&self, account: Id) -> Option<DavProblem> {
        // (That it is full is noted apart, for the settings it was said under.)
        let generation = self.session.dav_generation.get(&account).copied().unwrap_or(0);
        if self.dav.full_said.get(&account) == Some(&generation) {
            return Some(DavProblem::Full);
        }
        self.dav.shown.get(&account).copied()
    }

    /// The account's mail password as the window has it: typed this session, or what the
    /// background read of the store brought. Never one that goes to no calendar or contacts
    /// server, an Exchange server account's or a token ([`mailcraft_model::Account::mail_secret_never_to_dav`]).
    pub(crate) fn mail_password_at_hand(&self, account: Id) -> Option<String> {
        let a = self.session.mailbox.account(account)?;
        if a.mail_secret_never_to_dav() {
            return None;
        }
        self.passwords.get(&account).cloned().or_else(|| self.remembered("password", account)).filter(|p| !p.is_empty())
    }

    /// The password of the servers' own the account has for `origin`, held this session or
    /// remembered, when its settings name that origin; never the mail password.
    pub(crate) fn dav_own_password_at_hand(&self, account: Id, origin: &str) -> Option<String> {
        self.dav_password_from(account, origin).filter(|(_, mail)| !mail).map(|(password, _)| password)
    }
}

impl DavSync {
    /// Whether more of the account's calendars (or its `contacts`) is to come soon.
    pub(crate) fn arriving(&self, account: Id, contacts: bool) -> bool {
        self.more.get(&(account, contacts)).is_some_and(|runs| *runs <= MOST_SOON)
    }

    /// A keyed hash of the passwords a job was given (by origin) and the settings it was asked
    /// under: what is kept of a refusal, instead of the passwords.
    pub(crate) fn mark(&self, identity: &str, passwords: &HashMap<String, (String, bool)>) -> u64 {
        let mut sorted: Vec<(&String, &String)> = passwords.iter().map(|(o, (p, _))| (o, p)).collect();
        sorted.sort();
        self.key.hash_one((identity, sorted))
    }
}

impl MailApp {
    /// The password the account has for `origin` ([`mailcraft_model::origin_of`] form), by the rules
    /// in the module's note. `None` when the owner has to be asked.
    pub(crate) fn dav_password(&self, account: Id, origin: &str) -> Option<String> {
        self.dav_password_from(account, origin).map(|(password, _)| password)
    }

    /// As `MailApp::dav_password` (the tests' look at it, and what Enter Password asks for), and whether it is the account's mail password (which is
    /// asked again at every job, under the rule as it stands, and never held).
    fn dav_password_from(&self, account: Id, origin: &str) -> Option<(String, bool)> {
        let a = self.session.mailbox.account(account)?;
        let server = a.dav.as_ref()?;
        // (Only for an origin the settings name: the credential store's names are by origin too.)
        if !server.home_origins().iter().any(|o| o == origin) {
            return None;
        }
        if let Some(held) = self.dav_passwords.get(&(account, origin.to_string())) {
            return Some((held.clone(), false));
        }
        if let Some(stored) = Self::dav_secret_key(a, origin).and_then(|key| self.secret_cache.get(&key).cloned()) {
            return Some((stored, false));
        }
        // (Never an Exchange server account's: its servers always want their own, #1971.)
        if a.dav_may_use_mail_password(origin) {
            return self.mail_password_at_hand(account).map(|p| (p, true));
        }
        None
    }

    /// Whether the account's servers have a password of their own, as it is now: when that
    /// changed, what was held for the account under the other rule goes. The settings window
    /// calls it as it saves, before it holds the password typed with the change, so that the
    /// next tick doesn't take that one for an old one.
    pub(crate) fn note_dav_own_password(&mut self, account: Id) {
        let Some(own) = self.session.mailbox.account(account).filter(|a| a.dav.is_some()).map(|a| a.dav_own_password()) else { return };
        if self.dav.separate.insert(account, own).is_some_and(|was| was != own) {
            self.dav_passwords.retain(|(held, _), _| *held != account);
            // (So is the store's copy read this session: turned off, it would be given in the
            // mail password's place.)
            let keys: Vec<String> = self.session.mailbox.account(account).map(Self::dav_secret_keys).unwrap_or_default();
            for key in &keys {
                self.secret_cache.remove(key);
            }
            // (Turned on again, the store is read for them again.)
            self.dav.secrets.ask_again(&keys);
        }
    }

    /// Holds the password that was accepted for `origin` for this session, unless a forget is
    /// pending for the name it is kept under (then it waits: the next job resolves it again).
    /// Whether it was held.
    pub(crate) fn hold_dav_password(&mut self, account: Id, origin: &str, password: &str) -> bool {
        let Some(key) = self.session.mailbox.account(account).and_then(|a| Self::dav_secret_key(a, origin)) else { return false };
        if self.dav_forget_pending(&key) || password.is_empty() {
            return false;
        }
        self.dav_passwords.insert((account, origin.to_string()), password.to_string());
        true
    }

    /// Once a frame: take in a job that came back, and start the next when it is due.
    pub(crate) fn dav_tick(&mut self) {
        if !self.session.dav_enabled {
            return;
        }
        let opening = self.session.openings();
        // Another mailbox: everything held of the last one's jobs goes, on purpose (the job in
        // flight, back-offs, refused-password marks, what was said): its accounts are not these.
        if self.dav.opening != opening {
            self.dav = DavSync { opening, ..Default::default() };
        }
        // The owner gave these servers a password of their own, or took it back: what was held
        // for the account is not what it is to be given now.
        let ids: Vec<Id> = self.session.mailbox.accounts.iter().filter(|a| a.dav.is_some()).map(|a| a.id).collect();
        for id in ids {
            self.note_dav_own_password(id);
            // Other settings, however they were changed (a command, the control channel): the old
            // ones' back-off and trouble are not theirs. (A refused password is marked with the
            // settings it was sent under, and stays said: the same ones may have come back.)
            let generation = self.session.dav_generation.get(&id).copied().unwrap_or(0);
            let own = self.session.mailbox.account(id).is_some_and(|a| a.dav_own_password());
            if self.dav.settings.insert(id, (generation, own)).is_some_and(|was| was != (generation, own)) {
                self.dav.trouble.remove(&id);
                self.dav_contacts_afresh(id);
                if self.dav.shown.get(&id) != Some(&DavProblem::WrongPassword) {
                    self.dav.shown.remove(&id);
                }
            }
        }
        if let Some((account, receive)) = &self.dav.job {
            let account = *account;
            let done = match receive.try_recv() {
                Ok(done) => done,
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    let (contacts, generation) = (self.dav.contacts.last, self.dav.sent_generation);
                    DavDone { download: DavDownload { account, contacts, generation, problem: DavProblem::Unreachable, ..Default::default() } }
                }
            };
            self.dav.job = None;
            self.take_in_dav(done);
            return;
        }
        if let Some((account, receive)) = &self.dav.push_job {
            let account = *account;
            let done = match receive.try_recv() {
                Ok(done) => done,
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    let generation = self.dav.sent_generation;
                    DavPushDone { uploaded: DavUploaded { account, generation, problem: DavProblem::Unreachable, ..Default::default() } }
                }
            };
            self.dav.push_job = None;
            self.take_in_dav_push(done);
            return;
        }
        let now = now_ms();
        // (While the credential store's read is out, a password it holds isn't here yet: a job
        // now would end in `NeedsPassword` for nothing and tell the owner so. It waits.)
        if now < self.dav.next
            || self.secret_read.is_some()
            || self.data_removed
            || self.unconfirmed
            || self.opening.is_some()
            || self.offline()
            || (self.services.dav.is_none() && self.services.dav_push.is_none())
        {
            return;
        }
        // (A password of their own that the store may have is read first, off the window's thread.)
        if self.dav_secrets_first() {
            return;
        }
        let between = self.dav.next > 0.0 && now < self.dav.turn;
        self.dav.next = if between { self.dav.turn } else { now + EVERY };
        // Accounts to pass over: one that has nothing more to come when it isn't the others' turn,
        // one in its back-off, or whose server refused what it would be
        // given now (left alone for hours, and until it has other passwords).
        let ids: Vec<Id> = self.session.mailbox.accounts.iter().filter(|a| a.dav.is_some()).map(|a| a.id).collect();
        let mut skip: Vec<Id> = Vec::new();
        for &id in &ids {
            let refused = self.dav_still_refused(id, self.dav.refused.get(&id).copied(), now);
            if !refused {
                self.dav.refused.remove(&id);
            }
            let contacts_refused = self.dav_contacts_still_refused(id, now);
            let has_calendar = self.session.mailbox.account(id).and_then(|a| a.dav.as_ref()).is_some_and(|d| !d.calendar_homes.is_empty());
            let has_eligible_contact_home = if contacts_refused {
                let refused_origins = self.dav_refused_contact_origins(id);
                self.session
                    .mailbox
                    .account(id)
                    .and_then(|a| a.dav.as_ref())
                    .is_some_and(|d| d.contact_homes.iter().any(|h| mailcraft_model::origin_of(h).is_some_and(|o| !refused_origins.contains(&o))))
            } else {
                true
            };
            if refused
                || (contacts_refused && !has_calendar && !has_eligible_contact_home)
                || self.dav_waits(id, false, now)
                || (between && !self.dav.arriving(id, false))
            {
                skip.push(id);
            }
        }
        if !self.dav.push_last && self.try_start_dav_push(&ids, &skip, now) {
            self.dav.push_last = true;
            return;
        }
        if self.try_start_dav_pull(&skip, now, between) {
            self.dav.push_last = false;
            return;
        }
        if self.dav.push_last && self.try_start_dav_push(&ids, &skip, now) {
            self.dav.push_last = true;
            return;
        }
        self.dav.push_last = false;
    }

    fn try_start_dav_pull(&mut self, skip: &[Id], now: f64, between: bool) -> bool {
        if self.services.dav.is_none() {
            return false;
        }
        let Some(mut ask) = self.next_dav_ask(skip, now, between) else { return false };
        let account = ask.account;
        let mut sent = self.dav_passwords_of(account);
        let mut omitted_contact_homes = false;
        if self.dav_contacts_still_refused(account, now) {
            let refused_origins = self.dav_refused_contact_origins(account);
            if !refused_origins.is_empty() {
                let before_homes = ask.contact_homes.len();
                ask.contact_homes.retain(|h| !mailcraft_model::origin_of(h).is_some_and(|o| refused_origins.contains(&o)));
                omitted_contact_homes = ask.contact_homes.len() < before_homes;
                ask.collections.retain(|c| !c.contacts || !mailcraft_model::origin_of(&c.href).is_some_and(|o| refused_origins.contains(&o)));
                for origin in &refused_origins {
                    sent.remove(origin);
                }
                if ask.homes.is_empty() && ask.contact_homes.is_empty() && ask.collections.is_empty() {
                    return false;
                }
            }
        }
        let passwords: HashMap<String, String> = sent.iter().map(|(o, (p, _))| (o.clone(), p.clone())).collect();
        let Some(start) = &self.services.dav else { return false };
        self.dav.sent = sent;
        self.dav.sent_under = ask.server.clone();
        self.dav.sent_generation = ask.generation;
        self.dav.sent_own = self.session.mailbox.account(account).is_some_and(|a| a.dav_own_password());
        self.dav.sent_omitted_contact_homes = omitted_contact_homes;
        let receive = start(DavJob { ask, passwords });
        self.dav.job = Some((account, receive));
        true
    }

    fn try_start_dav_push(&mut self, ids: &[Id], skip: &[Id], now: f64) -> bool {
        if self.services.dav_push.is_none() || !self.session.dav_writes_on() || ids.is_empty() {
            return false;
        }
        let start_at = self.dav.push_last_account.and_then(|last| ids.iter().position(|&id| id == last)).map_or(0, |pos| (pos + 1) % ids.len());
        for offset in 0..ids.len() {
            let id = ids[(start_at + offset) % ids.len()];
            if skip.contains(&id) {
                continue;
            }
            let Ok(asked) = self.session.run("sync.davChanges", &json!({"account": id})) else { continue };
            let Some(mut upload) = asked.get("upload").and_then(|u| serde_json::from_value::<DavUpload>(u.clone()).ok()) else { continue };
            let account = upload.account;
            let mut sent = self.dav_passwords_of(account);
            if self.dav_contacts_still_refused(account, now) {
                let refused_origins = self.dav_refused_contact_origins(account);
                if !refused_origins.is_empty() {
                    let mut kept = Vec::with_capacity(upload.ops.len());
                    for op in upload.ops {
                        let drop_op = mailcraft_model::origin_of(&op.collection_href).is_some_and(|o| refused_origins.contains(&o))
                            || mailcraft_model::origin_of(&op.href).is_some_and(|o| refused_origins.contains(&o));
                        if drop_op {
                            let tag = if op.contacts {
                                1
                            } else if op.is_task {
                                2
                            } else {
                                0
                            };
                            let key = (account, tag, op.id);
                            self.session.dav_sent.remove(&key);
                            self.session.dav_create_uids.remove(&key);
                            self.session.dav_in_flight_creates.remove(&key);
                        } else {
                            kept.push(op);
                        }
                    }
                    upload.ops = kept;
                    for origin in &refused_origins {
                        sent.remove(origin);
                    }
                }
            }
            if upload.ops.is_empty() {
                continue;
            }
            let passwords: HashMap<String, String> = sent.iter().map(|(o, (p, _))| (o.clone(), p.clone())).collect();
            let Some(start) = &self.services.dav_push else { return false };
            self.dav.sent = sent;
            self.dav.sent_under = upload.server.clone();
            self.dav.sent_generation = upload.generation;
            self.dav.sent_own = self.session.mailbox.account(account).is_some_and(|a| a.dav_own_password());
            let receive = start(DavPushJob { upload, passwords });
            self.dav.push_last_account = Some(account);
            self.dav.push_job = Some((account, receive));
            return true;
        }
        false
    }

    /// How long until [`dav_tick`](Self::dav_tick) has something to start: an idle window is to be
    /// woken then. `None` when it has nothing to do.
    pub(crate) fn dav_due_in(&self) -> Option<std::time::Duration> {
        let any = self.session.mailbox.accounts.iter().any(|a| a.dav.is_some());
        // (An answer wakes it; a job whose thread died doesn't, and is looked after then.)
        if self.session.dav_enabled && self.dav.job.is_some() {
            return Some(std::time::Duration::from_secs(60));
        }
        if !self.session.dav_enabled || !any || self.services.dav.is_none() || self.offline() {
            return None;
        }
        // (At least a second: what it waits for may be something else than the clock.)
        Some(std::time::Duration::from_secs_f64(((self.dav.next - now_ms()) / 1000.0).clamp(1.0, 60.0)))
    }

    /// Whether the account's calendars (or its `contacts`) wait out a back-off, and no password has
    /// come since for one they needed.
    pub(crate) fn dav_waits(&self, account: Id, contacts: bool, now: f64) -> bool {
        let trouble = if contacts { &self.dav.contacts.trouble } else { &self.dav.trouble };
        let given = |needed: &u64| self.dav.mark(&self.dav_identity(account), &self.dav_passwords_of(account)) != *needed;
        trouble.get(&account).is_some_and(|(_, next)| now < *next) && !self.dav.needed.get(&(account, contacts)).is_some_and(given)
    }

    /// Whether what a server of the account `refused` (a mark of it, and when) is what it would be
    /// given now, and not long ago.
    pub(crate) fn dav_still_refused(&self, account: Id, refused: Option<(u64, f64)>, now: f64) -> bool {
        refused
            .is_some_and(|(mark, at)| now < at + REFUSED_FOR && self.dav.mark(&self.dav_identity(account), &self.dav_passwords_of(account)) == mark)
    }

    fn dav_contacts_still_refused(&mut self, account: Id, now: f64) -> bool {
        let still = self.dav_still_refused(account, self.dav.contacts.refused.get(&account).copied(), now);
        if !still {
            self.dav.contacts.refused.remove(&account);
            self.dav.refused_contact_origins.remove(&account);
        }
        still
    }

    fn dav_refused_contact_origins(&self, account: Id) -> Vec<String> {
        if !self.dav.contacts.refused.contains_key(&account) {
            return Vec::new();
        }
        if let Some(origins) = self.dav.refused_contact_origins.get(&account) {
            return origins.clone();
        }
        let Some(d) = self.session.mailbox.account(account).and_then(|a| a.dav.as_ref()) else {
            return Vec::new();
        };
        let cal_origins: Vec<String> = d.calendar_homes.iter().filter_map(|h| mailcraft_model::origin_of(h)).collect();
        d.contact_homes.iter().filter_map(|h| mailcraft_model::origin_of(h)).filter(|o| !cal_origins.contains(o)).collect()
    }

    /// What each origin of the account's homes would be given now, and whether it is the mail password.
    pub(crate) fn dav_passwords_of(&self, account: Id) -> HashMap<String, (String, bool)> {
        let mut passwords = HashMap::new();
        if let Some(server) = self.session.mailbox.account(account).and_then(|a| a.dav.as_ref()) {
            for origin in server.home_origins() {
                if let Some(found) = self.dav_password_from(account, &origin) {
                    passwords.insert(origin, found);
                }
            }
        }
        passwords
    }

    /// The settings the account's calendars are read under now, or none.
    pub(crate) fn dav_identity(&self, account: Id) -> String {
        self.session.mailbox.account(account).and_then(|a| a.dav.as_ref().map(|d| d.identity(&a.email))).unwrap_or_default()
    }

    fn take_in_dav(&mut self, done: DavDone) {
        let mut download = done.download;
        let (account, mut problem, mut signed_in) = (download.account, download.problem, download.signed_in.clone());
        let contacts = download.contacts;
        let refusing = download.refused.clone();
        let brought = download.collections.iter().any(|c| !c.changes.is_empty());
        let sent = std::mem::take(&mut self.dav.sent);
        let sent_under = std::mem::take(&mut self.dav.sent_under);
        let omitted_contact_homes = std::mem::take(&mut self.dav.sent_omitted_contact_homes);
        // A job asked under settings that have changed since (another user name, server or
        // certificate) says nothing of the account as it is now: none of it is taken in, no
        // password it carried is held, and no trouble is counted. So for one asked before the
        // settings were put away or changed, even when they are as they were again.
        let generation = self.session.dav_generation.get(&account).copied().unwrap_or(0);
        let own_now = self.session.mailbox.account(account).is_some_and(|a| a.dav_own_password());
        let sent_own = std::mem::take(&mut self.dav.sent_own);
        if sent_under != self.dav_identity(account) || download.generation != generation || sent_own != own_now {
            // (It read nothing here: the contacts are due as they were before it.)
            if contacts {
                self.session.dav_contacts.ask_again(account);
            }
            return;
        }
        if omitted_contact_homes && let Some(listing) = download.listing.as_mut() {
            listing.contact_homes_listed = false;
            if !listing.addressbooks.is_empty() {
                listing.complete = false;
            }
        }
        let applied = match self.session.run("sync.applyDav", &json!({"result": download})) {
            Ok(applied) => {
                // (The engine says what it found too: an account that is full.)
                if let Some(said) = applied.get("problem").and_then(|p| serde_json::from_value::<DavProblem>(p.clone()).ok()) {
                    problem = said;
                }
                applied
            }
            Err(_) => {
                // (A job whose thread died, or an answer that isn't one: trouble like any other,
                // so that the account is left alone for a while. Nothing of it is held.)
                log::warn!("a calendar server's read couldn't be taken in");
                signed_in.clear();
                if matches!(problem, DavProblem::None | DavProblem::Limits) {
                    problem = DavProblem::Unreachable;
                }
                Value::Null
            }
        };
        let wait_ms = applied.get("wait").and_then(Value::as_f64).unwrap_or(0.0) * 1000.0;
        for line in applied.get("messages").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
            self.status(line.to_string());
        }
        self.settle_dav_outcome_inner(account, generation, contacts, brought, problem, wait_ms, &signed_in, &refusing, &sent, &sent_under, true);
    }

    fn take_in_dav_push(&mut self, done: DavPushDone) {
        let uploaded = done.uploaded;
        let (account, mut problem, mut signed_in) = (uploaded.account, uploaded.problem, uploaded.signed_in.clone());
        let refusing = uploaded.refused.clone();
        let wait_ms = uploaded.wait as f64 * 1000.0;
        let sent = std::mem::take(&mut self.dav.sent);
        let sent_under = std::mem::take(&mut self.dav.sent_under);
        let generation = self.session.dav_generation.get(&account).copied().unwrap_or(0);
        let own_now = self.session.mailbox.account(account).is_some_and(|a| a.dav_own_password());
        let sent_own = std::mem::take(&mut self.dav.sent_own);
        if sent_under != self.dav_identity(account) || uploaded.generation != generation {
            return;
        }
        match self.session.run("sync.applyDavUploaded", &json!({"result": uploaded})) {
            Ok(applied) => {
                let failed = applied.get("failed").and_then(Value::as_u64).unwrap_or(0);
                let item_problem = uploaded.items.iter().find(|i| !i.gone && !i.conflict && i.problem != DavProblem::None).map(|i| i.problem);
                if problem == DavProblem::None && (failed > 0 || item_problem.is_some()) {
                    problem = item_problem.unwrap_or(DavProblem::ServerErrors);
                }
            }
            Err(_) => {
                log::warn!("a calendar server's upload couldn't be taken in");
                signed_in.clear();
                if matches!(problem, DavProblem::None | DavProblem::Limits) {
                    problem = DavProblem::Unreachable;
                }
            }
        }
        if sent_own == own_now {
            self.settle_dav_outcome_inner(account, generation, false, false, problem, wait_ms, &signed_in, &refusing, &sent, &sent_under, false);
        }
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn settle_dav_outcome(
        &mut self,
        account: Id,
        generation: u64,
        contacts: bool,
        brought: bool,
        problem: DavProblem,
        wait_ms: f64,
        signed_in: &[String],
        refusing: &[String],
        sent: &HashMap<String, (String, bool)>,
        sent_under: &str,
    ) {
        self.settle_dav_outcome_inner(account, generation, contacts, brought, problem, wait_ms, signed_in, refusing, sent, sent_under, true);
    }

    #[allow(clippy::too_many_arguments)]
    fn settle_dav_outcome_inner(
        &mut self,
        account: Id,
        generation: u64,
        contacts: bool,
        brought: bool,
        mut problem: DavProblem,
        wait_ms: f64,
        signed_in: &[String],
        refusing: &[String],
        sent: &HashMap<String, (String, bool)>,
        sent_under: &str,
        is_download: bool,
    ) {
        // A password the server took is held for the session (the one that was sent, not what
        // would be found now), and remembered when the owner lets it be, unless it is the mail
        // password: that one is looked up at every job, by the rule as it stands.
        // (Not one a later request was refused with, nor one the owner has replaced since.)
        for origin in signed_in.iter().filter(|origin| !refusing.contains(origin)) {
            if let Some((password, false)) = sent.get(origin)
                && self.dav_own_password_at_hand(account, origin).is_none_or(|now| now == *password)
                && self.hold_dav_password(account, origin, password)
            {
                self.remember_dav_password(account, origin, password);
            }
        }
        let now = now_ms();
        self.dav.needed.remove(&(account, contacts));
        if problem == DavProblem::NeedsPassword {
            let mark = self.dav.mark(sent_under, sent);
            self.dav.needed.insert((account, contacts), mark);
        }
        let (mut cal_refused, mut card_refused) = (false, false);
        if problem == DavProblem::WrongPassword {
            // Not held, not sent again (at every back-off: a lockout) until the owner gives
            // another, or for hours (a password changed on the server, a mistaken refusal). Only
            // what a server was sent and refused: one that took its password and never refused it, or
            // that the job never came to, keeps it, and one the owner gave while the job was out hasn't been tried yet.
            // (What each would be given now, before what was refused goes.)
            let now_given = self.dav_passwords_of(account);
            let newer = |origin: &String| now_given.get(origin).is_some_and(|(now, _)| sent.get(origin).is_some_and(|(sent, _)| sent != now));
            let replaced = !refusing.is_empty() && refusing.iter().all(newer);
            let refused =
                |origin: &str, password: &str| refusing.iter().any(|o| o == origin) && sent.get(origin).is_some_and(|(sent, _)| sent == password);
            self.dav_passwords.retain(|(held, origin), password| *held != account || !refused(origin, password));
            // A remembered one that was refused isn't offered again, this session or the next: it
            // goes from the store too, so a server that counts failed sign-ins isn't tried with it
            // at every start. File › Info asks for another.
            let mut refused_kept = Vec::new();
            if let Some(a) = self.session.mailbox.account(account).cloned() {
                for (origin, (password, mail)) in sent {
                    let Some(key) = Self::dav_secret_key(&a, origin) else { continue };
                    if !*mail
                        && refused(origin, password)
                        && let Some(kept) = self.secret_cache.remove(&key)
                    {
                        if kept == *password {
                            refused_kept.push(key);
                        } else {
                            self.secret_cache.insert(key, kept);
                        }
                    }
                }
            }
            self.forget_refused_dav_entries(refused_kept);
            let mut mark_passwords = now_given.clone();
            for (origin, entry) in sent {
                mark_passwords.insert(origin.clone(), entry.clone());
            }
            let mark = self.dav.mark(sent_under, &mark_passwords);
            // (Each refused origin is classified against both calendar homes and contact homes,
            // holding up both paths only where they share the refusing origin.)
            (cal_refused, card_refused) = if refusing.is_empty() {
                let shared = !self.dav_contacts_apart(account);
                (!contacts || shared, contacts || shared)
            } else {
                self.session
                    .mailbox
                    .account(account)
                    .and_then(|a| a.dav.as_ref())
                    .map(|d| {
                        let on = |homes: &[String]| homes.iter().any(|h| mailcraft_model::origin_of(h).is_some_and(|o| refusing.contains(&o)));
                        (on(&d.calendar_homes), on(&d.contact_homes))
                    })
                    .unwrap_or((false, false))
            };
            if card_refused {
                let keep_prev = self.dav_still_refused(account, self.dav.contacts.refused.get(&account).copied(), now);
                self.dav.contacts.refused.insert(account, (mark, now));
                if !keep_prev {
                    self.dav.refused_contact_origins.remove(&account);
                }
                let card_origins: Vec<String> = self
                    .session
                    .mailbox
                    .account(account)
                    .and_then(|a| a.dav.as_ref())
                    .map(|d| {
                        let mut out = Vec::new();
                        for h in &d.contact_homes {
                            if let Some(o) = mailcraft_model::origin_of(h)
                                && (refusing.is_empty() || refusing.contains(&o))
                                && !out.contains(&o)
                            {
                                out.push(o);
                            }
                        }
                        out
                    })
                    .unwrap_or_default();
                let entry = self.dav.refused_contact_origins.entry(account).or_default();
                for o in card_origins {
                    if !entry.contains(&o) {
                        entry.push(o);
                    }
                }
            }
            if cal_refused {
                self.dav.refused.insert(account, (mark, now));
            }
            // The owner has given others since for all that were refused: those are tried at the next
            // turn, with no back-off, and nothing is said of them.
            if replaced {
                problem = DavProblem::None;
                if contacts {
                    self.session.dav_contacts.ask_again(account);
                }
            }
        }
        // What is left comes soon (but for trouble, which holds up the other of the two as well
        // where they share a server). Only downloads update `more`.
        if is_download {
            let runs = self.dav.more.remove(&(account, contacts)).unwrap_or(0).saturating_add(1);
            if problem == DavProblem::Limits && brought {
                self.dav.more.insert((account, contacts), runs);
            } else if !matches!(problem, DavProblem::None | DavProblem::Limits | DavProblem::Full | DavProblem::ServerErrors)
                && if problem == DavProblem::WrongPassword { self.dav_shares_refusal(account, refusing) } else { !self.dav_contacts_apart(account) }
            {
                self.dav.more.remove(&(account, !contacts));
            }
            let mailbox = &self.session.mailbox;
            self.dav.more.retain(|(id, contacts), _| {
                mailbox
                    .account(*id)
                    .is_some_and(|a| if *contacts { a.contacts_in_dav() } else { a.dav.as_ref().is_some_and(|d| !d.calendar_homes.is_empty()) })
            });
            if self.dav.more.values().any(|runs| *runs <= MOST_SOON) {
                self.dav.turn = self.dav.next;
                self.dav.next = self.dav.turn.min(now + SOON);
            }
        }
        if contacts {
            self.note_dav_contacts(account, problem, wait_ms, now);
            return;
        }
        if problem == DavProblem::WrongPassword && card_refused && !cal_refused {
            self.dav.trouble.remove(&account);
            self.dav.shown.remove(&account);
            self.note_dav_contacts(account, problem, wait_ms, now);
            return;
        }
        // That the account is full is said again once a run finds room (or the settings change).
        if problem != DavProblem::Full {
            self.dav.full_said.remove(&account);
        }
        // (A run that stopped at its limits did what it could, and goes on at the next. So does
        // one that found the account full or met errors of the server's: held up, every other
        // change of the account's would wait with it.)
        if matches!(problem, DavProblem::None | DavProblem::Limits) {
            self.dav.trouble.remove(&account);
            self.dav.shown.remove(&account);
        } else {
            if matches!(problem, DavProblem::Full | DavProblem::ServerErrors) {
                self.dav.trouble.remove(&account);
            } else {
                let failing = self.dav.trouble.get(&account).map_or(0, |(n, _)| *n).saturating_add(1);
                self.dav.trouble.insert(account, (failing, now + backoff(failing, wait_ms)));
            }
            // Said to the owner once for each account and kind of trouble, naming the account as
            // the folder pane does (nothing of the server, nor the name that signs in). That it
            // is full is said once while every run finds it so.
            let new = match problem {
                DavProblem::Full => self.dav.full_said.insert(account, generation) != Some(generation),
                _ => self.dav.shown.insert(account, problem) != Some(problem),
            };
            if new {
                let name = self
                    .session
                    .mailbox
                    .account(account)
                    .map(|a| if a.name.trim().is_empty() { a.email.trim().to_string() } else { a.name.trim().to_string() })
                    .unwrap_or_default();
                let said = match problem {
                    DavProblem::WrongPassword | DavProblem::NeedsPassword | DavProblem::UnsupportedSignIn => {
                        Some(tl!("The calendar server of {account} wouldn't sign in. MailCraft will try again later, or when the password changes."))
                    }
                    DavProblem::Certificate => {
                        Some(tl!("The calendar server of {account} has a certificate that isn't trusted, so nothing was sent to it."))
                    }
                    DavProblem::NotCalendarServer => {
                        Some(tl!("No calendars were found at the address kept for {account}. File › Info says what to do."))
                    }
                    DavProblem::ServerErrors => Some(tl!(
                        "The calendar server of {account} answered with errors, so some events may be out of date. MailCraft will try again later."
                    )),
                    DavProblem::Full => {
                        Some(tl!("MailCraft holds as much from the calendar server of {account} as it can: some calendars or events were left out."))
                    }
                    _ => None,
                };
                if let Some(said) = said {
                    self.status(crate::i18n::fmt(said, &[("account", name.as_str())]));
                }
            }
        }
    }
}
