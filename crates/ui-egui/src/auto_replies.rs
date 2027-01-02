// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File › Info › Automatic Replies in the window, for the accounts that sign in with Microsoft:
//! the dialog in classic Outlook's shape, the line in File › Info and the status bar that say
//! when replies are going out, and the jobs that read and change them on the server.
//!
//! **Jobs.** The engine says what to ask (`account.automaticReplies`, `account.setAutomaticReplies`)
//! and takes what came back in (`sync.applyAutomaticReplies`); the host does the asking on a
//! background thread ([`crate::Services::graph_auto_replies`]): a token of its own (the
//! calendar's to read them, `mailcraft_net::oauth::refresh_graph`; one for changing the
//! mailbox's settings to change them, `mailcraft_net::oauth::refresh_graph_replies`), then
//! Graph's `GET` and `PATCH` of the mailbox settings' automatic replies. They are read when the dialog opens, when File › Info
//! is shown, and every so often while the window is open, so that the status bar can say they
//! are on; never while working offline, and never while something else of the account's is
//! being asked (a Send/Receive, a sign-in, the calendar's job).
//!
//! **The permission.** Reading them takes the `MailboxSettings.Read` a sign-in asks for.
//! Changing them takes `MailboxSettings.ReadWrite`, which a new sign-in's page asks for beside the
//! rest (#661): for an account that signed in before, the first change that finds the sign-in
//! without it is held, the window asks the owner the one question of [`crate::server_sync`], and
//! Microsoft's page asks for it with what the to-dos take (`ui.allowSync`); the change goes once it
//! is given and is dropped, and said, when it isn't. File › Info shows whether it was given, with
//! Ask again. Nothing else waits on it: mail, the calendar and the working hours go on as they were.
//!
//! **Another mailbox.** Everything here is about the accounts of the mailbox that is open (by
//! id): when another takes its place, all of it is forgotten, and an answer still on its way is
//! thrown away.
//!
//! **Exchange server accounts** (#2110) have the same dialog, line and status bar: their host
//! ([`crate::Services::ews_auto_replies`]) reads them with EWS `GetUserOofSettings` and changes
//! them with `SetUserOofSettings` of what it has just read (`mailcraft_ews::oof`), at the
//! account's own server and with its password, which the window has (typed for Send/Receive, or
//! remembered): no sign-in page and no permission to ask for. A password the server turns down is
//! forgotten as for Send/Receive.
//!
//! **What a server says** is the engine's to make text of: the replies are shown as plain text in
//! plain text fields, never as a page, and what the owner types goes up as simple HTML.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Receiver;

use egui::{RichText, Ui, vec2};
use mailcraft_engine::cmd::auto_replies::{Known, is_ews, reply_accounts};
use mailcraft_engine::sync_driver::{RepliesCame, RepliesFacts, auto_replies::Change as AutoChange};
use mailcraft_model::auto_replies::{AutoReplies, AutoReplyStatus, EwsAutoRepliesRequest, ExternalAudience};
use mailcraft_model::{Account, Id};
use serde_json::{Value, json};

use crate::forms::kit;
use crate::graph_fetch::SignedInWith;
use crate::task_sync::fingerprint;
use crate::theme::{Tokens, regular};
use crate::{MailApp, Tokens as SignIn, now_ms};

/// How wide the dialog is, and how many lines its reply fields show.
pub const WIDTH: f32 = 560.0;
pub(crate) const REPLY_ROWS: usize = 7;

/// What the host is asked to do with one account's automatic replies
/// ([`crate::Services::graph_auto_replies`]).
pub struct AutoRepliesJob {
    pub account: Account,
    /// The account's sign-in settings, with the application id filled in.
    pub oauth: mailcraft_model::OAuth,
    /// The account's refresh token: the job gets its own token with it.
    pub refresh: String,
    /// What to change first, in Graph's names (`account.setAutomaticReplies`' answer); `None`
    /// only reads them. A change takes a token for `MailboxSettings.ReadWrite`; a read takes the
    /// calendar's, which reads the settings.
    pub change: Option<AutoReplies>,
    pub cancel: Arc<AtomicBool>,
}

/// What the host of an Exchange server account is asked to do with its automatic replies
/// ([`crate::Services::ews_auto_replies`]).
pub struct EwsAutoRepliesJob {
    /// Where the account's server is, whose mailbox it is, and the change to make first.
    pub request: EwsAutoRepliesRequest,
    /// The account's password, as for a run ([`crate::ews_mail::EwsJob::secret`]): it goes only
    /// to the request's server.
    pub secret: mailcraft_model::secret::Secret,
    pub cancel: Arc<AtomicBool>,
}

/// What an [`AutoRepliesJob`] (or an [`EwsAutoRepliesJob`]) came to. Never an error as a whole: every trouble is said.
#[derive(Default)]
pub struct AutoRepliesResult {
    pub account: Id,
    /// The refresh token is the account's newest.
    pub tokens: Option<SignIn>,
    /// The automatic replies as the server has them after the job, when they could be read.
    pub setting: Option<AutoReplies>,
    /// A change was asked for and the server took it.
    pub changed: bool,
    /// A change was asked for and the sign-in doesn't cover changing the mailbox's settings:
    /// nothing was sent, and the owner is to be asked for that permission.
    pub write_consent_needed: bool,
    /// A change was asked for with the permission, and the server still said no: the
    /// organisation keeps them.
    pub write_denied: bool,
    /// The sign-in covers none of the mailbox's settings: the owner is to sign in again.
    pub consent_needed: bool,
    /// The sign-in itself is no longer taken.
    pub sign_in_refused: bool,
    /// An Exchange server account's password was turned down by its server.
    pub auth_refused: bool,
    /// What went wrong otherwise, in a few words; empty when nothing did.
    pub error: String,
}

