// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A Zimbra account kept in step through a Zimbra server's web service, in the window: its
//! Send/Receive, the password it goes with, and the code of a second step. Its messages are
//! fetched whole as a Microsoft account's are ([`crate::graph_fetch`]).
//!
//! The engine says what a run reads (`sync.zimbraRequest`) and takes in what it brings
//! (`apply_zimbra_mail`); the host does the talking in between ([`crate::Services::zimbra`]) and
//! hands the run back in pieces. A run goes in the place of an IMAP one ([`MailRun`]), so that it
//! waits its turn in a round and Cancel stops it.
//!
//! **The password** is what the owner types when the first run asks for it, kept as an Exchange
//! server account's is: in memory, and with the operating system when the owner lets it be, once
//! the server has answered it. A password the server turns down is forgotten.
//!
//! **A second step.** An account that signs in with two factors asks, once, for the code of the
//! owner's authenticator app (a dialog of its own). That sign-in asks the server to trust this
//! computer, and what it gives for that (a trusted-device token and its device id) is kept as the
//! password is, with the operating system, under the account's own name: later runs go with it and
//! ask for no code, until the server stops taking it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::TryRecvError;
use std::sync::{Arc, Mutex};

use mailcraft_engine::cmd::zimbra_mail::apply_zimbra_mail;
use mailcraft_model::Id;
use mailcraft_model::secret::Secret;
use mailcraft_model::sync::{SyncPhase, ZimbraFetchRequest, ZimbraMailRequest};
use serde_json::{Value, json};

use crate::{MailApp, MailRun, dialogs};

/// What a sign-in of a Zimbra account brought to be kept: a trusted-device token and its device
/// id. Filled by the host, read once by the window when the run ends. Never shown.
pub type TrustSlot = Arc<Mutex<Option<(Secret, String)>>>;

/// What the host is asked to run ([`crate::Services::zimbra`]).
pub struct ZimbraJob {
    pub request: ZimbraMailRequest,
    /// The account's password. Never logged.
    pub secret: Secret,
    /// The code of the owner's authenticator app, when they typed one for this run.
    pub code: Option<Secret>,
    /// The trusted-device token and device id an earlier sign-in brought, when one is kept.
    pub trusted: Option<(Secret, String)>,
    /// Where the host puts what this sign-in brought to keep.
    pub trust: TrustSlot,
    /// Set when the owner stops the run (Cancel): it stops before its next request.
    pub cancel: Arc<AtomicBool>,
}

/// What the host is asked to fetch ([`crate::Services::zimbra_fetch`]).
pub struct ZimbraFetchJob {
    pub request: ZimbraFetchRequest,
    pub secret: Secret,
    pub trusted: Option<(Secret, String)>,
    /// Where a trusted-device token the fetch's sign-in brought is put, to keep for the runs after.
    pub trust: TrustSlot,
    pub cancel: Arc<AtomicBool>,
}

/// What the host is asked to give back ([`crate::Services::zimbra_revoke`]): a removed account's
/// trusted device, ended at its server.
pub struct ZimbraRevokeJob {
    pub url: String,
    pub email: String,
    pub username: String,
    /// The fingerprint of the certificate the account trusts besides the system's; empty for none.
    pub trusted_certificate: String,
    /// The account's password. Never logged.
    pub secret: Secret,
    /// The trusted-device token and device id an earlier sign-in brought.
    pub trusted: (Secret, String),
}

/// A trusted-device token and its device id, as they are kept: one line each. The joined text
/// lives only for the call that keeps it.
pub(crate) fn trust_text(token: &Secret, device: &str) -> Secret {
    Secret::new(format!("{}\n{device}", token.as_str()))
}

pub(crate) fn trust_of(kept: &str) -> Option<(Secret, String)> {
    let (token, device) = kept.split_once('\n')?;
    (!token.is_empty()).then(|| (Secret::new(token), device.to_string()))
}

/// Whether a trusted-device token the sign-in of `before` brought is kept for the account as
/// `after`: the same sign-in still, whose trusted device is kept under the same name. A server
/// or user name changed meanwhile is not given it.
pub(crate) fn trust_is_its_own(before: &mailcraft_model::Account, after: &mailcraft_model::Account) -> bool {
    mailcraft_host::job_sign_in::same_sign_in_identity(before, after)
        && mailcraft_host::secrets::secret_key("trust", before) == mailcraft_host::secrets::secret_key("trust", after)
}

impl MailApp {
    /// The password a job of the Zimbra account `account` goes with, when one is at hand: the one
    /// typed this session, or else the one the operating system was asked to remember.
    pub(crate) fn zimbra_secret(&self, account: Id) -> Option<Secret> {
        if let Some(typed) = self.passwords.get(&account) {
            return Some(typed.clone());
        }
        self.remembered("password", account)
    }

