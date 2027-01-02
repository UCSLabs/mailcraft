// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What a Send/Receive of an IMAP account brings, taken in the same way whether the run is the
//! Send/Receive under way ([`MailApp::sync_rx`]) or goes beside it, and which IMAP accounts may go
//! beside others at all (#1119; how many, and when, is [`crate::ews_push_lane`]'s).
//!
//! - A run beside the others never asks for anything: an account that needs its password typed, a
//!   page opened, or its Outbox sent through Microsoft Graph first waits for a turn of its own. An
//!   access token that has run out is renewed meanwhile, quietly.
//! - No two runs sign in to one server with one user name together: they would read and change the
//!   same mailbox.
//! - Two accounts of one server may. A server that then lets one of them in nowhere (some take only
//!   so many connections from an address) is not taken at its word: nothing is told of the account
//!   or its password, and it goes once the others at that server are over. Where the server itself
//!   said no, its accounts go one after another for as long as MailCraft is open; a server that
//!   wasn't reached, or a connection that broke, says nothing of how many it takes.

use std::sync::mpsc::{Receiver, TryRecvError};

use mailcraft_engine::cmd::account::{MAX_PIECES_TOGETHER, SyncTotals};
use mailcraft_engine::sync_driver::SignInFor;
use mailcraft_model::secret::Secret;
use mailcraft_model::sync::{SyncRequest, SyncResult, SyncStage};
use mailcraft_model::{AccountKind, Id, OAuth, OAuthProvider};
use serde_json::Value;

use crate::{MailApp, MailRun, SYNC_BATCH_MESSAGES};

/// What a run of an IMAP account has come to so far, and what it went with.
#[derive(Default)]
pub(crate) struct ImapSoFar {
    pub(crate) totals: SyncTotals,
    /// A piece said the server refused the sign-in.
    pub(crate) refused: bool,
    /// The password it went with, and whether the system was asked to remember it already.
    pub(crate) password: Option<Secret>,
    pub(crate) password_kept: bool,
    /// Who the account signed in as when it began ([`MailApp::signer`]): what a server says of the
    /// sign-in counts only while the account still does (#1556 review).
    pub(crate) signer: Option<String>,
    /// The outgoing server's own, with the credential key it was for (#1089).
    pub(crate) outgoing_password: Option<(String, Secret)>,
    /// The Outbox's mail was left out for want of the outgoing server's own password (#1089).
    pub(crate) outbox_left: bool,
    pub(crate) door: Door,
}

impl ImapSoFar {
    /// Whether the run went for the account that signs in as `signer` now.
    pub(crate) fn signs_in_as(&self, signer: Option<&str>) -> bool {
        signer.is_some() && self.signer.as_deref() == signer
    }
}

/// How the incoming server received a run.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Door {
    /// Another account's run was at that server when this one began.
    pub(crate) company: bool,
    /// It was asked, and it let the run in.
    asked: bool,
    let_in: bool,
    /// It let the run in nowhere while another account's was there: the run goes again by itself.
    pub(crate) not_now: bool,
    /// That was the server's own no.
    answered_no: bool,
}

/// What a few pieces taken in together say of the run.
pub(crate) struct Taken {
    pub(crate) account: Id,
    pub(crate) last: bool,
    /// They bring mail down: the server has been told what there was to tell.
    pub(crate) downloading: bool,
}

/// How a run that is over went.
#[derive(Clone, Copy)]
pub(crate) struct Over {
    /// Beside the first.
    pub(crate) beside: bool,
    /// Nobody asked for it.
    pub(crate) quiet: bool,
    /// Called off for what the owner did meanwhile, to go on at once.
    pub(crate) called_off: bool,
    /// The owner stopped it.
    pub(crate) stopped: bool,
}

/// How the password goes into a run's request ([`MailApp::add_mail_password`]).
pub(crate) enum PasswordIn {
    /// It is in; `outbox_left`: without the outgoing server's own, so that nothing is sent.
    Ready { outbox_left: bool },
    /// Not at hand: the incoming server's, or the outgoing server's own.
    Ask { outgoing: bool },
}