/// The job under way, in the window. What is remembered between looks (when each account was
/// last asked, the change that waits, where the permission stands, what is the matter) is the
/// engine's ([`mailcraft_engine::sync_driver::AutoRepliesDriver`]).
#[derive(Default)]
pub struct AutoRepliesSync {
    /// The job under way: for which account, the change it makes, the [`fingerprint`] of the
    /// refresh token it was given, and the answer to come.
    rx: Option<(Id, Option<AutoReplies>, u64, Receiver<AutoRepliesResult>)>,
    /// Who an Exchange server account's job signed in as, with which password: only that one is
    /// forgotten when the server turns it down.
    used: Option<SignedInWith>,
    /// The mailbox opening all of this is about ([`mailcraft_engine::Session::openings`]).
    opening: u64,
    /// How many changes of each account its server took.
    taken: HashMap<Id, u64>,
    /// Why each account's last change didn't reach its server, as it was said.
    not_taken: HashMap<Id, String>,
}

pub(crate) use mailcraft_engine::sync_driver::{Permission, RepliesTrouble as Trouble};

/// Why a change the owner asked for didn't reach the server: said as "Your automatic replies
/// weren't changed" and then the reason, each translated once ([`crate::i18n::with_reason`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Unchanged {
    /// The window works offline.
    Offline,
    /// The sign-in doesn't cover changing them, and the owner is being asked.
    NeedsPermission,
    /// The organisation keeps them.
    Denied,
    /// The question went away unanswered, or the owner said no.
    NotAllowed,
    /// The sign-in doesn't read the mailbox's settings.
    SignInToRead,
    /// The sign-in itself is no longer taken.
    SignInOver,
    /// What went wrong otherwise, in the words it came in.
    Failed(String),
    /// Nothing more is known than that they weren't.
    Unknown,
}

impl Unchanged {
    /// What the owner is told.
    pub(crate) fn said(&self) -> String {
        let heading = tl!("Your automatic replies weren't changed");
        let reason = match self {
            Unchanged::Offline => tlc!("why automatic replies weren't changed", "you are working offline."),
            Unchanged::NeedsPermission => {
                tlc!("why automatic replies weren't changed", "MailCraft needs your permission first (File › Accounts › Automatic Replies).")
            }
            Unchanged::Denied => tlc!("why automatic replies weren't changed", "your organisation doesn't let MailCraft change them."),
            Unchanged::NotAllowed => tlc!("why automatic replies weren't changed", "MailCraft wasn't allowed to change them."),
            Unchanged::SignInToRead => {
                tlc!("why automatic replies weren't changed", "sign in again to let MailCraft read them (File › Accounts › Automatic Replies).")
            }
            Unchanged::SignInOver => tlc!("why automatic replies weren't changed", "Microsoft no longer takes your sign-in."),
            Unchanged::Failed(why) => why.as_str(),
            Unchanged::Unknown => return heading.to_string(),
        };
        crate::i18n::with_reason(heading, reason)
    }
}

impl AutoRepliesSync {
    /// Whether a job is in flight.
    pub fn busy(&self) -> bool {
        self.rx.is_some()
    }

    /// Whether a job for `account` is in flight, and whether it changes them.
    pub(crate) fn busy_for(&self, account: Id) -> Option<bool> {
        self.rx.as_ref().filter(|(a, ..)| *a == account).map(|(_, change, ..)| change.is_some())
    }
}

impl MailApp {
    /// Whether this build can reach any server's automatic replies (none in the browser).
    pub(crate) fn auto_replies_hosted(&self) -> bool {
        self.services.graph_auto_replies.is_some() || self.services.ews_auto_replies.is_some()
    }

    /// Whether this build can reach `account`'s automatic replies: an Exchange server account's
    /// through its EWS host, a Microsoft account's through Graph's.
    pub(crate) fn auto_replies_hosted_for(&self, account: Id) -> bool {
        if is_ews(&self.session.mailbox, account) { self.services.ews_auto_replies.is_some() } else { self.services.graph_auto_replies.is_some() }
    }

    /// What is known of `account`'s automatic replies.
    pub(crate) fn auto_replies_known(&self, account: Id) -> Option<&Known> {
        self.session.auto_replies.get(&account)
    }

    /// Whether a change of `account`'s replies is on its way to its server: being sent, waiting
    /// for the job under way, or held for the owner's permission.
    pub(crate) fn auto_replies_on_way(&self, account: Id) -> bool {
        let driver = &self.session.driver.auto_replies;
        self.auto_replies.busy_for(account) == Some(true) || driver.waiting.contains_key(&account) || driver.held.contains_key(&account)
    }

    /// Where `account`'s automatic replies stand now, once they are read: Off, On until you turn
    /// them off, Scheduled from when to when, or On until when.
    pub(crate) fn auto_replies_now(&self, account: Id) -> Option<String> {
        self.auto_replies_known(account).map(|known| state_now(self, known))
    }

    /// The refresh token a job for `account` is given.
    fn auto_replies_refresh(&self, account: &Account) -> String {
        let kept = self.tokens.get(&account.id).map(|t| t.refresh.clone()).filter(|r| !r.is_empty());
        kept.or_else(|| self.remembered("refresh", account.id)).unwrap_or_default().to_string()
    }

    /// Read every account's automatic replies when they are due, and start a change the owner
    /// made. Called every frame. (Public for a host's tests.) What is due is the engine's to say
    /// ([`mailcraft_engine::Session::auto_replies_due`]); this starts the job on the host.
    pub fn auto_replies_tick_at(&mut self, now: f64) -> bool {
        self.auto_replies_forget_if_replaced();
        self.auto_replies_ask_tick();
        let facts = RepliesFacts { reachable: self.auto_replies_hosted(), running: self.auto_replies.rx.is_some(), busy: self.job_busy() };
        let tokens = &self.tokens;
        let look = self.session.auto_replies_due(&facts, |account| tokens.get(&account).map(|t| t.refresh.to_string()), now);
        if look.dropped {
            // Nothing goes up later that the owner asked for before working offline.
            self.status(Unchanged::Offline.said());
        }
        for plan in look.plans {
            if self.start_auto_replies_job(plan.account, plan.change, now) {
                return true;
            }
        }
        false
    }

    pub(crate) fn auto_replies_tick(&mut self, ctx: &egui::Context) {
        self.auto_replies_tick_at(now_ms());
        if self.auto_replies.rx.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }

    /// A change of `account`'s replies didn't reach its server: `said` in the status bar, and on
    /// the form it was made on ([`Draft::fill`]).
    fn auto_replies_not_taken(&mut self, account: Id, said: String) {
        self.auto_replies.not_taken.insert(account, said.clone());
        self.status(said);
    }