    /// The trusted-device token kept for `account`, when one is.
    pub(crate) fn zimbra_trusted(&self, account: Id) -> Option<(Secret, String)> {
        self.remembered("trust", account).as_deref().and_then(trust_of)
    }

    /// A Send/Receive of the Zimbra account `account`; `p` may carry the password the owner has
    /// just typed, or the code of a second step. Asks for the password the first time.
    pub(crate) fn start_zimbra_mail(&mut self, account: Id, quiet: bool, p: &Value) -> Result<Value, String> {
        if let Some(typed) = p.get("password").and_then(Value::as_str).filter(|typed| !typed.is_empty()) {
            self.passwords.insert(account, typed.into());
        }
        let code = p.get("code").and_then(Value::as_str).map(str::trim).filter(|code| !code.is_empty()).map(Secret::new);
        // A new run answers the code's question itself, whoever started it.
        self.zimbra_code_wanted.remove(&account);
        // The owner asked: a password turned down before is tried again.
        if !quiet {
            self.jmap_refused.remove(&account);
        }
        let Some(secret) = self.zimbra_secret(account) else {
            return self.ask_in(dialogs::Dialog::open("password", self, &json!({"account": account})), "password");
        };
        let request = self.session.run("sync.zimbraRequest", &json!({"account": account, "background": quiet})).map_err(|e| e.to_string())?;
        let mut request: ZimbraMailRequest = serde_json::from_value(request).map_err(|e| e.to_string())?;
        // A certificate a file trusts counts once the owner has confirmed the file (AU3-02).
        if self.unconfirmed {
            request.trusted.clear();
        }
        let trust = self.zimbra_slot(account).unwrap_or_default();
        let Some(run) = self.services.zimbra.as_ref() else { return Err(tl!("This build can't connect to mail servers").to_string()) };
        let trusted = if code.is_some() { None } else { self.zimbra_trusted(account) };
        let job = ZimbraJob { request, secret: secret.clone(), code, trusted, trust: trust.clone(), cancel: self.services.sync_cancel.begin() };
        let pieces = run(job);
        (self.sync_refused, self.sync_password, self.sync_password_kept, self.zimbra_past_sign_in) = (false, Some(secret), false, false);
        // The account as the sign-in that starts the run knows it: what it brings to keep is
        // stored only for that sign-in still (the trusted-device token goes with it, never to a
        // server or sign-in the account is changed to meanwhile).
        self.zimbra_trust = self.session.mailbox.account(account).cloned().map(|a| (account, trust, a));
        self.sync_run = Some((account, Some(self.waiting_to_go(account)), false, quiet));
        self.sync_rx = Some(MailRun::Zimbra { account, opening: self.session.openings(), pieces });
        self.session.sync_progress.phase(account, SyncPhase::Folders);
        self.session.sync_status = tl!("Sending and receiving…").to_string();
        Ok(json!({"started": true, "account": account, "zimbra": true}))
    }

