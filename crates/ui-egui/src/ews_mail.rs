// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! An Exchange server account kept in step through Exchange Web Services (#252, E6), in the
//! window: its Send/Receive, and the password it goes with. Its messages are fetched whole as a
//! Microsoft account's are ([`crate::graph_fetch`]).
//!
//! The engine says what a run reads (`sync.ewsRequest`) and takes in what it brings
//! ([`apply_ews_mail`]); the host does the talking in between ([`crate::Services::ews`]) and hands
//! the run back in pieces, the folder list first, then a page of a folder at a time. A run goes in
//! the place of an IMAP one ([`MailRun`]), so that it waits its turn in a round, Cancel stops it,
//! Skip and Send/Receive Progress know it, and a round that starts by itself every few minutes
//! takes it along.
//!
//! **The password** is what the owner types when the first run asks for it. It is kept in memory
//! until the app closes (`MailApp::passwords`), never in the mailbox file, a log or a command's
//! params, and goes to the server the account names now: a change of that address forgets it
//! ([`MailApp::secret_key`]). It is remembered with the operating system, when the owner lets it
//! be, by the Add Account page and by a run as soon as the server has answered it with its
//! folders or its mail (#802). A password the server turns down (a 401) is forgotten, so that the
//! next Send/Receive asks again rather than send it once more; a round by itself leaves the
//! account out until the owner asks for its Send/Receive. The window asks for it again at once
//! when the run was the owner's (the first one after Add Account among them), and the status bar
//! offers Sign In Again until a password is typed (#971).
//!
//! **A certificate** the system doesn't trust, or one that is not the one trusted for the account,
//! stops the run at its first request, before the password goes: the account says it needs the
//! certificate question (`EwsMailResult::untrusted`) and nothing is repeated by itself.
//!
//! **Work started for one mailbox stays with it**: a run under way when another mailbox takes its
//! place is called off, and nothing it still brings is taken in.
//!
//! **Going up**: what was changed here, saved as a draft or queued in the Outbox goes with the next run, which
//! takes it up before it reads; something made while a run is under way calls it off to go up first.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::TryRecvError;
use std::sync::{Arc, Mutex};

use mailcraft_engine::cmd::ews_mail::apply_ews_mail;
use mailcraft_model::Id;
use mailcraft_model::sync::{EwsFetchRequest, EwsMailRequest, EwsMailResult, EwsScope, SyncPhase};
use serde_json::{Value, json};

use crate::{MailApp, MailRun, dialogs};

/// What the host is asked to run ([`crate::Services::ews`]).
pub struct EwsJob {
    pub request: EwsMailRequest,
    /// The account's password, with the request's user name (or the account's address) the
    /// credential of a Basic sign-in over TLS. Never logged.
    pub secret: mailcraft_model::secret::Secret,
    /// Set when the owner stops the run (Cancel): it stops before its next request.
    pub cancel: Arc<AtomicBool>,
    /// The server id of the mail folder on screen now (empty for none), kept up to date by the
    /// window while the run is under way: a run of every folder reads it next
    /// ([`mailcraft_ews::sync_mail_following`]). Never logged.
    pub on_screen: Arc<Mutex<String>>,
}

impl EwsJob {
    /// What [`EwsJob::on_screen`] says now; `None` when it says nothing.
    pub fn folder_on_screen(&self) -> Option<String> {
        on_screen_now(&self.on_screen)
    }
}

/// What `shared` says is on screen now; `None` for nothing (or a lock a panicking thread left).
pub fn on_screen_now(shared: &Mutex<String>) -> Option<String> {
    shared.lock().ok().map(|id| id.clone()).filter(|id| !id.is_empty())
}

/// Whether `piece` says what became of something its run took up: changes of folders or of
/// messages, drafts, messages sent, copies cleared, or (the host's own piece before the run)
/// messages held back because they couldn't be signed. Taking it in may lower what waits to go,
/// and that is the run's own doing, not the owner's. (Only these: what waits to go is counted over
/// the whole account, too much to count again for every page read.)
pub(crate) fn says_what_went_up(piece: &EwsMailResult) -> bool {
    !(piece.changes.is_empty()
        && piece.messages.is_empty()
        && piece.drafts.is_empty()
        && piece.sent.is_empty()
        && piece.unsigned.is_empty()
        && piece.cleared.is_empty())
}

/// What the host is asked to fetch ([`crate::Services::ews_fetch`]).
pub struct EwsFetchJob {
    pub request: EwsFetchRequest,
    /// As for a run ([`EwsJob::secret`]).
    pub secret: mailcraft_model::secret::Secret,
    pub cancel: Arc<AtomicBool>,
}

/// One frame's time for taking in Exchange pieces, shared by the first run and the runs beside it
/// (each piece has the lists made again, ~14 ms on a big mailbox): the first piece of a frame is
/// always taken so the work goes on, the next ones only while the time lasts.
pub(crate) struct EwsFrame {
    started: mailcraft_time::Stopwatch,
    limit: std::time::Duration,
    taken: bool,
}