    /// Hand the host a job for `account`: read its replies, after changing them as `change` says.
    fn start_auto_replies_job(&mut self, account: Id, change: Option<AutoReplies>, now: f64) -> bool {
        if is_ews(&self.session.mailbox, account) {
            return self.start_ews_auto_replies_job(account, change, now);
        }
        let Some(owner) = self.session.mailbox.account(account).cloned() else { return false };
        let Some(oauth) = owner.oauth.clone() else { return false };
        let refresh = self.auto_replies_refresh(&owner);
        if refresh.is_empty() {
            // (Nothing to renew with yet: Send/Receive signs in first.)
            if change.is_some() {
                self.auto_replies_not_taken(account, tl!("Sign in with Send/Receive first, then change your automatic replies.").to_string());
            }
            return false;
        }
        let changing = change.is_some();
        let given = fingerprint(&refresh);
        let job = AutoRepliesJob { account: owner, oauth: self.effective_oauth(oauth), refresh, change: change.clone(), cancel: Default::default() };
        let Some(host) = self.services.graph_auto_replies.as_ref() else { return false };
        self.auto_replies.rx = Some((account, change, given, host(job)));
        self.note_job_sign_in(crate::jobs::JobKind::AutoReplies, account);
        self.session.auto_replies_started(account, now);
        if changing {
            self.session.sync_status = tl!("Changing your automatic replies…").to_string();
        }
        true
    }

    /// Hand the EWS host a job for the Exchange server account `account`, with its password: none
    /// at hand, nothing goes (Send/Receive asks for it).
    fn start_ews_auto_replies_job(&mut self, account: Id, change: Option<AutoReplies>, now: f64) -> bool {
        if self.services.ews_auto_replies.is_none() {
            return false;
        }
        let Some(secret) = self.ews_secret(account).filter(|secret| !secret.is_empty()) else {
            if change.is_some() {
                let said = tl!("Type the account's password with Send/Receive first, then change your automatic replies.");
                self.auto_replies_not_taken(account, said.to_string());
            }
            return false;
        };
        let request = match mailcraft_engine::cmd::auto_replies::ews_request(&self.session, account, change.clone()) {
            Ok(request) => request,
            Err(e) => {
                log::warn!("automatic replies: {e}");
                return false;
            }
        };
        let changing = change.is_some();
        let job = EwsAutoRepliesJob { request, secret: secret.clone().into(), cancel: Default::default() };
        let Some(host) = self.services.ews_auto_replies.as_ref() else { return false };
        self.auto_replies.rx = Some((account, change, 0, host(job)));
        self.note_job_sign_in(crate::jobs::JobKind::AutoReplies, account);
        self.auto_replies.used = Some(self.ews_signs_in_with(account, &secret));
        self.session.auto_replies_started(account, now);
        if changing {
            self.session.sync_status = tl!("Changing your automatic replies…").to_string();
        }
        true
    }

    /// After the engine ran `id`: what the window does with `account.automaticReplies` (reads
    /// them on the server) and `account.setAutomaticReplies` (changes them there).
    pub(crate) fn auto_replies_after(&mut self, id: &str, r: Result<Value, String>) -> Result<Value, String> {
        let Ok(v) = &r else { return r };
        match id {
            "account.automaticReplies" => {
                if let Some(account) = v.pointer("/ask/account").and_then(Value::as_u64) {
                    self.auto_replies_read_now(account);
                }
            }
            "account.setAutomaticReplies" => {
                let account = v.get("account").and_then(Value::as_u64).unwrap_or(0);
                let change = v.get("change").cloned().map(|c| AutoReplies::from_graph(&c)).unwrap_or_default();
                self.auto_replies_change(account, change)?;
            }
            _ => {}
        }
        r
    }

    /// The window was asked to read `account`'s replies (`account.automaticReplies`): at once,
    /// when nothing else is under way, else at the next chance.
    pub(crate) fn auto_replies_read_now(&mut self, account: Id) {
        if self.auto_replies.busy_for(account).is_some() {
            return;
        }
        self.session.driver.auto_replies.read_now(account);
        self.auto_replies_tick_at(now_ms());
    }

    /// The window was asked to change `account`'s replies (`account.setAutomaticReplies`). When
    /// the permission is known to be missing, the owner is asked for it first and the change
    /// waits for the answer.
    pub(crate) fn auto_replies_change(&mut self, account: Id, change: AutoReplies) -> Result<(), String> {
        if !self.auto_replies_hosted_for(account) {
            return Err(tl!("This build can't reach the server to change automatic replies. Use the desktop app.").to_string());
        }
        match self.session.auto_replies_change(account, change.clone()) {
            AutoChange::Offline => return Err(crate::send_receive::said()),
            // The owner is being asked already: this change is the one that goes once he allows it.
            AutoChange::Held => {}
            AutoChange::MustAsk => {
                if self.dialog.is_some() || self.signing_in.is_some() || !self.ask_sync_again(account) {
                    return Err(tl!("MailCraft needs your permission to change your automatic replies first: File › Accounts › Automatic Replies.")
                        .to_string());
                }
                self.session.driver.auto_replies.hold(account, change);
            }
            AutoChange::Queued => {
                self.auto_replies_tick_at(now_ms());
            }
        }
        Ok(())
    }

