// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Rules kept on a Microsoft account's server, in the window (#566).
//!
//! A job of its own, like the to-dos' ([`crate::task_sync`]): when an account's rules are due
//! (every few minutes, a moment after a change here) the window hands the host a [`RulesJob`]
//! with what is to be told to the server (`sync.ruleChanges`); the host tells it, then reads the
//! server's rules whole, and the window takes in what the server made of the changes
//! (`sync.applyRuleChanges`) and then what it has (`sync.applyRules`). The merge is the engine's
//! ([`mailcraft_engine::cmd::rules_remote`]).
//!
//! **The permission.** Reading the server's rules takes `MailboxSettings.Read`, which a sign-in
//! asks for; changing them takes `MailboxSettings.ReadWrite`, which a new sign-in's page asks for
//! beside the rest, as an extra a page that won't have it is asked again without (#661). For an
//! account that signed in before, the first job that has something to send finds its sign-in
//! doesn't cover it ([`RulesResult::consent_needed`]): nothing of the rules is sent, and the window
//! asks the owner the one question of [`crate::server_sync`], then Microsoft's page. Until it is
//! allowed the account's rules stay on this computer and run here, and the server's are still read
//! and shown: only the changes wait. File › Info says where it stands, with Ask again.
//!
//! **An Exchange server account** (#2110) has the same job through its EWS host
//! ([`crate::Services::ews_rules`], `mailcraft_ews::rules`), at its own server with its password:
//! no sign-in page. What it may ask instead is about Outlook's own copy of the rules
//! (`OutlookRuleBlobExists`): while the mailbox holds one, the server takes no change unless it
//! is removed, and Outlook then loses what only that copy had. A job with something to send that
//! finds one sends nothing ([`RulesResult::outlook_copy`]); the window asks the owner
//! ([`MailApp::ask_outlook_copy`]), and only a yes (`ui.removeOutlookRules`) lets the next change
//! remove it, once. Until then the rules stay on this computer, and the server's are still read.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Receiver;

use mailcraft_engine::cmd::rules_remote;
use mailcraft_engine::sync_driver::{RulesCame, RulesFacts};
use mailcraft_model::remote_rules::{RulesDownload, RulesUpload, RulesUploaded};
use mailcraft_model::{Account, Id};

use crate::task_sync::fingerprint;
use crate::{MailApp, Tokens, now_ms};

/// What the host is asked to do for one account's rules ([`crate::Services::graph_rules`]).
pub struct RulesJob {
    pub account: Account,
    /// The account's sign-in settings, with the application id filled in.
    pub oauth: mailcraft_model::OAuth,
    /// The account's refresh token: the job gets its own token with it.
    pub refresh: String,
    /// What the server is to be told first. Empty for a job that only reads: nothing waits, or
    /// the owner hasn't allowed changing the rules on the server. Only a job with something to
    /// send asks for the permission to change them.
    pub upload: RulesUpload,
    /// What the account's mail calls its folders: a rule that names one otherwise has it
    /// looked up.
    pub folders: Vec<String>,
    pub cancel: Arc<AtomicBool>,
}

/// What the host is asked to do for an Exchange server account's rules
/// ([`crate::Services::ews_rules`]).
pub struct EwsRulesJob {
    /// Where the account's server is, whose mailbox it is, and what it is to be told.
    pub request: mailcraft_model::remote_rules::EwsRulesRequest,
    /// The owner said Outlook's own copy of the rules may be removed with the first change.
    pub remove_outlook_copy: bool,
    /// The account's password: it goes only to the request's server.
    pub secret: String,
    pub cancel: Arc<AtomicBool>,
}

/// What a [`RulesJob`] (or an [`EwsRulesJob`]) came to. Never an error as a whole: every trouble is a line in the answer.
#[derive(Default)]
pub struct RulesResult {
    pub account: Id,
    /// The refresh token is the account's newest.
    pub tokens: Option<Tokens>,
    /// There were changes to send and the sign-in doesn't cover changing the rules: nothing was
    /// sent, and the owner is to be asked. (The server's rules were still read.)
    pub consent_needed: bool,
    /// The sign-in itself is no longer taken.
    pub sign_in_refused: bool,
    /// The server said this account may not change its rules.
    pub denied: bool,
    /// The server's rules can't be read with this sign-in (it doesn't cover reading the
    /// mailbox's settings).
    pub unreadable: bool,
    pub uploaded: Option<RulesUploaded>,
    pub download: Option<RulesDownload>,
    pub errors: Vec<String>,
    /// An Exchange server account: there were changes to send, the mailbox holds Outlook's own copy
    /// of the rules, and the owner hasn't said it may go: nothing was sent.
    pub outlook_copy: bool,
    /// An Exchange server account's password was turned down by its server.
    pub auth_refused: bool,
}