/// Whether an IMAP account can go beside the run under way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Beside {
    Now,
    /// Once its access token is renewed, which needs nobody.
    Renew,
    /// Not without asking, or not while the others are at its server: it waits its turn.
    Wait,
}

/// The pieces that wait, up to the last, while they bring little mail: taking in what came is what
/// takes the time, so they are taken in together (#991).
pub(crate) fn waiting(rx: &Receiver<SyncResult>) -> Result<Vec<SyncResult>, TryRecvError> {
    let piece = rx.try_recv()?;
    let mut new = piece.new_count();
    let mut pieces = vec![piece];
    while pieces.len() < MAX_PIECES_TOGETHER
        && new < SYNC_BATCH_MESSAGES
        && pieces.last().is_some_and(|piece| piece.partial)
        && let Ok(piece) = rx.try_recv()
    {
        new = new.saturating_add(piece.new_count());
        pieces.push(piece);
    }
    Ok(pieces)
}

impl MailApp {
    /// What the Send/Receive under way has come to, taken out to be added to ([`Self::put_so_far`]).
    pub(crate) fn take_so_far(&mut self) -> ImapSoFar {
        ImapSoFar {
            totals: std::mem::take(&mut self.sync_totals),
            refused: std::mem::take(&mut self.sync_refused),
            password: self.sync_password.take(),
            password_kept: self.sync_password_kept,
            signer: self.sync_signer.take(),
            outgoing_password: self.sync_outgoing_password.take(),
            outbox_left: std::mem::take(&mut self.sync_outbox_left),
            door: std::mem::take(&mut self.sync_door),
        }
    }

    pub(crate) fn put_so_far(&mut self, so_far: ImapSoFar) {
        (self.sync_totals, self.sync_refused, self.sync_door) = (so_far.totals, so_far.refused, so_far.door);
        (self.sync_password, self.sync_password_kept, self.sync_signer) = (so_far.password, so_far.password_kept, so_far.signer);
        (self.sync_outgoing_password, self.sync_outbox_left) = (so_far.outgoing_password, so_far.outbox_left);
    }

    /// What a run of `account` that goes with `request` begins with.
    pub(crate) fn so_far_of(&self, account: Id, request: &SyncRequest, outbox_left: bool) -> ImapSoFar {
        let outgoing = request.smtp_password.clone().filter(|password| !password.is_empty());
        ImapSoFar {
            password: Some(request.password.clone()),
            // (A run that only sends word of the incoming server's password: nothing to keep.)
            password_kept: request.send_only,
            signer: self.signer(account),
            outgoing_password: outgoing.and_then(|password| self.session.mailbox.account(account).map(|a| (Self::secret_key("smtp", a), password))),
            outbox_left,
            door: Door { company: self.imap_company(account, host_of(&request.account).as_deref()), ..Door::default() },
            ..ImapSoFar::default()
        }
    }