    /// The job answered: keep the refresh token, take in what the server has, and say how a
    /// change went. (Public for a host's tests.)
    pub fn poll_auto_replies(&mut self) {
        self.auto_replies_forget_if_replaced();
        let Some((account, change, given, rx)) = &self.auto_replies.rx else { return };
        let (account, given) = (*account, *given);
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                AutoRepliesResult { account, error: tl!("Reading the automatic replies stopped unexpectedly").to_string(), ..Default::default() }
            }
        };
        let change = change.clone();
        self.auto_replies.rx = None;
        let used = self.auto_replies.used.take();
        if result.auth_refused
            && let Some(used) = used
        {
            // (Only the password the job went with: one typed meanwhile is the owner's newer word.)
            self.ews_password_refused_with(account, &used);
        }
        if change.is_some() {
            self.session.sync_status.clear();
        }
        // Only for the sign-in the job was started with: else the answer is
        // let go of whole. Its replies and its refusals are another mailbox's than the account's now.
        if !self.job_sign_in_held(crate::jobs::JobKind::AutoReplies, account) {
            if change.is_some() {
                self.status(Unchanged::Unknown.said());
            }
            return;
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
        let came = RepliesCame {
            setting: result.setting.as_ref(),
            new_tokens: result.tokens.is_some(),
            changed: result.changed,
            write_consent_needed: result.write_consent_needed,
            write_denied: result.write_denied,
            consent_needed: result.consent_needed,
            sign_in_refused: result.sign_in_refused,
            error: &result.error,
        };
        // (An answer for an account removed meanwhile changes nothing.)
        let Some(answer) = self.session.auto_replies_answered(account, given, now_ms(), &came) else { return };
        let trouble = answer.trouble;
        let mut asked = false;
        if answer.ask {
            // The owner is asked, once, by itself; the change goes when he allows it. When he can't
            // be asked now (another window, a sign-in under way), the change is dropped and said:
            // a later Ask again never sends a change made long before. A change is the owner's
            // own doing: it is asked about even when the question was closed earlier for another
            // of the four (#661).
            let free = self.dialog.is_none() && self.signing_in.is_none();
            asked = free && if change.is_some() { self.ask_sync_again(account) } else { self.ask_sync(account) };
            if let Some(change) = change.clone().filter(|_| asked) {
                self.session.driver.auto_replies.hold(account, change);
            }
        }
        if change.is_none() || asked {
            return;
        }
        if result.changed {
            let taken = self.auto_replies.taken.entry(account).or_default();
            *taken = taken.saturating_add(1);
        }
        // A change the owner asked for: said whichever way it went. When the read after it failed,
        // what is known is from before it: what was set is the change's (#2255 review).
        let set = change.as_ref().and_then(|c| c.status).filter(|_| result.setting.is_none());
        let said = if result.changed {
            let known = self.auto_replies_known(account);
            let on = match set {
                Some(status) => status == AutoReplyStatus::AlwaysEnabled,
                None => known.is_some_and(|k| k.on_at(self.session.now())),
            };
            let scheduled = set.or(known.map(|k| k.status)) == Some(AutoReplyStatus::Scheduled);
            if on {
                tl!("Automatic replies are on").to_string()
            } else if scheduled {
                tl!("Automatic replies are set for the time range you chose").to_string()
            } else {
                tl!("Automatic replies are off").to_string()
            }
        } else {
            let unchanged = if result.write_consent_needed {
                Unchanged::NeedsPermission
            } else if result.write_denied {
                Unchanged::Denied
            } else {
                match &trouble {
                    Some(Trouble::SignInToRead) => Unchanged::SignInToRead,
                    Some(Trouble::SignInOver(_)) => Unchanged::SignInOver,
                    Some(Trouble::Failed(why)) => Unchanged::Failed(why.clone()),
                    None => Unchanged::Unknown,
                }
            };
            let said = unchanged.said();
            self.auto_replies.not_taken.insert(account, said.clone());
            said
        };
        self.status(said);
    }

    /// Forget everything about the mailbox that was open when another has taken its place: its
    /// accounts are other accounts, whatever their ids. A job's answer still on its way is
    /// thrown away, and a change that waited never goes.
    pub(crate) fn auto_replies_forget_if_replaced(&mut self) {
        let opening = self.session.openings();
        if self.auto_replies.opening != opening {
            // (A change of the old mailbox's that was under way said so in the status bar.)
            if self.auto_replies.rx.as_ref().is_some_and(|(_, change, ..)| change.is_some())
                && self.session.sync_status == tl!("Changing your automatic replies…")
            {
                self.session.sync_status.clear();
            }
            self.auto_replies = AutoRepliesSync { opening, ..Default::default() };
        }
    }

    /// A sign-in on Microsoft's page went through for `account` (any kind: Send/Receive's,
    /// Connect Microsoft, a permission's): a sign-in that didn't read the mailbox's settings may
    /// now, so they are read again.
    pub(crate) fn auto_replies_signed_in_on_page(&mut self, account: Id) {
        self.session.driver.auto_replies.signed_in_on_page(account);
    }

    /// The owner allowed changing the mailbox's settings on Microsoft's page ([`crate::server_sync`]):
    /// the automatic replies no longer wait for it, and the change that waited goes now.
    pub(crate) fn auto_replies_allowed(&mut self, account: Id) {
        let driver = &mut self.session.driver.auto_replies;
        if matches!(driver.perm.get(&account), Some(Permission::Needed | Permission::Asking | Permission::Declined | Permission::Refused(_))) {
            driver.perm.remove(&account);
        }
        if let Some(change) = driver.held.remove(&account) {
            driver.waiting.insert(account, change);
            self.auto_replies_tick_at(now_ms());
        }
    }

    /// (A question that went away unanswered is a no: `sync_ask_tick`.)
    fn auto_replies_ask_tick(&mut self) {
        self.sync_ask_tick();
    }

    /// The one question is put: a change that waits for it is being asked about.
    pub(crate) fn auto_replies_sync_asking(&mut self, account: Id) {
        let driver = &mut self.session.driver.auto_replies;
        if matches!(driver.perm.get(&account), Some(Permission::Needed | Permission::Declined | Permission::Refused(_))) {
            driver.asking(account);
        }
    }

    /// The one question went away unanswered: the change that waited for it is dropped, and said.
    pub(crate) fn auto_replies_sync_not_now(&mut self, account: Id) {
        let driver = &mut self.session.driver.auto_replies;
        if matches!(driver.perm.get(&account), Some(Permission::Needed | Permission::Asking)) {
            driver.answered_no(account, Permission::Declined);
        }
        if driver.drop_held(account) {
            self.auto_replies_not_taken(account, Unchanged::NotAllowed.said());
        }
    }

    /// The page signed in somebody else: the question waits as it did, but a change that waited
    /// for it is dropped and said, as for a no, so that a later yes never sends a change made long
    /// before.
    pub(crate) fn auto_replies_sync_waits(&mut self, account: Id) {
        let driver = &mut self.session.driver.auto_replies;
        if driver.perm.get(&account) == Some(&Permission::Asking) {
            driver.needed(account);
        }
        if driver.drop_held(account) {
            self.auto_replies_not_taken(account, Unchanged::Failed(tl!("you signed in as somebody else").to_string()).said());
        }
    }

    /// Asked, and no: why, in a few words (said once, for all four). The change that waited is
    /// dropped.
    pub(crate) fn auto_replies_sync_refused(&mut self, account: Id, why: &str) {
        let driver = &mut self.session.driver.auto_replies;
        if matches!(driver.perm.get(&account), Some(Permission::Needed | Permission::Asking | Permission::Declined)) {
            driver.answered_no(account, Permission::Refused(why.to_string()));
        }
        driver.drop_held(account);
    }

    /// The automatic replies' part of File › Info's line about keeping in step with Outlook:
    /// whether MailCraft may change them. `None` while nothing is known of it.
    pub(crate) fn auto_replies_sync_part(&self, account: Id) -> Option<(String, bool, crate::server_sync::Perm)> {
        use crate::server_sync::Perm;
        if !self.auto_replies_hosted_for(account) {
            return None;
        }
        if !reply_accounts(&self.session.mailbox).contains(&account) {
            return None;
        }
        let shown = |why: &str| kit::shown(why, crate::server_sync::REASON_SHOWN);
        Some(match self.session.driver.auto_replies.perm.get(&account)? {
            Permission::Given => (tl!("Automatic replies: MailCraft may change them").to_string(), false, Perm::Fine),
            Permission::Needed | Permission::Declined => {
                (tl!("Automatic replies: changing them waits for your permission").to_string(), true, Perm::Waits)
            }
            Permission::Asking => (tl!("Automatic replies: asking for your permission to change them…").to_string(), false, Perm::Asking),
            Permission::Denied => (tl!("Automatic replies: your organisation doesn't let MailCraft change them").to_string(), false, Perm::Waits),
            Permission::Refused(why) => {
                (crate::i18n::fmt(tl!("Automatic replies: changing them not allowed ({why})"), &[("why", shown(why).as_str())]), true, Perm::Waits)
            }
            // (The automatic replies keep a sign-in that is over as their trouble, never here.)
            Permission::SignInOver(_) => return None,
        })
    }

    /// Sign in again for `account` (its sign-in doesn't read the mailbox's settings, or is over):
    /// the provider's page. Their replies are read again once it is done.
    pub(crate) fn auto_replies_sign_in(&mut self, account: Id) -> Result<Value, String> {
        let answer = self.run("ui.connectMicrosoft", json!({"account": account}))?;
        self.session.driver.auto_replies.sign_in_again(account);
        Ok(answer)
    }

    /// Whether `account` is an Exchange server account whose replies wait to be read for want of
    /// its password (none typed for Send/Receive, none remembered): said where they are shown,
    /// never by itself (#2255 review).
    pub(crate) fn auto_replies_need_password(&self, account: Id) -> bool {
        is_ews(&self.session.mailbox, account)
            && self.auto_replies_known(account).is_none()
            && self.auto_replies.busy_for(account).is_none()
            && self.ews_secret(account).is_none_or(|secret| secret.is_empty())
    }

    /// The accounts whose automatic replies go out now, for the status bar.
    pub(crate) fn auto_replies_on(&self) -> Vec<Id> {
        let now = self.session.now();
        reply_accounts(&self.session.mailbox).into_iter().filter(|a| self.auto_replies_known(*a).is_some_and(|k| k.on_at(now))).collect()
    }

    /// For a stand-in host (the screenshot example): `account`'s replies as a server has them,
    /// and whether changing them is allowed (else it waits for the owner's permission).
    #[doc(hidden)]
    pub fn stand_in_auto_replies(&mut self, account: Id, setting: &AutoReplies, allowed: bool) -> Result<Value, String> {
        let params = json!({"account": account, "setting": setting});
        let answer = self.session.run("sync.applyAutomaticReplies", &params).map_err(|e| e.to_string())?;
        // (A host that never answers, so that File › Accounts and the status bar have them.)
        if is_ews(&self.session.mailbox, account) {
            if self.services.ews_auto_replies.is_none() {
                self.services.ews_auto_replies = Some(Box::new(|_| std::sync::mpsc::channel().1));
            }
        } else if self.services.graph_auto_replies.is_none() {
            self.services.graph_auto_replies = Some(Box::new(|_| std::sync::mpsc::channel().1));
        }
        let driver = &mut self.session.driver.auto_replies;
        driver.trouble.remove(&account);
        driver.perm.insert(account, if allowed { Permission::Given } else { Permission::Needed });
        driver.started(account, now_ms());
        Ok(answer)
    }
}