impl EwsFrame {
    pub(crate) fn new(limit: std::time::Duration) -> Self {
        Self { started: mailcraft_time::Stopwatch::start(), limit, taken: false }
    }

    pub(crate) fn may_take(&self) -> bool {
        !self.taken || self.started.so_far() < self.limit
    }

    pub(crate) fn took(&mut self) {
        self.taken = true;
    }
}

impl MailApp {
    /// The password a job of the Exchange server account `account` goes with, when one is at hand:
    /// the one typed this session, or else the one the operating system was asked to remember (what
    /// the background read of the store brought, never the store itself, #613).
    pub(crate) fn ews_secret(&self, account: Id) -> Option<String> {
        // (A shared mailbox is read with the password of the account it was opened through, #482,
        // and an online archive with its owner's, #1818.)
        let account = self.ews_credential_account(account);
        if let Some(typed) = self.passwords.get(&account) {
            return Some(typed.to_string());
        }
        self.remembered("password", account).map(|p| p.to_string())
    }

    /// `account` and what is reached with its server and password: the shared mailboxes opened
    /// through it (#482) and its online archive (#1818).
    fn ews_reached_with(&self, account: Id) -> Vec<Id> {
        let mailbox = &self.session.mailbox;
        std::iter::once(account)
            .chain(mailbox.accounts.iter().filter(|a| a.id != account && self.ews_credential_account(a.id) == account).map(|a| a.id))
            .collect()
    }

    /// `signer`'s password went through: what is reached with it and was held by its being turned
    /// down (#482: the shared mailboxes too, whose runs sign in with it) is read by itself again.
    /// One whose own run waits on the certificate question still waits.
    pub(crate) fn ews_password_accepted(&mut self, signer: Id) {
        for id in self.ews_reached_with(signer) {
            if !self.ews_certificate.contains_key(&id) {
                self.jmap_refused.remove(&id);
            }
        }
    }

    /// A run of `account` stopped at a certificate that needs the owner's say (`fingerprint`): noted
    /// under the account it signs in as, whose server and trust it is, with whose run goes on once it
    /// is answered (the first that stopped at it).
    pub(crate) fn note_ews_certificate(&mut self, account: Id, fingerprint: &str) {
        let signer = self.ews_credential_account(account);
        if self.ews_certificate.insert(signer, fingerprint.to_owned()).is_some() {
            return;
        }
        if self.session.mailbox.ews_owner_of(account).is_some() {
            self.ews_certificate_run.insert(signer, account);
        } else {
            self.ews_certificate_run.remove(&signer);
        }
    }

    /// A run that signs in as `signer` went through: nothing is left of a certificate question.
    pub(crate) fn ews_certificate_fine(&mut self, signer: Id) {
        self.ews_certificate.remove(&signer);
        self.ews_certificate_run.remove(&signer);
    }

    /// The owner has had their say on the certificate of `account`'s server (it is trusted now, or
    /// the server shows one that needs no say): nothing waits on it any more, for the account and
    /// for the shared mailboxes opened through it (#482), which are reached with its settings. The
    /// run that stopped at the question goes on at once (the first, when more than one did: the
    /// others go with the next round); the account's own when none did.
    pub(crate) fn ews_certificate_settled(&mut self, account: Id) {
        // (A shared mailbox's run notes the question under the account it signs in as: the run that
        // goes on is the shared mailbox's all the same, #2153 review.)
        let run = self.ews_certificate_run.remove(&account);
        let mut waited = run.filter(|shared| self.session.mailbox.ews_owner_of(*shared).is_some_and(|owner| owner.id == account));
        for id in self.ews_reached_with(account) {
            self.jmap_refused.remove(&id);
            if self.ews_certificate.remove(&id).is_some() {
                waited = waited.or(Some(id));
            }
        }
        let _ = self.execute("ui.sync", json!({"account": waited.unwrap_or(account)}));
    }

    /// Whether the server of the Exchange server account `account` turned its password down and no
    /// other has been typed since (#971): the password dialog says so, and the status bar offers
    /// Sign In Again. (A run that stopped at a certificate isn't one, even when its password is
    /// forgotten after: turning remembering off, say.)
    pub(crate) fn ews_turned_down(&self, account: Id) -> bool {
        self.ews_refused.contains(&account)
            && self.session.mailbox.account(account).is_some_and(|a| a.kind == mailcraft_model::AccountKind::Exchange)
            && self.ews_secret(account).is_none()
    }

    /// Ask for the password of the account a Send/Receive the owner asked for was turned down for
    /// while another question was open (`ews_ask_again`), now that none is: `true` when
    /// it asked. Called by the round when nothing else is under way. An account that has a password
    /// again, or is gone, is not asked about.
    pub(crate) fn ask_ews_again(&mut self) -> bool {
        if self.dialog.is_some() {
            return false;
        }
        let Some(account) = self.ews_ask_again.take().filter(|account| self.ews_turned_down(*account)) else { return false };
        let dialog = dialogs::Dialog::open("password", self, &json!({"account": account}));
        self.set_dialog(dialog);
        self.dialog.is_some()
    }