pub(crate) use mailcraft_engine::sync_driver::Permission;

/// The state of the rules jobs, in the window.
#[derive(Default)]
pub struct RuleSync {
    /// The job under way: for which account, since when, the [`fingerprint`] of the refresh
    /// token it was given, and the answer to come.
    rx: Option<(Id, f64, u64, Receiver<RulesResult>)>,
    /// Which mailbox the job under way is for ([`Session::openings`]): its answer is for that one
    /// alone, and is let go of when another has been opened since. And what it was to send.
    opening: u64,
    sending: RulesUpload,
    /// The password an Exchange server account's job went with, and whether it was to remove
    /// Outlook's own copy of the rules.
    used: Option<(String, bool)>,
}

impl RuleSync {
    /// Whether a job is in flight.
    pub fn busy(&self) -> bool {
        self.rx.is_some()
    }
}

impl MailApp {
    /// Whether changes to the rules of `account` wait for the owner's permission. The server's
    /// rules are read all the same.
    pub(crate) fn rules_held(&self, account: Id) -> bool {
        self.session.rules_held(account)
    }

    /// Look whether any account's rules are due, and start a job when they are. Called every
    /// frame. (Public for a host's tests, which have no window.)
    pub fn rules_tick_at(&mut self, now: f64) -> bool {
        self.session.driver.rules.clock = now;
        self.rules_ask_tick();
        let facts = RulesFacts {
            reachable: self.services.graph_rules.is_some() || self.services.ews_rules.is_some(),
            running: self.rules.rx.is_some(),
            busy: self.job_busy(),
        };
        let tokens = &self.tokens;
        let due = self.session.rules_due(&facts, |account| tokens.get(&account).map(|t| t.refresh.clone()), now);
        for plan in due {
            if self.start_rules_job(plan.account, plan.writes, now) {
                return true;
            }
        }
        false
    }