/// Where `known` replies stand now, in a few words.
fn state_now(app: &MailApp, known: &Known) -> String {
    let when = |at: mailcraft_time::Timestamp| {
        let wall = app.session.zone().wall(at);
        format!("{} {}", crate::dates::medium(wall.date), wall.time_short(app.session.prefs.twelve_hour))
    };
    let now = app.session.now();
    match (known.status, known.start, known.end) {
        (AutoReplyStatus::Disabled, ..) => tl!("Off").to_string(),
        (AutoReplyStatus::AlwaysEnabled, ..) => tl!("On until you turn them off").to_string(),
        (AutoReplyStatus::Scheduled, Some(start), Some(end)) if start > now => {
            crate::i18n::fmt(tl!("Scheduled {start} – {end}"), &[("start", &when(start)), ("end", &when(end))])
        }
        (AutoReplyStatus::Scheduled, _, Some(end)) if end > now => crate::i18n::fmt(tl!("On until {end}"), &[("end", &when(end))]),
        // (The server keeps them scheduled once their time is over, and sends none.)
        (AutoReplyStatus::Scheduled, _, Some(_)) => tl!("Off: their time range has ended").to_string(),
        (AutoReplyStatus::Scheduled, ..) => tl!("During a time range").to_string(),
    }
}

/// Which tab of the dialog is in front.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Inside,
    Outside,
}