    /// The accounts whose IMAP runs are under way.
    fn imap_running(&self) -> impl Iterator<Item = Id> + '_ {
        let first = match &self.sync_rx {
            Some(MailRun::Imap { account, .. }) => Some(*account),
            _ => None,
        };
        first.into_iter().chain(self.ews_extra.iter().filter(|run| run.is_imap()).map(|run| run.account))
    }

    /// The host `account`'s mail comes from, as one name for one server.
    fn imap_host(&self, account: Id) -> Option<String> {
        self.session.mailbox.account(account).filter(|a| a.kind == AccountKind::Imap).and_then(host_of)
    }

    /// `account`'s run is about to go with `request`.
    pub(crate) fn note_imap_went_to(&mut self, account: Id, request: &SyncRequest) {
        self.imap_went_to.insert(account, (host_of(&request.account), request.account.login().to_lowercase()));
    }

    /// The server the run of `account` under way is at, which an edit of the account since doesn't
    /// change.
    fn imap_run_host(&self, account: Id) -> Option<String> {
        self.imap_went_to.get(&account).and_then(|(host, _)| host.clone())
    }

    /// Whether the IMAP run of an account other than `account` is at `host`.
    fn imap_company(&self, account: Id, host: Option<&str>) -> bool {
        host.is_some() && self.imap_running().any(|other| other != account && self.imap_run_host(other).as_deref() == host)
    }

    /// Whether a run of `account` may be at its server together with those under way: not with the
    /// user name another has there, nor at a server whose accounts go one after another.
    pub(crate) fn imap_may_go(&self, account: Id) -> bool {
        let Some(host) = self.imap_host(account) else { return true };
        let one_at_a_time = self.imap_one_at_a_time.contains(&host) || self.imap_alone.contains(&account);
        if one_at_a_time && self.imap_company(account, Some(&host)) {
            return false;
        }
        // (Nor beside one that is to be there alone.)
        let alone = |other: Id| other != account && self.imap_alone.contains(&other) && self.imap_run_host(other).as_ref() == Some(&host);
        if self.imap_running().any(alone) {
            return false;
        }
        let Some(login) = self.session.mailbox.account(account).map(|a| a.login().to_lowercase()) else { return true };
        let own = (Some(host), login);
        !self.imap_running().any(|other| other != account && self.imap_went_to.get(&other) == Some(&own))
    }

    /// Whether `account`, an IMAP account, can go beside the run under way, having asked nobody.
    pub(crate) fn imap_beside(&self, account: Id, quiet: bool) -> Beside {
        let Some(a) = self.session.mailbox.account(account).filter(|a| a.kind == AccountKind::Imap) else { return Beside::Wait };
        if self.services.sync.is_none() || !self.imap_may_go(account) || (quiet && !self.can_sync_quietly(account)) {
            return Beside::Wait;
        }
        if a.goa.is_some() {
            return Beside::Now;
        }
        if let Some(oauth) = &a.oauth {
            let refresh = self.kept_refresh(account);
            if self.graph_sends_first(account, oauth, &a.email, refresh.is_some()) && self.waiting_looked(account) > 0 {
                return Beside::Wait;
            }
            return match self.token_for_run(account) {
                Some(_) => Beside::Now,
                None if refresh.is_some() && self.services.sign_in.is_some() && !self.imap_renewed.contains(&account) => Beside::Renew,
                None => Beside::Wait,
            };
        }
        let by = if quiet { self.session.quiet_run(account) } else { Some(SignInFor::Owner) };
        let password = by.is_some_and(|by| self.mail_password(account, by).is_some());
        // (One nobody asked for brings the mail in without it, and leaves the Outbox, #1089.)
        let outgoing = quiet || !a.outgoing_own_sign_in || self.outgoing_password_at_hand(account) || self.waiting_looked(account) == 0;
        if password && outgoing { Beside::Now } else { Beside::Wait }
    }

    fn outgoing_password_at_hand(&self, account: Id) -> bool {
        self.outgoing_passwords.contains_key(&account) || self.remembered("smtp", account).is_some()
    }

    /// The refresh token kept for `account`, in memory or with the operating system.
    pub(crate) fn kept_refresh(&self, account: Id) -> Option<Secret> {
        let kept = self.tokens.get(&account).map(|t| t.refresh.clone()).filter(|r| !r.is_empty());
        kept.or_else(|| self.remembered("refresh", account)).filter(|r| !r.is_empty())
    }

    /// The access token a run of `account` can go with now. Good for the whole run: Microsoft ends
    /// an IMAP session the moment its token runs out, folders still to go. ponytail: ten minutes
    /// covers a run; a longer first download still meets the end, and the next run renews.
    /// (A run that goes on after its Send/Receive already renewed once goes with the token it has,
    /// refused or not: a second refusal waits for the next Send/Receive, #1844 review.)
    pub(crate) fn token_for_run(&self, account: Id) -> Option<Secret> {
        let retried = self.token_retried.contains(&account);
        let good = self.tokens.get(&account).filter(|t| t.fresh_for(mailcraft_time::now(), 600) || (retried && !t.access.is_empty()));
        good.map(|t| t.access.clone())
    }

    /// Whether what waits in `account`'s Outbox goes through Microsoft Graph, before its IMAP run
    /// ([`MailApp::start_sync`]). (Never a personal account's: Microsoft takes its mail through
    /// Graph and then bounces it, #2603. Its SMTP leg sends it.)
    pub(crate) fn graph_sends_first(&self, account: Id, oauth: &OAuth, address: &str, refresh: bool) -> bool {
        oauth.provider == OAuthProvider::Microsoft
            && !oauth.is_personal(address)
            && refresh
            && !self.session.driver.calendar.consent_needed.contains(&account)
            && self.services.graph.is_some()
    }

    /// Put the password `account` goes with `by` into `request`, and the outgoing server's own
    /// where it has one (#1089): from memory or the operating system, asking nobody.
    pub(crate) fn add_mail_password(&mut self, account: Id, by: SignInFor, quiet: bool, request: &mut SyncRequest) -> PasswordIn {
        let Some(password) = self.mail_password(account, by) else { return PasswordIn::Ask { outgoing: false } };
        self.passwords.insert(account, password.clone());
        request.password = password;
        let own = self.session.mailbox.account(account).map(|a| (a.outgoing_own_sign_in, a.outgoing_login().to_string()));
        if let Some((true, login)) = own {
            request.smtp_username = Some(login);
            // A run with nothing to send never needs the outgoing server's password: asking
            // for it there would hold up receiving mail (#1089).
            if !request.outbox.is_empty() {
                if !self.outgoing_passwords.contains_key(&account)
                    && let Some(pw) = self.remembered("smtp", account)
                {
                    self.outgoing_passwords.insert(account, pw);
                }
                match self.outgoing_passwords.get(&account).cloned() {
                    Some(pw) => request.smtp_password = Some(pw),
                    // A run nobody asked for doesn't open a dialog: it brings the mail in, and
                    // what waits to go waits for the owner's Send/Receive.
                    None if quiet => {
                        request.outbox.clear();
                        return PasswordIn::Ready { outbox_left: true };
                    }
                    None => return PasswordIn::Ask { outgoing: true },
                }
            }
        }
        PasswordIn::Ready { outbox_left: false }
    }

    /// Renew the access token of `account`, which waits its turn, while others are read. Nothing is
    /// said of it in the status line, which is the run's under way, and no page opens: a renewal
    /// that comes to nothing is made again, and told, in the account's own turn. Once in a turn.
    pub(crate) fn renew_beside(&mut self, account: Id) {
        self.imap_renewed.insert(account);
        let Some((oauth, address)) = self.session.mailbox.account(account).and_then(|a| a.oauth.clone().map(|oauth| (oauth, a.email.clone()))) else {
            return;
        };
        let Some(refresh) = self.kept_refresh(account) else { return };
        let line = self.session.sync_status.clone();
        if self.begin_sign_in(account, oauth, &address, refresh.to_string(), true, false).is_err() {
            log::warn!("send/receive: the renewal of a sign-in beside a run didn't start");
        }
        self.session.sync_status = line;
    }

    /// Take in pieces of a run of `whose` that came together, and add to `so_far` what they say.
    pub(crate) fn take_imap(&mut self, whose: Id, mut pieces: Vec<SyncResult>, so_far: &mut ImapSoFar) -> Taken {
        let account = pieces.first().map_or(whose, |piece| piece.account);
        let last = pieces.last().is_some_and(|piece| !piece.partial);
        let downloading = pieces.iter().any(|piece| !piece.folders.is_empty());
        let host = self.imap_run_host(account);
        for piece in &mut pieces {
            so_far.door.asked |= piece.step.as_ref().is_some_and(|step| step.stage == SyncStage::Connecting);
            so_far.door.let_in |= piece.signed_in;
            if so_far.door.asked && !so_far.door.let_in && turned_away(piece) && (so_far.door.company || self.imap_company(account, host.as_deref()))
            {
                (so_far.door.not_now, so_far.door.answered_no) = (true, piece.answered_no);
                leave_unsaid(piece);
            }
        }
        let signed_in = pieces.iter().any(|piece| piece.step.as_ref().is_some_and(|step| step.stage.signed_in()));
        self.note_sign_in_of(account, &pieces, so_far, signed_in);
        for piece in &pieces {
            self.note_said_problems(account, piece.problems(), false);
        }
        match mailcraft_engine::cmd::account::apply_sync_parts(&mut self.session, &mut so_far.totals, pieces) {
            // New mail doesn't ask the taskbar for attention: KDE and Windows keep the button lit
            // until the window is clicked, and a first download lit it all day. System
            // notifications (R7.1) are how new mail is announced; reminders still ask.
            Ok(answer) => {
                // Mail whose rules waited for time to read it, acted on now (`alerts`).
                crate::alerts::downloaded(self, &answer);
                // What the engine added after taking it in (a snooze given up): the run's
                // own problems did not include it, and the owner is to be told.
                let said: Vec<String> =
                    answer["said"].as_array().map(|all| all.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
                if !said.is_empty() {
                    self.note_sync_problems(account, &said, false);
                }
            }
            Err(e) => {
                self.status(e.to_string());
                self.session.driver.sending.doubted(account);
            }
        }
        Taken { account, last, downloading }
    }

    /// What `pieces` of `account`'s run say of its sign-in, taken in before their mail is: the mark
    /// that the owner has to sign in again (#1556), and the password worth remembering.
    fn note_sign_in_of(&mut self, account: Id, pieces: &[SyncResult], so_far: &mut ImapSoFar, signed_in: bool) {
        // (Pieces of a run for the sign-in the account had before, its address, user name or
        // server edited while the run was under way, say nothing of its sign-in now.)
        let ours = so_far.signs_in_as(self.signer(account).as_deref())
            && self
                .session
                .mailbox
                .account(account)
                .is_some_and(|a| pieces.iter().all(|piece| piece.email.is_empty() || a.email.trim().eq_ignore_ascii_case(piece.email.trim())));
        let refused = ours && pieces.iter().any(mailcraft_host::imap::sign_in_refused);
        so_far.refused |= refused;
        // Said as soon as it is known, even when the run ends without its last piece (#1556).
        // (Not of an access token this program can renew: it ran out, and the owner has
        // nothing to do. The renewal says so when the provider turns that down too.)
        // (The outgoing server's refusal of a sign-in of its own is said apart, for only that
        // password is forgotten; the account has one to give again all the same.)
        let (own_outgoing, only_sends) =
            self.session.mailbox.account(account).map_or((false, false), |a| (a.outgoing_own_sign_in, a.incoming.is_none()));
        let outgoing_refused = ours
            && own_outgoing
            && (so_far.totals.smtp_auth_refused == Some(true) || pieces.iter().any(|piece| piece.smtp_auth_refused == Some(true)));
        // (Nor of a password with another at hand to go on with: one the owner gave since, which
        // hasn't been tried, or the one from before, which no server called wrong.)
        let used = so_far.password.as_deref();
        let another = self.password_typed_since(account, used) || self.gives_password_back(account, false, used);
        let used = so_far.outgoing_password.as_ref().map(|(_, used)| &**used);
        let outgoing_another = used.zip(self.outgoing_passwords.get(&account)).is_some_and(|(used, now)| **now != *used)
            || self.gives_password_back(account, true, used);
        if (refused && !another && !self.token_may_be_renewed(account)) || (outgoing_refused && !outgoing_another) {
            self.note_sign_in_needed(account, true);
        }
        if signed_in {
            self.keep_accepted(account, so_far);
        }
        // The server let the run in: the sign-in went through (#1556). For an account that only
        // sends, that is the outgoing server; and not while mail waits for want of its password.
        let let_in = signed_in || (only_sends && pieces.iter().any(|piece| piece.smtp_signed_in == Some(true)));
        if let_in && ours && !so_far.refused && !outgoing_refused && !so_far.outbox_left {
            self.note_sign_in_needed(account, false);
        }
    }

    /// The server let a run in that has come `so_far`: the password it went with is worth
    /// remembering (when the owner lets it be), at once, so that a run that has a problem later
    /// or is cut short by closing MailCraft keeps it all the same (#802). The system is asked
    /// once a run at most (a store that can't keep it is asked again by the next run, as it was
    /// by the end of one), not when it holds that password already (a round by itself comes
    /// every few minutes), and never after a piece of the run said a sign-in was refused: the
    /// end of such a run forgets it. Remembering switched on during the run counts from its
    /// next piece. Only the password the run went with, while it is still the one in memory: one
    /// typed since (in Account Settings, say) has not been tried, and the next run tries it.
    pub(crate) fn keep_accepted(&mut self, account: Id, so_far: &mut ImapSoFar) {
        if so_far.refused || so_far.password_kept {
            return;
        }
        if let Some(sent) = &so_far.password {
            so_far.password_kept = self.ui.remember_sign_in;
            self.keep_password_sent(account, sent);
        }
    }

    /// A run of `account` is over, its answer all taken in and its place given up: what it said of
    /// the sign-in, what is told of it, and what follows.
    pub(crate) fn imap_run_over(&mut self, account: Id, mut so_far: ImapSoFar, over: Over) {
        let Over { beside, quiet, called_off, stopped } = over;
        // (Only this account's run ends the one retry it had: another account's leaves it,
        // #1844 review. A run called off to go on at once keeps it: the run that goes on is
        // the same Send/Receive, and a second refusal there waits for the next one.)
        let retried = if called_off { self.token_retried.contains(&account) } else { self.token_retried.remove(&account) };
        self.imap_alone.remove(&account);
        let mut totals = std::mem::take(&mut so_far.totals);
        // The owner asked for this one, and is asked in turn.
        if !quiet && self.session.password_question(account).is_some() {
            let asks = self.password_ask_again.get_or_insert_default();
            asks.retain(|a| *a != account);
            asks.push_back(account);
        }
        let own_outgoing = self.session.mailbox.account(account).is_some_and(|a| a.outgoing_own_sign_in);
        let refused = so_far.refused;
        let verdict = mailcraft_host::imap::Verdict::of(refused, &totals, own_outgoing);
        // The outgoing password is kept once that server took it (#1089), even when the run
        // was called off later: a run whose SMTP sign-in never happened proves nothing,
        // whatever the incoming server did. Only for the sign-in the run used: one whose name
        // changed while it was under way is another's (`smtp_key`).
        let smtp_key = self.session.mailbox.account(account).map(|a| Self::secret_key("smtp", a));
        if let Some((key, sent)) = &so_far.outgoing_password
            && smtp_key.as_ref() == Some(key)
        {
            if verdict.keep_outgoing {
                self.keep_outgoing_password_sent(account, sent);
            }
            // A refusal of the outgoing server's own password forgets that one (#1089): only the
            // password that run used, for the sign-in it used; one saved in Account Settings while
            // it was under way is newer and is kept.
            if verdict.forget_outgoing {
                self.forget_wrong_password(account, true, sent);
            }
        }
        if refused {
            // Forget the password so the next try asks again, and the access token so the next
            // try renews it. (The token is kept for a run called off to go on after this
            // Send/Receive's one renewal: the run that goes on uses it rather than renewing a
            // second time, #1844 review.)
            if verdict.forget {
                self.forget_refused_sign_in(account, &so_far, called_off && retried);
            }
        } else if totals.errors.is_empty() && !so_far.door.not_now {
            // It went through: this password is worth remembering, if no piece said so before.
            if verdict.keep {
                self.keep_accepted(account, &mut so_far);
            }
            // And nothing is left of the last run's problems.
            self.note_sync_problems(account, &[], true);
        }
        // Mail left in the Outbox for want of the outgoing password is said once, among the
        // account's problems, however many quiet runs leave it there (#1089).
        if so_far.outbox_left {
            let line = tl!("Mail in the Outbox waits: the outgoing server's password is needed. Use Send/Receive.").to_string();
            if !self.account_problem_lines(account).contains(&line) {
                self.keep_sync_problems(account, std::slice::from_ref(&line));
            }
        }
        self.say_sign_in_troubles(account);
        if so_far.door.not_now {
            if !stopped {
                return self.imap_goes_later(account, quiet, so_far.door.answered_no);
            }
            // (The owner stopped it: that is what is told of it.)
            totals.stopped = true;
            self.session.sync_progress.end(account, true);
        }
        // (The line is the first run's while there is one.)
        if !beside || !self.run_under_way() {
            let summary = self.sync_summary_said(account, totals.summary_in(crate::i18n::current()));
            self.status(summary);
        }
        self.note_pushed(account);
        self.graph_switch_after_sync(account, totals.failed() && !totals.stopped && !called_off);
        // (Not after the owner stopped the run.)
        if refused && !retried && !called_off && !totals.stopped {
            if beside {
                // Renewed beside the others too, and the run made again, once.
                if self.kept_refresh(account).is_some() && self.session.mailbox.account(account).is_some_and(|a| a.oauth.is_some()) {
                    self.imap_renewed.remove(&account);
                    self.token_retried.insert(account);
                    self.put_in_line(account, quiet);
                }
            } else {
                self.retry_refused_token(account, quiet);
            }
        }
    }

    /// `account`'s run got in nowhere at its server while another account's was there: this one is
    /// last in line, to go alone. When the server itself said no (`answered_no`), its accounts go
    /// one after another from now on.
    fn imap_goes_later(&mut self, account: Id, quiet: bool, answered_no: bool) {
        self.imap_alone.insert(account);
        if answered_no && let Some(host) = self.imap_run_host(account) {
            log::info!("send/receive: a server let one account in nowhere while another was there; its accounts go one after another");
            self.imap_one_at_a_time.insert(host);
        } else {
            log::info!("send/receive: one account of a server got in nowhere while another was there; it goes again alone");
        }
        if !self.session.driver.round.is_queued(account) {
            self.session.driver.round.queue.push_back((account, quiet));
        }
        self.session.sync_progress.wait(account);
    }
}

/// The host `account`'s mail comes from, as one name for one server.
fn host_of(account: &mailcraft_model::Account) -> Option<String> {
    account.incoming.as_ref().map(|server| server.host.trim().trim_end_matches('.').to_ascii_lowercase()).filter(|host| !host.is_empty())
}

/// Whether `piece` ends a run whose incoming server let it in nowhere, without saying in so many
/// words that the password is wrong, and with nothing said of the outgoing server that would be
/// left out with it.
fn turned_away(piece: &SyncResult) -> bool {
    !piece.partial
        && !piece.stopped
        && !piece.errors.is_empty()
        && piece.auth_refused != Some(true)
        && piece.smtp_auth_refused != Some(true)
        && piece.smtp_sign_in_unclear.is_none()
}

/// Take what `piece` says went wrong out of it: the run goes again. (It isn't the account's last
/// piece either, as Send/Receive Progress has it.)
fn leave_unsaid(piece: &mut SyncResult) {
    piece.errors.clear();
    piece.said.clear();
    piece.sign_in_unclear = None;
    piece.partial = true;
}