    /// Take in what the Zimbra run under way has brought so far, a few pieces a frame; the last one
    /// ends the run. Called by [`MailApp::poll_sync`].
    pub(crate) fn poll_zimbra(&mut self) {
        for _ in 0..4 {
            let Some(MailRun::Zimbra { account, opening, pieces }) = &self.sync_rx else { return };
            let (account, opening) = (*account, *opening);
            let piece = match pieces.try_recv() {
                Ok(piece) => piece,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    log::warn!("zimbra mail: the run stopped without its last piece (its thread ended early)");
                    self.logged_problems.end_run(account, "mail");
                    self.session.end_run_unfinished(account);
                    self.session.sync_progress.end(account, true);
                    (self.sync_rx, self.sync_run, self.sync_refused, self.sync_password, self.zimbra_trust, self.zimbra_past_sign_in) =
                        (None, None, false, None, None, false);
                    self.session.sync_status = tl!("Send/Receive stopped unexpectedly").to_string();
                    return;
                }
            };
            let (last, whole, code_needed) = (!piece.partial, piece.whole, piece.code_needed);
            // Another mailbox took the place of the one the run was for: what it brings is nobody's.
            if opening != self.session.openings() {
                self.services.sync_cancel.store(true, Ordering::Relaxed);
                if last {
                    (self.sync_rx, self.sync_run, self.sync_refused, self.sync_password, self.zimbra_trust, self.zimbra_past_sign_in) =
                        (None, None, false, None, None, false);
                    self.session.sync_status.clear();
                    return;
                }
                continue;
            }
            // What the sign-in brought to be kept, as soon as it is there: a run that stops
            // after a signed-in start still keeps it. This computer is trusted from now on —
            // the sign-in that started the run's is, never another the account is changed to
            // meanwhile: a token brought for one server is not kept for the next (#1540 review).
            let its_own = self
                .zimbra_trust
                .as_ref()
                .filter(|(whose, _, _)| *whose == account)
                .is_some_and(|(_, _, before)| self.session.mailbox.account(account).is_some_and(|after| trust_is_its_own(before, after)));
            if its_own && let Some(brought) = self.zimbra_trust.as_ref().and_then(|(_, slot, _)| slot.lock().ok().and_then(|mut t| t.take())) {
                let kept = trust_text(&brought.0, &brought.1);
                self.remember("trust", account, kept.as_str());
            }
            // Past the sign-in — the server took it, as this piece's answer says: problems kept
            // from earlier runs of the account are gone with the first of those, once — this
            // run's own pieces after it still add theirs. A run called off before the sign-in
            // brings no such piece, and wipes nothing.
            if !piece.auth_refused && !piece.code_needed && piece.server_answered() && !std::mem::replace(&mut self.zimbra_past_sign_in, true) {
                self.sync_problems.retain(|(a, ..)| *a != account);
            }
            self.sync_refused |= piece.auth_refused;
            if !piece.pages.is_empty() {
                self.session.driver.fetch.wake();
            }
            let untrusted = !piece.untrusted.is_empty();
            if piece.server_answered() {
                self.keep_accepted_password(account);
            }
            if untrusted {
                self.ews_certificate.insert(account, piece.untrusted.clone());
            }
            match apply_zimbra_mail(&mut self.session, piece) {
                Ok(said) => {
                    let errors = said["errors"].as_array().map(|all| all.iter().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>());
                    self.note_sync_problems(account, &errors.unwrap_or_default(), false);
                }
                Err(e) => {
                    self.status(e.to_string());
                    if !last {
                        self.services.sync_cancel.store(true, Ordering::Relaxed);
                    }
                }
            }
            if !last {
                continue;
            }
            // The run is over.
            self.logged_problems.end_run(account, "mail");
            self.sync_rx = None;
            // Whether the owner asked for this run (a quiet one is a round's): read before
            // `sync_run` goes — a quiet run opens no dialog (#1540 review).
            let asked = self.sync_run.as_ref().is_some_and(|s| !s.3);
            if let Some((whose, _, true, quiet)) = self.sync_run.take() {
                self.session.driver.round.queue.push_front((whose, quiet));
            }
            // `before` is that sign-in's account, kept a step more: only while it is still the
            // account's may what the run says — a refusal, a code wanted — touch that sign-in's
            // secrets or open a dialog; a refusal for a server named since is nobody's.
            self.zimbra_past_sign_in = false;
            let before = self.zimbra_trust.take().filter(|(whose, _, _)| *whose == account).map(|(_, _, before)| before);
            let its_own =
                before.as_ref().is_some_and(|before| self.session.mailbox.account(account).is_some_and(|after| trust_is_its_own(before, after)));
            if std::mem::take(&mut self.sync_refused) {
                if its_own {
                    // Turned down: the next Send/Receive asks for it again, and no round by itself goes
                    // back until then. What the system remembered is no good either.
                    self.passwords.remove(&account);
                    self.jmap_refused.insert(account);
                    if let (Some(store), Some(a)) = (&self.services.secrets, self.session.mailbox.account(account)) {
                        for kind in ["password", "trust"] {
                            let key = Self::secret_key(kind, a);
                            store.delete(&key);
                            self.secret_cache.remove(&key);
                        }
                    }
                }
            } else if code_needed && its_own {
                // A second step: the code is asked for, once, and only after a run the owner asked
                // for (a quiet one's `code_needed` already reached the window with the problems);
                // no round by itself tries again. The panel's row offers the question as a
                // button either way.
                self.jmap_refused.insert(account);
                self.zimbra_code_wanted.insert(account);
                if let (Some(store), Some(a)) = (&self.services.secrets, self.session.mailbox.account(account)) {
                    let key = Self::secret_key("trust", a);
                    store.delete(&key);
                    self.secret_cache.remove(&key);
                }
                if asked {
                    self.set_dialog(dialogs::Dialog::open("zimbraCode", self, &json!({"account": account})));
                }
            } else if untrusted {
                self.jmap_refused.insert(account);
            } else if whole {
                self.keep_accepted_password(account);
                self.ews_certificate.remove(&account);
                self.note_sync_problems(account, &[], true);
            }
            self.sync_password = None;
            self.note_pushed(account);
            return;
        }
    }
}