/// Automatic Replies, on File › Accounts' tab of theirs or in their window: it only collects what
/// the owner wants, then runs `account.setAutomaticReplies`.
#[derive(Clone)]
pub struct Draft {
    pub account: Id,
    /// Who it is for, as the title says.
    pub address: String,
    /// Send automatic replies (else don't).
    pub on: bool,
    /// Only during the time range below.
    pub ranged: bool,
    pub start_date: String,
    pub start_time: String,
    pub end_date: String,
    pub end_time: String,
    pub tab: Tab,
    pub internal: String,
    pub external: String,
    /// Reply to people outside the organisation at all, and to which of them.
    pub outside: bool,
    pub contacts_only: bool,
    /// Whether the fields were filled from what the server has (else from nothing, while it is
    /// read).
    pub filled: bool,
    pub error: String,
    /// The first field takes the keyboard once.
    focus: bool,
    /// What [`Draft::params`] said once the fields were filled: anything else is a change that
    /// isn't saved (File › Accounts asks about it, #798).
    filled_params: Option<Value>,
    /// The fields as they were filled last, or as they were saved: one that differs was changed
    /// here, and stays when the server's setting is another.
    was: Option<Box<Draft>>,
    /// The server's setting the fields were filled from.
    from: Option<Known>,
    /// Save sent a change from here: the fields stay as saved until it is no longer on its way,
    /// whatever a read brings meanwhile.
    sent: Option<Sent>,
}

/// What a [`Draft`] was before its Save, or before the first of several that wait to go together,
/// for when the server doesn't take the change.
#[derive(Clone)]
struct Sent {
    /// How many changes the server had taken.
    taken: u64,
    was: Option<Box<Draft>>,
    from: Option<Known>,
}

impl Draft {
    /// For `{"account"}` (default: the first account that has automatic replies here); `None`
    /// when the engine refuses (no such account, or one that has none), and the refusal is said
    /// as any command's is.
    pub fn open(app: &mut MailApp, params: &Value) -> Option<Draft> {
        let mut asked = json!({});
        if let Some(account) = params.get("account").filter(|v| !v.is_null()) {
            asked["account"] = account.clone();
        }
        let answer = app.run("account.automaticReplies", asked).ok()?;
        let account = answer.get("account").and_then(Value::as_u64)?;
        let address = app.session.mailbox.account(account).map(|a| a.email.trim().to_string()).unwrap_or_default();
        let mut draft = Draft {
            account,
            address,
            on: false,
            ranged: false,
            start_date: String::new(),
            start_time: String::new(),
            end_date: String::new(),
            end_time: String::new(),
            tab: Tab::Inside,
            internal: String::new(),
            external: String::new(),
            outside: true,
            contacts_only: false,
            filled: false,
            error: String::new(),
            focus: false,
            filled_params: None,
            was: None,
            from: None,
            sent: None,
        };
        draft.default_range(app);
        draft.fill(app);
        Some(draft)
    }

    /// The time range a new one starts with: from the next whole hour, for a week.
    fn default_range(&mut self, app: &MailApp) {
        let zone = app.session.zone();
        let now = app.session.now();
        let start = now.saturating_add(3_600 - now.rem_euclid(3_600));
        let end = start.saturating_add(7 * 86_400);
        (self.start_date, self.start_time) = wall(app, zone, start);
        (self.end_date, self.end_time) = wall(app, zone, end);
    }

    /// Fill the fields from what is known, once it is, and again whenever that is another setting
    /// (their window or Outlook changed it): what was changed here meanwhile stays, and the rest
    /// is as the server has it, so that a Save never puts an older setting back.
    pub(crate) fn fill(&mut self, app: &MailApp) {
        if self.sent.is_some() && app.auto_replies_on_way(self.account) {
            return;
        }
        if let Some(sent) = self.sent.take() {
            if app.auto_replies.taken.get(&self.account).copied().unwrap_or_default() == sent.taken {
                // It wasn't taken: what was saved is a change again, beside any made since.
                self.error = app.auto_replies.not_taken.get(&self.account).cloned().unwrap_or_else(|| Unchanged::Unknown.said());
                if let Some(was) = sent.was {
                    self.filled_as(*was);
                }
            } else {
                // Taken: what was known before it, still there when the read after it failed, is
                // older than what was saved.
                self.from = sent.from;
            }
        }
        let Some(known) = app.auto_replies_known(self.account).filter(|known| self.from.as_ref() != Some(*known)) else { return };
        let was = self.was.take();
        let mut server = was.as_deref().unwrap_or(self).clone();
        server.set_to(app, known);
        match was {
            Some(was) => self.take_unchanged(&was, &server),
            None => self.set_to(app, known),
        }
        self.from = Some(known.clone());
        self.filled_as(server);
        if !self.changed() {
            // (The server has it all: a change said not to have got there did.)
            self.error.clear();
        }
    }

    /// The fields count as filled with what `now` has.
    fn filled_as(&mut self, now: Draft) {
        self.filled_params = Some(now.params());
        self.was = Some(Box::new(Draft { was: None, sent: None, ..now }));
    }

    /// The fields as `known` has them.
    fn set_to(&mut self, app: &MailApp, known: &Known) {
        let zone = app.session.zone();
        self.on = known.status != AutoReplyStatus::Disabled;
        self.ranged = known.status == AutoReplyStatus::Scheduled;
        if let Some(start) = known.start {
            (self.start_date, self.start_time) = wall(app, zone, start);
        }
        if let Some(end) = known.end {
            (self.end_date, self.end_time) = wall(app, zone, end);
        }
        self.internal = known.internal.clone();
        self.external = known.external.clone();
        self.outside = known.audience != ExternalAudience::None;
        self.contacts_only = known.audience == ExternalAudience::ContactsOnly;
        self.filled = true;
    }

    /// Each field that is still as it `was` becomes the `server`'s.
    fn take_unchanged(&mut self, was: &Draft, server: &Draft) {
        fn take<T: PartialEq + Clone>(now: &mut T, was: &T, server: &T) {
            if now == was {
                now.clone_from(server);
            }
        }
        take(&mut self.on, &was.on, &server.on);
        take(&mut self.ranged, &was.ranged, &server.ranged);
        take(&mut self.start_date, &was.start_date, &server.start_date);
        take(&mut self.start_time, &was.start_time, &server.start_time);
        take(&mut self.end_date, &was.end_date, &server.end_date);
        take(&mut self.end_time, &was.end_time, &server.end_time);
        take(&mut self.internal, &was.internal, &server.internal);
        take(&mut self.external, &was.external, &server.external);
        take(&mut self.outside, &was.outside, &server.outside);
        take(&mut self.contacts_only, &was.contacts_only, &server.contacts_only);
    }