    pub(crate) fn rules_tick(&mut self, ctx: &egui::Context) {
        self.rules_tick_at(now_ms());
        if self.rules.rx.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        } else if (self.services.graph_rules.is_some() || self.services.ews_rules.is_some())
            && self.session.driver.auto_sync()
            && !rules_remote::rule_accounts(&self.session.mailbox).is_empty()
        {
            ctx.request_repaint_after(std::time::Duration::from_secs(5));
        }
    }

    fn start_rules_job(&mut self, account: Id, writes: bool, now: f64) -> bool {
        if self.session.mailbox.keeps_rules_on_exchange(account) {
            return self.start_ews_rules_job(account, writes, now);
        }
        let Some(owner) = self.session.mailbox.account(account).cloned() else { return false };
        let Some(oauth) = owner.oauth.clone() else { return false };
        let kept = self.tokens.get(&account).map(|t| t.refresh.clone()).filter(|r| !r.is_empty());
        let refresh = kept.or_else(|| self.remembered("refresh", owner.id)).unwrap_or_default();
        if refresh.is_empty() {
            // (Nothing to renew with: Send/Receive signs in first.)
            return false;
        }
        let upload = if writes {
            let Ok(upload) = rules_remote::rule_upload(&self.session.mailbox, account) else { return false };
            upload
        } else {
            RulesUpload { account, email: owner.email.trim().to_string(), ops: Vec::new() }
        };
        let folders = self
            .session
            .mailbox
            .folders
            .iter()
            .filter(|f| f.account == account)
            .filter_map(|f| f.server.as_ref().map(|s| s.id.clone()))
            .filter(|id| !id.is_empty())
            .collect();
        let given = fingerprint(&refresh);
        let sent = upload.clone();
        let job = RulesJob { account: owner, oauth: self.effective_oauth(oauth), refresh, upload, folders, cancel: Default::default() };
        let Some(graph) = self.services.graph_rules.as_ref().filter(|_| !self.offline()) else { return false };
        let rx = graph(job);
        // What goes to be made is not sent again until an answer, or the server's rules read
        // whole, say what became of it: an answer lost would make it twice.
        rules_remote::mark_sent(&mut self.session, &sent);
        self.rules.sending = sent;
        self.rules.rx = Some((account, now, given, rx));
        self.rules.opening = self.session.openings();
        self.session.rules_started(account, now);
        true
    }

    /// An Exchange server account's job: its server, its password, and what is to be sent.
    fn start_ews_rules_job(&mut self, account: Id, writes: bool, now: f64) -> bool {
        if self.offline() || self.services.ews_rules.is_none() {
            return false;
        }
        // (No password at hand: Send/Receive asks for it.)
        let Some(secret) = self.ews_secret(account).filter(|secret| !secret.is_empty()) else { return false };
        let email = self.session.mailbox.account(account).map(|a| a.email.trim().to_string()).unwrap_or_default();
        let upload = if writes {
            let Ok(upload) = rules_remote::rule_upload(&self.session.mailbox, account) else { return false };
            upload
        } else {
            RulesUpload { account, email, ops: Vec::new() }
        };
        let sent = upload.clone();
        let Ok(request) = rules_remote::ews_rules_request(&self.session, account, upload) else { return false };
        let remove = !request.upload.ops.is_empty() && self.session.driver.rules.remove_outlook_copy.contains(&account);
        let job = EwsRulesJob { request, remove_outlook_copy: remove, secret: secret.clone(), cancel: Default::default() };
        let Some(host) = self.services.ews_rules.as_ref() else { return false };
        let rx = host(job);
        rules_remote::mark_sent(&mut self.session, &sent);
        self.rules.sending = sent;
        self.rules.used = Some((secret, remove));
        self.rules.rx = Some((account, now, 0, rx));
        self.rules.opening = self.session.openings();
        self.session.rules_started(account, now);
        true
    }

    /// The job answered: keep the refresh token, take in what the server made of the changes, and
    /// what it has. (Public for a host's tests.)
    pub fn poll_rules(&mut self) {
        let Some((account, started, given, rx)) = &self.rules.rx else { return };
        let (account, started, given) = (*account, *started, *given);
        let (result, ended_early) = match rx.try_recv() {
            Ok(result) => (result, false),
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                log::warn!("rules: the job ended without an answer (its thread ended early)");
                let errors = vec![tl!("The rules on the server couldn't be read: the job stopped unexpectedly").to_string()];
                (RulesResult { account, errors, ..Default::default() }, true)
            }
        };
        self.rules.rx = None;
        let sending = std::mem::take(&mut self.rules.sending);
        let used = self.rules.used.take();
        // For a mailbox that has been closed since: its ids may name other things in this one.
        if self.rules.opening != self.session.openings() {
            log::info!("rules: the answer is for a mailbox that is no longer open; let go of");
            return;
        }
        // What was to be made and went nowhere goes with the next job: all of it when nothing went
        // out (no sign-in that covers it, or none at all), and else what the job stopped before. A
        // job that ended without a word may have sent it.
        if !ended_early {
            let told = result.uploaded.as_ref().map_or(&[][..], |u| u.outcomes.as_slice());
            rules_remote::not_sent(&mut self.session, &sending, told);
        }
        let mut errors = result.errors;
        if let Some((secret, removing)) = used {
            if result.auth_refused {
                // (Only the password the job went with: one typed meanwhile is the owner's newer word.)
                self.ews_password_refused_with(account, &secret);
            }
            // The owner's yes to remove Outlook's copy is spent once a change went with it.
            let went =
                result.uploaded.as_ref().is_some_and(|u| u.outcomes.iter().any(|o| o.result == mailcraft_model::remote_rules::RuleResult::Done));
            if removing && went {
                self.session.driver.rules.remove_outlook_copy.remove(&account);
            }
        }
        if let Some(tokens) = &result.tokens
            && !tokens.refresh.is_empty()
            && !self.signed_in_as_other(account, tokens)
        {
            self.remember("refresh", account, &tokens.refresh);
            if let Some(mail) = self.tokens.get_mut(&account) {
                mail.refresh = tokens.refresh.clone();
            }
        }
        let came = RulesCame {
            job_errors: !errors.is_empty(),
            consent_needed: result.consent_needed || result.outlook_copy,
            sign_in_refused: result.sign_in_refused,
            new_tokens: result.tokens.is_some(),
            denied: result.denied,
            unreadable: result.unreadable,
            uploaded: result.uploaded.as_ref(),
            download: result.download.as_ref(),
        };
        let lang = crate::i18n::current();
        let said = self.session.rules_answered(account, started, given, lang, &came);
        errors.extend(said.iter().map(|e| e.in_lang(lang)));
        self.note_problems_from("rules", account, &errors, None, false);
    }

    /// Ask the owner, once, when a job had a rule to send and the sign-in doesn't cover
    /// changing the rules: a question first, then Microsoft's page. Not while another dialog is
    /// up or File is open.
    fn rules_ask_tick(&mut self) {
        // (A question that went away unanswered is a no: `sync_ask_tick`.)
        self.sync_ask_tick();
        // (Working offline, Microsoft's page can't be had: the question waits.)
        // An Exchange server account's question about Outlook's copy that went away unanswered is a
        // no, until File › Info's Ask again.
        let asking_copy = matches!(&self.dialog, Some(crate::dialogs::Dialog::Confirm { command, .. }) if command == "ui.removeOutlookRules");
        if !asking_copy {
            let unanswered: Vec<Id> = self
                .session
                .driver
                .rules
                .perm
                .iter()
                .filter(|(account, perm)| **perm == Permission::Asking && self.session.mailbox.keeps_rules_on_exchange(**account))
                .map(|(account, _)| *account)
                .collect();
            for account in unanswered {
                self.session.driver.rules.declined(account);
            }
        }
        if let Some(account) = self.session.rules_question(&self.ask_window()) {
            if self.session.mailbox.keeps_rules_on_exchange(account) {
                self.ask_outlook_copy(account);
            } else {
                self.ask_sync(account);
            }
        }
    }

    /// Ask the owner whether Outlook's own copy of an Exchange server account's rules may be removed,
    /// so that the server takes MailCraft's changes (#2110). Nothing is removed without a yes. Not
    /// over another window.
    pub(crate) fn ask_outlook_copy(&mut self, account: Id) -> bool {
        if self.dialog.is_some() || self.signing_in.is_some() {
            return false;
        }
        let Some(address) = self.session.mailbox.account(account).map(|a| a.email.trim().to_string()) else { return false };
        let text = crate::i18n::fmt(
            tl!(
                "The Exchange server holds Outlook's copy of the rules of {address}, and it changes rules only once Outlook's copy of the rules is removed. The rules themselves stay on the server and go on running, and MailCraft shows them; what only Outlook's copy of the rules had, such as rules that run on one computer alone, is lost.\n\nUntil you allow it, new rules and changes stay on this computer and run here, and Outlook's copy of the rules is left as it is."
            ),
            &[("address", &address)],
        );
        let ask = crate::dialogs::Question::new(
            tl!("Outlook's Copy of the Rules"),
            text,
            tl!("Remove Outlook's Copy of the Rules"),
            serde_json::Value::Null,
        );
        self.session.driver.rules.asking(account);
        self.set_dialog(Some(crate::dialogs::Dialog::Confirm {
            command: "ui.removeOutlookRules".to_string(),
            params: serde_json::json!({"account": account}),
            ask: Box::new(ask),
        }));
        true
    }

    /// `ui.removeOutlookRules`: the owner said Outlook's copy of `account`'s rules may go. The next
    /// change that goes to the server removes it, and the rules that waited go then.
    pub(crate) fn remove_outlook_rules(&mut self, account: Id) -> Result<serde_json::Value, String> {
        if !self.session.mailbox.keeps_rules_on_exchange(account) {
            return Err(tl!("That account doesn't keep its rules on an Exchange server").to_string());
        }
        self.session.driver.rules.remove_outlook_copy.insert(account);
        self.session.driver.rules.allowed(account);
        self.rules_tick_at(now_ms());
        Ok(serde_json::json!({"allowed": true, "account": account}))
    }

    /// For a stand-in host (the screenshot example): every account that keeps rules on its
    /// server has them working, as if a job had changed them.
    #[doc(hidden)]
    pub fn stand_in_rules_work(&mut self) {
        let accounts = rules_remote::rule_accounts(&self.session.mailbox);
        self.session.driver.rules.working_all(&accounts);
    }

    /// The one question is put ([`crate::server_sync`]): the rules that wait for it are being
    /// asked about.
    pub(crate) fn rules_sync_asking(&mut self, account: Id) {
        if matches!(self.session.driver.rules.perm.get(&account), Some(Permission::Needed | Permission::Declined | Permission::Refused(_))) {
            self.session.driver.rules.perm.insert(account, Permission::Asking);
        }
    }

    /// The one question went away unanswered: the rules stay here, and nobody is asked again by
    /// itself (File › Info has Ask again).
    pub(crate) fn rules_sync_not_now(&mut self, account: Id) {
        if matches!(self.session.driver.rules.perm.get(&account), Some(Permission::Needed | Permission::Asking)) {
            self.session.driver.rules.perm.insert(account, Permission::Declined);
        }
    }

    /// The page signed in somebody else: the rules wait as they did.
    pub(crate) fn rules_sync_waits(&mut self, account: Id) {
        if self.session.driver.rules.perm.get(&account) == Some(&Permission::Asking) {
            self.session.driver.rules.perm.insert(account, Permission::Needed);
        }
    }

    /// Asked, and no: why, in a few words.
    pub(crate) fn rules_sync_refused(&mut self, account: Id, why: &str) {
        if matches!(self.session.driver.rules.perm.get(&account), Some(Permission::Needed | Permission::Asking | Permission::Declined)) {
            self.session.driver.rules.perm.insert(account, Permission::Refused(why.to_string()));
        }
    }

    /// The rules' part of File › Info's line about keeping in step with Outlook.
    pub(crate) fn rules_sync_part(&self, account: Id) -> Option<(String, bool, crate::server_sync::Perm)> {
        use crate::server_sync::Perm;
        let (line, again) = self.rules_line(account)?;
        let perm = match self.session.driver.rules.perm.get(&account) {
            Some(Permission::Asking) => Perm::Asking,
            Some(Permission::Given) | None => Perm::Fine,
            Some(_) => Perm::Waits,
        };
        Some((line, again, perm))
    }

    /// The owner allowed changing the mailbox's settings on Microsoft's page, for the rules or for
    /// the automatic replies: one permission for both, so the rules that waited for it go with the
    /// next job.
    pub(crate) fn rules_allowed(&mut self, account: Id) {
        self.session.driver.rules.allowed(account);
    }

    /// Why a rule of `account` that is to go to the server is still only on this computer, as the
    /// Rules window says it.
    pub(crate) fn rules_wait_reason(&self, account: Id) -> String {
        let exchange = self.session.mailbox.keeps_rules_on_exchange(account);
        match self.session.driver.rules.perm.get(&account) {
            Some(Permission::Needed | Permission::Asking) if exchange => {
                tl!("the server holds Outlook's copy of the rules: waiting for your answer (File › Info › Ask again)").to_string()
            }
            Some(Permission::Needed | Permission::Asking) => tl!("waiting for your permission to change the rules on the server").to_string(),
            Some(Permission::Declined | Permission::Denied) => tl!("not allowed on the server yet: File › Info › Ask again").to_string(),
            Some(Permission::Refused(why)) => why.clone(),
            Some(Permission::SignInOver(_)) => tl!("Microsoft no longer takes the sign-in").to_string(),
            Some(Permission::Given) | None => tl!("it goes to the server at the next connection").to_string(),
        }
    }

    /// What File › Info says under an account's card about its rules, and whether there is a way
    /// to ask again. `None` for an account whose server keeps no rules.
    pub(crate) fn rules_line(&self, account: Id) -> Option<(String, bool)> {
        let hosted = if self.session.mailbox.keeps_rules_on_exchange(account) {
            self.services.ews_rules.is_some()
        } else {
            self.services.graph_rules.is_some()
        };
        if !hosted {
            return None;
        }
        if !rules_remote::rule_accounts(&self.session.mailbox).contains(&account) {
            return None;
        }
        let shown = |why: &str| crate::forms::kit::shown(why, crate::server_sync::REASON_SHOWN);
        Some(match self.session.driver.rules.perm.get(&account) {
            Some(Permission::Given) => (tl!("Rules: kept on the server").to_string(), false),
            Some(Permission::Needed) => (tl!("Rules: waiting for your permission to keep them on the server").to_string(), true),
            Some(Permission::Asking) => (tl!("Rules: asking for your permission…").to_string(), false),
            Some(Permission::Declined | Permission::Denied) => {
                (tl!("Rules: not allowed on the server yet; new ones and changes stay on this computer").to_string(), true)
            }
            Some(Permission::Refused(why)) => {
                (crate::i18n::fmt(tl!("Rules: not allowed on the server ({why})"), &[("why", shown(why).as_str())]), true)
            }
            Some(Permission::SignInOver(_)) => (tl!("Rules: Microsoft no longer takes the sign-in").to_string(), true),
            None if self.session.driver.rules.unreadable.contains(&account) => {
                (tl!("Rules: the server's rules can't be read with this sign-in").to_string(), false)
            }
            None if self.session.driver.rules.read.contains(&account) => (tl!("Rules: the server's are shown").to_string(), false),
            None => (tl!("Rules: not read from the server yet").to_string(), false),
        })
    }
}