    /// The first Exchange server account, in the folder pane's order, whose server turned its
    /// password down ([`MailApp::ews_turned_down`]), and its address: the one the status bar's Sign
    /// In Again is for.
    pub(crate) fn ews_to_sign_in(&self) -> Option<(Id, String)> {
        if self.ews_refused.is_empty() {
            return None;
        }
        self.session.mailbox.accounts_in_order().into_iter().find(|a| self.ews_turned_down(a.id)).map(|a| (a.id, a.email.clone()))
    }

    /// Reads the online archive `archive` from its server when it is opened, and each time one of
    /// its folders comes on screen (#1818), as Outlook reads it: in the background, and only with a
    /// password at hand (nothing is asked for by itself). Its folder list and the folder on screen.
    /// Not after a read that failed, until the owner asks ([`Self::archive_failed`]).
    pub(crate) fn read_archive(&mut self, archive: Id) {
        // (A run under way, a Graph job without a stream of pieces too, holds the run state this
        // read would take: it waits, and a later frame tries again, #1834 review.)
        if self.run_under_way() || self.offline() || self.archive_failed.contains(&archive) || self.ews_secret(archive).is_none() {
            return;
        }
        let on_screen = self.archive_folder_on_screen().filter(|(_, account)| *account == archive).map_or(0, |(folder, _)| folder);
        match self.archive_reads.get(&archive).copied() {
            // (Leaving its folders reads nothing, but is noted: coming back to one reads it.)
            Some(last) if on_screen == 0 => {
                if last != 0 {
                    self.archive_reads.insert(archive, 0);
                }
                return;
            }
            Some(last) if last == on_screen => return,
            _ => {}
        }
        self.archive_reads.insert(archive, on_screen);
        if let Err(e) = self.start_ews_mail(archive, true, &json!({})) {
            log::info!("ews: the online archive couldn't be read now: {e}");
            self.archive_failed.insert(archive);
        }
    }

    /// Each frame, whatever the folder pane shows (#1834 review): a folder of an online archive
    /// on screen starts the archive's read even when its heading is folded, or the folder was
    /// opened from Favorites or with the folder pane hidden ([`MailApp::read_archive`], with its
    /// guards: offline, a failed read, no password). Leaving an archive's folders is noted for
    /// each archive, so that coming back to one reads it again. Nothing is read when no folder of
    /// an archive is on screen.
    pub(crate) fn archive_tick(&mut self) {
        if self.archive_reads.is_empty() && !self.session.mailbox.accounts.iter().any(mailcraft_model::Account::is_archive) {
            return;
        }
        let on_screen = self.archive_folder_on_screen().map(|(_, account)| account);
        for (archive, last) in self.archive_reads.iter_mut() {
            if *last != 0 && on_screen != Some(*archive) {
                *last = 0;
            }
        }
        let Some(account) = on_screen else { return };
        if self.offline() || !self.session.mailbox.account(account).is_some_and(mailcraft_model::Account::is_archive) {
            return;
        }
        self.read_archive(account);
    }

    /// The mail folder on screen and its account: Mail in front with File closed (#1834 review:
    /// the folder pane may be hidden). Another module, or File, shows no folder, so leaving an
    /// archive's folder that way is noted and nothing of it is read meanwhile.
    pub(crate) fn archive_folder_on_screen(&self) -> Option<(Id, Id)> {
        if self.session.view.module != mailcraft_engine::Module::Mail || self.ui.backstage {
            return None;
        }
        self.session.mailbox.folder(self.session.view.folder).map(|f| (f.id, f.account))
    }

    /// Whether the last read of the online archive `archive` failed: it isn't read again by itself
    /// until the owner asks (#1818).
    pub fn archive_read_failed(&self, archive: Id) -> bool {
        self.archive_failed.contains(&archive)
    }