    /// Whether something was changed since the fields were filled from the server's setting.
    /// (Whether it can be saved now or not: what was typed is kept, and asked about, while the
    /// window is offline or waits for a sign-in.)
    pub(crate) fn changed(&self) -> bool {
        self.filled && self.filled_params.as_ref() != Some(&self.params())
    }

    /// Whether the time range, when it is asked for, is a date and a time at each end.
    fn dates_ok(&self) -> bool {
        !self.on
            || !self.ranged
            || (kit::date_ok(&self.start_date, true)
                && kit::date_ok(&self.end_date, true)
                && kit::time_ok(&self.start_time, true)
                && kit::time_ok(&self.end_time, true))
    }

    /// Set them on the server, as OK does: `true` when that went through, else why not is on the
    /// form.
    pub(crate) fn save(&mut self, app: &mut MailApp) -> bool {
        // (An answer that came in this very pass counts too.)
        self.fill(app);
        if !self.editable(app) || !self.dates_ok() {
            return false;
        }
        let taken = app.auto_replies.taken.get(&self.account).copied().unwrap_or_default();
        app.auto_replies.not_taken.remove(&self.account);
        match app.run("account.setAutomaticReplies", self.params()) {
            Ok(_) => {
                // (Kept as saved while the change is on its way, not filled again from what the
                // server had before it.)
                self.error.clear();
                let before = self.sent.take().unwrap_or_else(|| Sent { taken, was: self.was.take(), from: self.from.take() });
                self.filled_as(self.clone());
                (self.sent, self.from) = (Some(before), None);
                // (With no password or sign-in to send it with, it is known by now not to go.)
                self.fill(app);
                self.error.is_empty()
            }
            Err(e) => {
                self.error = e;
                false
            }
        }
    }

    /// What `account.setAutomaticReplies` is given.
    pub fn params(&self) -> Value {
        let status = match (self.on, self.ranged) {
            (false, _) => AutoReplyStatus::Disabled,
            (true, false) => AutoReplyStatus::AlwaysEnabled,
            (true, true) => AutoReplyStatus::Scheduled,
        };
        let audience = match (self.outside, self.contacts_only) {
            (false, _) => ExternalAudience::None,
            (true, true) => ExternalAudience::ContactsOnly,
            (true, false) => ExternalAudience::All,
        };
        let mut params = json!({
            "account": self.account,
            "status": status.code(),
            "internal": self.internal,
            "external": self.external,
            "audience": audience.code(),
        });
        if status == AutoReplyStatus::Scheduled {
            params["start"] = json!(kit::stamp(&self.start_date, &self.start_time));
            params["end"] = json!(kit::stamp(&self.end_date, &self.end_time));
        }
        params
    }

    /// Draw it. `true` when it is done with (OK went through, or Cancel).
    pub fn show(&mut self, app: &mut MailApp, ui: &mut Ui) -> bool {
        // Hebrew: lines start at the right edge.
        crate::rtl::body(ui, |ui| self.contents(app, ui))
    }

    fn contents(&mut self, app: &mut MailApp, ui: &mut Ui) -> bool {
        self.fill(app);
        let t = Tokens::get(ui.ctx());
        let mut pass = kit::Pass::new(ui, &app.session, &mut self.focus);
        let trouble = app.session.driver.auto_replies.trouble.get(&self.account).cloned();
        let perm = app.session.driver.auto_replies.perm.get(&self.account).cloned();
        ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
        // What stands in the way, and the way past it.
        if let Some(trouble) = &trouble {
            let (text, sign_in) = match trouble {
                Trouble::SignInToRead => (
                    tl!(
                        "MailCraft needs you to sign in again to read your automatic replies: Microsoft's page opens in your browser. Mail and your calendar work as they are meanwhile."
                    )
                    .to_string(),
                    true,
                ),
                Trouble::SignInOver(_) => (tl!("Microsoft no longer takes your sign-in. Sign in again to read and change your automatic replies.").to_string(), true),
                Trouble::Failed(why) => (crate::i18n::fmt(tl!("Your automatic replies couldn't be read: {error}"), &[("error", why)]), false),
            };
            notice(ui, &t, &text, |ui| {
                if sign_in {
                    let button = ui.add_enabled(app.signing_in.is_none() && !app.offline(), egui::Button::new(tl!("Sign In Again")));
                    app.hit.add("autoRepliesSignIn", self.account, button.rect);
                    if button.clicked()
                        && let Err(e) = app.auto_replies_sign_in(self.account)
                    {
                        self.error = e;
                    }
                }
            });
        } else if perm == Some(Permission::Denied) {
            notice(ui, &t, tl!("Your organisation doesn't let MailCraft change your automatic replies. Ask your administrator."), |_| {});
        } else if let Some(Permission::Needed | Permission::Declined | Permission::Refused(_)) = &perm {
            let text = match &perm {
                Some(Permission::Refused(why)) => crate::i18n::fmt(
                    tl!("Changing your automatic replies wasn't allowed ({why}). Press OK to ask again: Microsoft's page opens in your browser."),
                    &[("why", kit::shown(why, 120).as_str())],
                ),
                _ => tl!(
                    "Changing your automatic replies needs your permission, once: when you press OK, Microsoft's page opens in your browser to ask you. Reading them doesn't need it."
                )
                .to_string(),
            };
            notice(ui, &t, &text, |_| {});
        }
        if !self.filled && trouble.is_none() && app.auto_replies_need_password(self.account) {
            notice(ui, &t, tl!("The account's password is needed first: press Send/Receive and type it"), |_| {});
        } else if !self.filled && trouble.is_none() {
            ui.label(RichText::new(tl!("Reading your automatic replies from the server…")).color(t.text_dim));
        } else if app.offline() {
            ui.label(RichText::new(crate::send_receive::said()).color(t.text_dim));
        }
        let editable = self.editable(app);
        ui.add_enabled_ui(editable, |ui| {
            if ui.radio(!self.on, tl!("Don't send automatic replies")).clicked() {
                self.on = false;
            }
            if ui.radio(self.on, tl!("Send automatic replies")).clicked() {
                self.on = true;
            }
            ui.add_enabled_ui(self.on, |ui| {
                crate::rtl::line(ui, |ui| {
                    ui.add_space(22.0);
                    ui.checkbox(&mut self.ranged, tl!("Only send during this time range:"));
                });
                ui.add_enabled_ui(self.ranged, |ui| {
                    for (label, key, date, time) in [
                        (tl!("Start time:"), "start", &mut self.start_date, &mut self.start_time),
                        (tl!("End time:"), "end", &mut self.end_date, &mut self.end_time),
                    ] {
                        crate::rtl::line(ui, |ui| {
                            ui.add_space(44.0);
                            let (r, _) = ui.allocate_exact_size(vec2(70.0, kit::ROW_H), egui::Sense::hover());
                            let (at, anchor) = crate::rtl::start_anchor(r);
                            ui.painter().text(at, anchor, label, regular(13.0), t.text);
                            pass.date(ui, ("autoReplies", key, "date"), date, true);
                            pass.time(ui, ("autoReplies", key, "time"), time, true, None);
                        });
                    }
                });
                ui.add_space(4.0);
                ui.label(tl!("Each sender gets one automatic reply, with the message below:"));
                crate::rtl::line(ui, |ui| {
                    if ui.selectable_label(self.tab == Tab::Inside, tl!("Inside My Organization")).clicked() {
                        self.tab = Tab::Inside;
                    }
                    let outside = if self.outside { tl!("Outside My Organization (On)") } else { tl!("Outside My Organization (Off)") };
                    if ui.selectable_label(self.tab == Tab::Outside, outside).clicked() {
                        self.tab = Tab::Outside;
                    }
                });
                ui.separator();
                match self.tab {
                    Tab::Inside => {
                        kit::multiline(ui, ("autoReplies", "internal"), &mut self.internal, REPLY_ROWS);
                    }
                    Tab::Outside => {
                        ui.checkbox(&mut self.outside, tl!("Reply to people outside my organization"));
                        ui.add_enabled_ui(self.outside, |ui| {
                            crate::rtl::line(ui, |ui| {
                                ui.add_space(22.0);
                                if ui.radio(self.contacts_only, tl!("Only my contacts")).clicked() {
                                    self.contacts_only = true;
                                }
                                if ui.radio(!self.contacts_only, tl!("Everyone outside my organization")).clicked() {
                                    self.contacts_only = false;
                                }
                            });
                            kit::multiline(ui, ("autoReplies", "external"), &mut self.external, REPLY_ROWS - 2);
                        });
                    }
                }
            });
        });
        kit::error(ui, &self.error);
        let dates_ok = self.dates_ok();
        let changing = app.auto_replies.busy_for(self.account) == Some(true);
        let footer = kit::footer(ui, tl!("OK"), editable && dates_ok && !changing, false);
        if footer.cancel {
            return true;
        }
        (footer.ok || pass.submit) && editable && dates_ok && self.save(app)
    }

    /// Whether File › Accounts' Save would save it now (#798): it may be changed, its dates are
    /// right and in order, and no change of it is on its way to the server.
    pub(crate) fn can_save(&self, app: &MailApp) -> bool {
        self.editable(app) && self.dates_ok() && self.range_ok() && app.auto_replies.busy_for(self.account) != Some(true)
    }

    /// Whether the time range, when it is asked for and its dates are right, ends after it starts.
    pub(crate) fn range_ok(&self) -> bool {
        !self.on || !self.ranged || !self.dates_ok() || kit::stamp(&self.start_date, &self.start_time) < kit::stamp(&self.end_date, &self.end_time)
    }

    /// Whether the owner may change anything in it, and say OK: only once the server's setting
    /// is here (what is left as it is must stay as the server has it, and nothing typed is
    /// written over when it comes), with a sign-in that reads them, while not asking for the
    /// permission, and not offline.
    pub(crate) fn editable(&self, app: &MailApp) -> bool {
        let trouble = app.session.driver.auto_replies.trouble.get(&self.account);
        let asking = app.session.driver.auto_replies.perm.get(&self.account) == Some(&Permission::Asking);
        self.filled && !matches!(trouble, Some(Trouble::SignInToRead | Trouble::SignInOver(_))) && !asking && !app.offline()
    }

    /// The dialog's title: whose replies they are.
    pub fn title(&self) -> String {
        if self.address.is_empty() {
            tl!("Automatic Replies").to_string()
        } else {
            crate::i18n::fmt(tl!("Automatic Replies - {address}"), &[("address", &self.address)])
        }
    }
}

/// A date and a time of day as the dialog's fields show them.
fn wall(app: &MailApp, zone: mailcraft_time::Zone, at: mailcraft_time::Timestamp) -> (String, String) {
    let wall = zone.wall(at);
    (wall.date.iso(), wall.time_short(app.session.prefs.twelve_hour))
}

/// A band across the top of the dialog that says what stands in the way, with its button.
fn notice(ui: &mut Ui, t: &Tokens, text: &str, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new().fill(t.panel).stroke(egui::Stroke::new(1.0, t.border)).corner_radius(6.0).inner_margin(egui::Margin::same(10)).show(
        ui,
        |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(text).color(t.text));
            add(ui);
        },
    );
    ui.add_space(4.0);
}

/// The status bar's word while replies go out for some account, as Outlook's: a click opens the
/// dialog for the first.
pub(crate) fn status_item(app: &mut MailApp, ui: &mut Ui, t: &Tokens, size: f32) {
    let Some(first) = app.auto_replies_on().first().copied() else { return };
    let link = ui.link(RichText::new(tl!("Automatic Replies")).size(size).color(t.orange));
    app.hit.add("autoRepliesOn", first, link.rect);
    if link.on_hover_text(tl!("Your mailbox is sending automatic replies. Click to change them.")).clicked() {
        let _ = app.run("ui.dialog", json!({"name": "automaticReplies", "account": first}));
    }
    ui.add_space(10.0);
}