    /// Why the online archive `archive` has nothing to show yet, when it isn't on its way: its
    /// last read failed, or there is no password at hand to read it with (#1818).
    pub(crate) fn archive_not_read(&self, archive: Id) -> Option<&'static str> {
        if self.archive_failed.contains(&archive) {
            Some(tl!("The online archive couldn't be read: Refresh to try again"))
        } else if self.ews_secret(archive).is_none() {
            Some(tl!("Send/Receive the mailbox to sign in and read its online archive"))
        } else {
            None
        }
    }

    /// Says once why the online archive of `account` isn't shown, when the automatic setup found it
    /// kept in Exchange Online (#1818): it would need a Microsoft sign-in, and nothing is sent there.
    fn tell_cloud_archive(&mut self, account: Id) {
        let Some(server) = self.session.mailbox.account_mut(account).ok().and_then(|a| a.ews.as_mut()) else { return };
        if !server.cloud_archive || server.cloud_archive_told {
            return;
        }
        server.cloud_archive_told = true;
        self.session.mailbox_changed();
        self.status(tl!("This mailbox's online archive is kept in Microsoft 365, which needs a Microsoft sign-in, so it isn't shown").to_string());
    }

    /// The account whose password signs a job of `account` in: an online archive's owner's (#1818:
    /// it has none of its own), a shared mailbox's opened through an Exchange server account (#482),
    /// that account's, else its own. Its password is the only one there is: the shared mailbox's own
    /// address has none, and is never offered the owner's anywhere else.
    pub(crate) fn ews_credential_account(&self, account: Id) -> Id {
        let mailbox = &self.session.mailbox;
        mailbox.archive_owner(account).or_else(|| mailbox.ews_owner_of(account)).map_or(account, |owner| owner.id)
    }

    /// The server turned the password of `account` down: the next Send/Receive asks for it again,
    /// and no round by itself (nor a read of the calendar, [`crate::ews_calendar`]) goes back until
    /// then. What the system remembered is no good either. For a shared mailbox (#482) that is its
    /// owner's password, and neither goes back by itself.
    pub(crate) fn ews_password_refused(&mut self, account: Id) {
        self.ews_password_refused_by(account, self.ews_credential_account(account));
    }

    /// [`Self::ews_password_refused`] with the account whose password it was, `signer`, as it was
    /// when the run went: a shared mailbox being added is removed again before its run's end is
    /// taken in, and its owner can't be found from it then.
    fn ews_password_refused_by(&mut self, account: Id, signer: Id) {
        self.passwords.remove(&signer);
        // (A shared mailbox's own runs wait too, #482; an online archive's wait on its owner's, #1818.)
        if !self.session.mailbox.account(account).is_some_and(mailcraft_model::Account::is_archive) {
            self.jmap_refused.insert(account);
        }
        self.jmap_refused.insert(signer);
        // (Sign In Again, #971, is for the account whose password it is: the owner's.)
        self.ews_refused.insert(signer);
        if let (Some(store), Some(a)) = (&self.services.secrets, self.session.mailbox.account(signer)) {
            let key = Self::secret_key("password", a);
            store.delete(&key);
            self.secret_cache.remove(&key);
        }
    }

    /// The server of `account` turned down `used`, the password a look-up went with: forgotten as
    /// [`Self::ews_password_refused`] says, unless the owner has given another meanwhile, which is
    /// kept.
    pub(crate) fn ews_password_refused_with(&mut self, account: Id, used: &str) {
        if self.ews_secret(account).as_deref() == Some(used) {
            self.ews_password_refused(account);
        }
    }

    /// The Sign In dialog for `account` was answered: `typed` is the password, or `None` when it was
    /// closed. The Send/Receive it asked for goes on with it: for a shared mailbox opened through an
    /// Exchange server account (#482), whose owner's password it is, the shared mailbox's own run,
    /// so that one being added is read. Closed, a shared mailbox being added isn't kept.
    pub(crate) fn sign_in_answered(&mut self, account: Id, typed: Option<&str>) -> Result<Value, String> {
        let then = self.ews_password_then.take().filter(|shared| self.session.mailbox.ews_owner_of(*shared).is_some_and(|owner| owner.id == account));
        match typed {
            Some(password) => {
                let started = self.execute("ui.sync", json!({"account": then.unwrap_or(account), "password": password}));
                // The run couldn't start (Work Offline is on, say): a shared mailbox being added
                // is not kept, and the dialog says why, rather than checking on with no run to
                // finish it (#2153 review).
                if let (Err(why), Some(shared)) = (&started, then) {
                    self.end_shared_check_unread(shared, why.clone());
                }
                started
            }
            None => {
                if let Some(shared) = then {
                    self.end_shared_check_unread(shared, tl!("The shared mailbox couldn't be read.").to_string());
                }
                Ok(Value::Null)
            }
        }
    }

    /// A Send/Receive of `account` asked for the password of `signer`, the account it signs in as:
    /// what is typed goes on with a shared mailbox's run (#482), or with `signer`'s own. Asked again
    /// for `signer`'s own while a shared mailbox's run waits on the same password, it goes on with
    /// that one, and `signer`'s goes with the next round; another shared mailbox takes the place of
    /// the one that waited, whose adding ends there: none is left checking with no run to finish it
    /// (#2153 review).
    fn password_goes_on_with(&mut self, account: Id, signer: Id) {
        let owner_of = |id: Id| self.session.mailbox.ews_owner_of(id).map(|owner| owner.id);
        let (shared, waited) = (owner_of(account).is_some(), self.ews_password_then);
        if !shared && waited.is_some_and(|waited| owner_of(waited) == Some(signer)) {
            return;
        }
        self.ews_password_then = shared.then_some(account);
        if let Some(waited) = waited.filter(|waited| *waited != account) {
            self.end_shared_check_unread(waited, tl!("The shared mailbox couldn't be read.").to_string());
        }
    }

    /// A shared mailbox being added (#482) whose reading ended without its Inbox read: not kept,
    /// with `why` in the dialog (or the status bar when the dialog is gone). Nothing for one that
    /// isn't being added, kept already or gone.
    pub(crate) fn end_shared_check_unread(&mut self, shared: Id, why: String) {
        if self.shared_checking.contains(&shared) {
            self.finish_shared_check(shared, Err(why));
        }
    }

    /// The owner's Sign In dialog that a shared mailbox's run asked with (#482) is put aside by
    /// something other than its own buttons (`ui.closeDialog`, another dialog in its place): as
    /// closing it says, the shared mailbox being added is not kept, and what is typed later for
    /// the owner goes with the owner's own run, never the abandoned one (#2153 review). Not when
    /// the dialog put in its place asks for the same password again.
    pub(crate) fn let_go_of_password_question(&mut self, next: Option<&dialogs::Dialog>) {
        let Some(dialogs::Dialog::Password { account, outgoing: false, .. }) = &self.dialog else { return };
        let account = *account;
        if self.ews_password_then.is_none()
            || matches!(next, Some(dialogs::Dialog::Password { account: again, outgoing: false, .. }) if *again == account)
        {
            return;
        }
        // (Taken first: what settling it puts in the window must not find it there.)
        self.dialog = None;
        let _ = self.sign_in_answered(account, None);
    }

    /// A Send/Receive of the Exchange server account `account`; `p` may carry the password the owner
    /// has just typed, `inboxPass` asks for the Inbox alone and `light` for the Inbox and the
    /// folder on screen ([`crate::ews_folder_look`]: quiet, with no row in Send/Receive Progress and
    /// nothing in the status line). Asks for the password the first time.
    pub(crate) fn start_ews_mail(&mut self, account: Id, quiet: bool, p: &Value) -> Result<Value, String> {
        // What was done to it is going up beside another run: never two runs for one account at once.
        if self.ews_extra_for(account) {
            return Err(tl!("Send/Receive is already running").to_string());
        }
        // (A shared mailbox signs in as the account it was opened through, #482, and an online archive
        // as its owner, #1818: the password asked for is that one's.)
        let signer = self.ews_credential_account(account);
        if let Some(typed) = p.get("password").and_then(Value::as_str).filter(|typed| !typed.is_empty()) {
            self.passwords.insert(signer, typed.into());
            // The password dialog that a read of an online archive asks with is its owner's, and
            // runs the owner's Send/Receive: the archives it holds are read again with it (the
            // folder on screen once this run is through), not only after another Refresh (#2156
            // review).
            self.read_archives_again(signer);
        }
        // An online archive whose read failed is read again only when the owner asks, never by a
        // round by itself (#1834 review).
        if quiet && self.archive_failed.contains(&account) {
            return Err(tl!("The online archive couldn't be read: Refresh to try again").to_string());
        }
        // (An account its server turned down stays so until a password is typed for it: the
        // dialog says why it asks, and the status bar keeps Sign In Again if it is closed.)
        let Some(secret) = self.ews_secret(account) else {
            let dialog = dialogs::Dialog::open("password", self, &json!({"account": signer}));
            self.set_dialog(dialog);
            // (The owner's password is asked for; what is typed goes with the shared mailbox's run,
            // which was the one asked for: a shared mailbox being added is read then. An online
            // archive's is its owner's Send/Receive, as before #482.)
            self.password_goes_on_with(account, signer);
            return Ok(json!({"pending": "password"}));
        };
        // The owner asked: a password turned down before is tried again.
        if !quiet {
            self.jmap_refused.remove(&account);
            self.ews_refused.remove(&account);
            // (An archive's sign-in is its owner's, and so is a password turned down for it, #1818;
            // a read of it that failed is tried again too.)
            self.jmap_refused.remove(&signer);
            self.ews_refused.remove(&signer);
            self.archive_failed.remove(&account);
        }
        let inbox_pass = p.get("inboxPass").and_then(Value::as_bool).unwrap_or(false);
        let light = p.get("light").and_then(Value::as_bool).unwrap_or(false);
        let params = json!({"account": account, "background": quiet, "inboxPass": inbox_pass, "light": light});
        let request = self.session.run("sync.ewsRequest", &params).map_err(|e| e.to_string())?;
        let mut request: EwsMailRequest = serde_json::from_value(request).map_err(|e| e.to_string())?;
        // A certificate a file trusts counts once the owner has confirmed the file (AU3-02).
        if self.unconfirmed {
            request.trusted.clear();
        }
        if self.services.ews.is_none() {
            return Err(tl!("This build can't connect to mail servers").to_string());
        }
        self.services.sync_cancel.store(false, Ordering::Relaxed);
        // A read of the calendar alone may have been asked for before what this run sends: it is
        // called off, and the run reads the calendar itself (#1274).
        self.ews_calendar_stop();
        let sent = Some(secret.as_str().into());
        // (Only a run of every folder reads the folder on screen next, `crate::ews_folder_look`.)
        let follows = request.scope == EwsScope::All && !request.inbox_pass && !request.push_only;
        // What it sends is marked so, on disk, before it leaves (AU3-26).
        let job = EwsJob { request, secret: secret.into(), cancel: self.services.sync_cancel.clone(), on_screen: self.ews_on_screen.clone() };
        let pieces = self.hand_ews(account, job)?;
        (self.sync_refused, self.sync_password, self.ews_run_trouble, self.ews_run_stopped) = (false, sent, false, false);
        self.ews_run_said = false;
        self.ews_run_follows = follows;
        // (Something made here while the run is under way calls it off to go up first, as a Microsoft account's does.)
        self.sync_run = Some((account, Some(self.waiting_to_go(account)), false, quiet));
        self.sync_rx = Some(MailRun::Ews { account, signer, opening: self.session.openings(), pieces });
        // (A light look at the folder on screen is quiet: no row of Progress, no word in the status line.)
        if light && quiet {
            return Ok(json!({"started": true, "account": account, "ews": true, "light": true}));
        }
        // (Send/Receive Progress: under way from now, the server's folders first.)
        self.session.sync_progress.phase(account, if inbox_pass { SyncPhase::Inbox } else { SyncPhase::Folders });
        self.session.sync_status = tl!("Sending and receiving…").to_string();
        Ok(json!({"started": true, "account": account, "ews": true}))
    }

    /// What the engine said of a piece of a run of `account` that it took in: at the end of a run
    /// that read, the folders it could not read (File › Info names them until the next run), and the
    /// problems it had, each said once. (Also for a run beside the first, [`crate::ews_push_lane`].)
    pub(crate) fn note_ews_answer(&mut self, account: Id, said: &Value, run_ended: bool) {
        let lines = |key: &str| -> Vec<String> {
            said[key].as_array().map(|all| all.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
        };
        if said["noArchive"] == true {
            let name = self.session.mailbox.account(account).map(|a| a.name.clone()).unwrap_or_default();
            self.status(crate::i18n::fmt(tl!("The server has no online archive for this mailbox ({account})"), &[("account", &name)]));
        }
        // (A light look at the folder on screen read two folders: what File › Info says of the
        // others stays as the last whole run left it.)
        if run_ended && !self.folder_look_running(account) {
            self.tell_cloud_archive(account);
            let folders = lines("unreadableFolders");
            if folders.is_empty() {
                self.ews_unreadable.remove(&account);
            } else {
                self.ews_unreadable.insert(account, folders);
            }
        }
        self.note_sync_problems(account, &lines("errors"), false);
    }

    /// Take in what the Exchange run under way has brought so far, a few pieces a frame (each one
    /// redraws the lists, and the window should stay quick); the last one ends the run. Called by
    /// [`MailApp::poll_sync`].
    pub(crate) fn poll_ews(&mut self, frame: &mut EwsFrame) {
        loop {
            // (Over the frame's time: what is left waits in the channel, and the window looks again.)
            if !frame.may_take() {
                self.ews_more = true;
                return;
            }
            let Some(MailRun::Ews { account, signer, opening, pieces }) = &self.sync_rx else { return };
            let (account, signer, opening) = (*account, *signer, *opening);
            let piece = match pieces.try_recv() {
                Ok(piece) => {
                    frame.took();
                    piece
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    log::warn!("ews mail: the run stopped without its last piece (its thread ended early)");
                    // (A light look at the folder on screen is quiet when it fails too: the log has it.)
                    let quiet_look = self.folder_look_running(account);
                    self.session.end_run_unfinished(account);
                    self.archive_run_ended(account, false, true);
                    let then = self.folder_look_ended(account);
                    (self.sync_rx, self.sync_refused, self.sync_password) = (None, false, None);
                    if quiet_look {
                        self.folder_look_quiet_end();
                    } else {
                        self.session.sync_status = tl!("Send/Receive stopped unexpectedly").to_string();
                    }
                    // A shared mailbox being added (#482) whose run ended so is not kept: the
                    // dialog says why rather than checking on with no run (#2153 review).
                    self.end_shared_check_unread(account, tl!("Send/Receive stopped unexpectedly").to_string());
                    self.start_after_folder_look(then);
                    return;
                }
            };
            let (last, whole) = (!piece.partial, piece.whole);
            // (An online archive's run reads only part of it and is never `whole`: it went through
            // when nothing went wrong in any piece of it, #1834 review.)
            self.ews_run_trouble |= !piece.errors.is_empty() || piece.auth_refused || !piece.blocked.is_empty();
            self.ews_run_stopped |= piece.stopped;
            // Another mailbox took the place of the one the run was for: its accounts are other
            // accounts, whatever their ids and addresses, and what the run brings is nobody's. The
            // run is called off, and what comes of it until its end is thrown away.
            if opening != self.session.openings() {
                self.services.sync_cancel.store(true, Ordering::Relaxed);
                if last {
                    (self.sync_rx, self.sync_run, self.sync_refused, self.sync_password) = (None, None, false, None);
                    // (Another mailbox: nothing of the folder look is about it any more.)
                    let _ = self.folder_look_ended(account);
                    self.session.sync_status.clear();
                    return;
                }
                continue;
            }
            self.sync_refused |= piece.auth_refused;
            // New mail may be waiting to be fetched whole: the background looks again.
            if !piece.pages.is_empty() {
                self.session.driver.fetch.wake();
            }
            let untrusted = !piece.untrusted.is_empty();
            self.ews_run_trouble |= untrusted;
            // The server answered with its folders or its mail: it took the password (#802).
            if piece.server_answered() {
                self.keep_accepted_password(signer);
            }
            // What File › Info says: how this run signed in, and a certificate that needs a say.
            if !piece.signed_in_with.is_empty() {
                self.ews_signed_in.insert(account, piece.signed_in_with.clone());
            }
            if untrusted {
                // (Under the mailbox an online archive is of: File › Info shows the owner's card,
                // and the archive signs in with the owner's trust, #1834 review.)
                self.note_ews_certificate(account, &piece.untrusted);
            }
            // The stretch of the calendar it read counts as read (#1274), once it was taken in.
            let stretch = piece.directory.as_deref().and_then(crate::ews_calendar::read_stretch);
            // (Whether it read the folder on screen, which may have been left to it.)
            let saw = self.folder_look_saw(account, &piece);
            // A light look at the folder on screen leaves Send/Receive Progress and the status as
            // they were: it is quiet ([`crate::ews_folder_look`]).
            let kept = self.folder_look_running(account).then(|| (self.session.sync_progress.clone(), self.session.sync_status.clone()));
            let quiet_look = kept.is_some();
            let (applied, took) = self.take_counted(account, piece, apply_ews_mail);
            self.run_line_down(account, took);
            if let Some((progress, status)) = kept {
                (self.session.sync_progress, self.session.sync_status) = (progress, status);
            }
            match applied {
                Ok(said) => {
                    self.folder_look_taken(saw);
                    self.ews_calendar_run_read(stretch, &said);
                    crate::alerts::downloaded(self, &said);
                    self.note_ews_answer(account, &said, last);
                    // (A read is judged as the engine judges it: a change the server refused is
                    // said, but doesn't make the read a failed one, #1834 review. These are the
                    // first run's own: a run beside it keeps its own, `crate::ews_push_lane`.)
                    self.ews_run_trouble |= said["readFailed"].as_bool().unwrap_or(true);
                    self.ews_run_said |= said["errors"].as_array().is_some_and(|errors| !errors.is_empty());
                    // A shared mailbox being added (#482): kept once its Inbox is read, or removed again
                    // with the reason, as for a Microsoft account's.
                    if self.shared_checking.contains(&account) {
                        self.shared_check_piece(account, last);
                        if last && self.shared_checking.contains(&account) {
                            let first = said["errors"].as_array().and_then(|all| all.iter().find_map(Value::as_str));
                            let words = first.map_or_else(|| tl!("The shared mailbox couldn't be read.").to_string(), str::to_string);
                            self.finish_shared_check(account, Err(words));
                        }
                    }
                }
                Err(e) => {
                    self.ews_run_trouble = true;
                    // (A light look at the folder on screen is quiet: what went wrong goes to the
                    // log alone, and the status line stays as it was. The line names no account:
                    // the run carries the sign-in, so code scanning counts anything taken from it
                    // as a secret.)
                    if quiet_look {
                        log::warn!("ews mail: a piece of the read of the folder on screen couldn't be taken in");
                    } else {
                        self.status(e.to_string());
                    }
                    self.session.driver.sending.doubted();
                    // Its last piece refused, a shared mailbox being added (#482) that the run
                    // hadn't kept yet is not kept, with the reason (#2153 review).
                    if last {
                        self.end_shared_check_unread(account, e.to_string());
                    }
                    // A piece that was refused is not skipped over: the run is called off, and the
                    // pages after it (read from the state it would have kept) are left out by the
                    // engine, whichever of them still come ([`apply_ews_mail`]).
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
            // What it sent is filed, and what it didn't is known not to have gone (AU3-26).
            self.session.send_run_answered(account);
            // (Whether it was called off to be started again, before that is taken: below.)
            let restarts = matches!(self.sync_run, Some((_, _, true, _)));
            // (Whether the owner asked for this run, or it came by itself.)
            let asked = matches!(self.sync_run, Some((_, _, _, false)));
            // Called off for something else (a shared mailbox's first read): it goes on after.
            if let Some((whose, _, true, quiet)) = self.sync_run.take() {
                self.session.driver.round.queue.push_front((whose, quiet));
            }
            if std::mem::take(&mut self.sync_refused) {
                self.ews_password_refused_by(account, signer);
                // A run the owner asked for asks for the password again at once, rather than only
                // say it was turned down (#971); a question already open (Add Account's last page,
                // say) is left as it is, and the password is asked for once it is closed. A round
                // by itself asks nothing: the status bar offers Sign In Again. (An online archive's
                // password is its owner's, #1818.)
                if asked && self.dialog.is_none() {
                    let dialog = dialogs::Dialog::open("password", self, &json!({"account": signer}));
                    self.set_dialog(dialog);
                    // (A shared mailbox's run, #482: what is typed goes on with it, as when the
                    // password is first asked for.)
                    self.password_goes_on_with(account, signer);
                } else if asked {
                    self.ews_ask_again = Some(signer);
                }
            } else if untrusted {
                // The certificate question comes first (File › Info): no round by itself tries again.
                self.jmap_refused.insert(account);
            } else if whole {
                // It went through: that password is worth remembering (when the owner lets it be,
                // and no piece said so before), and nothing is left of the last run's problems.
                self.keep_accepted_password(signer);
                // (Under the account it signed in as, where the question was noted.)
                self.ews_certificate_fine(signer);
                self.ews_password_accepted(signer);
                self.note_sync_problems(account, &[], true);
            }
            // (Stopped to make way for something that goes first, and started again after it, a
            // read isn't a failed one: it goes on when it starts again, #1834 review. Stopped by
            // the owner, or by anything else, it is.)
            let stopped = std::mem::take(&mut self.ews_run_stopped);
            let trouble = std::mem::take(&mut self.ews_run_trouble);
            let said = std::mem::take(&mut self.ews_run_said);
            if !(restarts && stopped && !trouble) {
                self.archive_run_ended(account, !trouble && !stopped, said);
            }
            self.sync_password = None;
            self.note_pushed(account);
            if quiet_look {
                self.folder_look_quiet_end();
            }
            let then = self.folder_look_ended(account);
            self.start_after_folder_look(then);
            return;
        }
    }

    /// Take in `piece` of a run of `account` with `apply` ([`apply_ews_mail`]): what that answered,
    /// and how much of what waited to go the piece took when it says what became of something the
    /// run took up ([`says_what_went_up`]; else none). What waits is counted before and after at
    /// one time, so that a message whose Send time comes while the piece is taken in counts as
    /// still waiting both times, not as one taken up less (#2950 review).
    pub(crate) fn take_counted<R>(
        &mut self,
        account: Id,
        piece: EwsMailResult,
        apply: impl FnOnce(&mut mailcraft_engine::Session, EwsMailResult) -> R,
    ) -> (R, usize) {
        let now = self.session.now();
        let before = says_what_went_up(&piece).then(|| self.waiting_to_go_at(account, now));
        let applied = apply(&mut self.session, piece);
        let took = before.map_or(0, |before| before.saturating_sub(self.waiting_to_go_at(account, now)));
        (applied, took)
    }

    /// The run under way of `account` took in a piece that took up `took` of what waited to go
    /// ([`MailApp::take_counted`]): that lowers the line a change of the owner's is told by
    /// ([`MailApp::auto_sync`]). The line is what waited when the run began, and the run takes that
    /// up first: left where it was, a message the owner sends afterwards doesn't cross it, and
    /// waits in the Outbox for the whole read to end. Lowered only by what the piece itself took,
    /// so that what the owner did meanwhile still counts.
    pub(crate) fn run_line_down(&mut self, account: Id, took: usize) {
        if took == 0 {
            return;
        }
        if let Some((whose, Some(line), called_off, quiet)) = self.sync_run
            && whose == account
        {
            self.sync_run = Some((whose, Some(line.saturating_sub(took)), called_off, quiet));
        }
    }

    /// A password was typed for `owner`: each online archive it holds whose read failed, or that
    /// was read already, is read again ([`Self::read_archive`]) rather than wait for a Refresh.
    fn read_archives_again(&mut self, owner: Id) {
        let held: Vec<Id> = self
            .session
            .mailbox
            .accounts
            .iter()
            .filter(|a| a.is_archive() && a.id != owner && self.ews_credential_account(a.id) == owner)
            .map(|a| a.id)
            .collect();
        for archive in held {
            self.archive_failed.remove(&archive);
            self.archive_reads.remove(&archive);
        }
    }

    /// A run of `account` ended, `read` when it went through, `said` when it told the owner of
    /// something (a change the server refused, say): for an online archive, whether it is read
    /// again by itself (#1818). One that failed waits for the owner to ask.
    pub(crate) fn archive_run_ended(&mut self, account: Id, read: bool, said: bool) {
        if !self.session.mailbox.account(account).is_some_and(mailcraft_model::Account::is_archive) {
            return;
        }
        if read {
            self.archive_failed.remove(&account);
            // (Never `whole`, so the end of a run that went well clears what earlier ones said
            // went wrong here, #1834 review; not what this one said.)
            if !said {
                self.note_sync_problems(account, &[], true);
            }
        } else {
            self.archive_failed.insert(account);
        }
    }
}
