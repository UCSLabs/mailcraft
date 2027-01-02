// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The calendar of an Exchange server account, read for the days the owner goes to (#1274).
//!
//! A Send/Receive reads the account's calendars a month back and a year ahead, with its mail
//! (`sync.ewsRequest`, [`crate::ews_mail`]). Days the owner goes to beyond that, and the days on
//! screen when the last look at them is a few minutes old, are read by a small job of their own
//! while the calendar is in front: the account's calendars alone,
//! for the days on screen and a week either side, through the host
//! ([`crate::Services::ews_calendar`]). Microsoft accounts' calendars are kept the same way
//! ([`crate::calendar_sync`]).
//!
//! **It reads and sends nothing.** What was changed in the calendar here goes up with the next
//! Send/Receive, as before, and the merge leaves an event that waits to go as it is here. So that
//! an answer asked for before a Send/Receive sent a change is never taken in after it, the job is
//! called off when a Send/Receive of an Exchange server account starts, and none starts while one
//! is under way.
//!
//! **It asks for nothing.** The password is the one a Send/Receive was given this session, or the
//! one the operating system remembers; without one, nothing is read until a Send/Receive asks for
//! it. A password the server turns down is forgotten as a Send/Receive forgets it, and a
//! certificate that needs a say stops the account's reads until the owner has given it
//! (File › Info).
//!
//! One job at a time, with Automatic Send/Receive on and the window online; a server that didn't
//! answer is given longer each time.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};

use mailcraft_engine::Module;
use mailcraft_engine::cmd::ews_directory::{Part, apply_ews_directory, ews_directory_request};
use mailcraft_engine::cmd::public_folders;
use mailcraft_model::sync::{EwsDirectoryRequest, EwsDirectoryResult};
use mailcraft_model::{AccountKind, Id};
use mailcraft_time::Timestamp;

use crate::{MailApp, MailRun};

/// How long a stretch that was read counts as current while the calendar is in front
/// (milliseconds): after that it is read again.
const FRESH_MS: f64 = 300_000.0;
/// How long the server is left alone after a read that came to nothing: this long after the
/// first, twice as long after each one more, and never longer than the second (milliseconds).
const FIRST_RETRY_MS: f64 = 60_000.0;
const LONGEST_RETRY_MS: f64 = 600_000.0;
/// Most stretches remembered for an account.
const MAX_READ: usize = 16;

/// What the host is asked to read ([`crate::Services::ews_calendar`]).
pub struct EwsCalendarJob {
    /// The calendars alone (`Part::Calendar`): nothing in it goes up.
    pub request: EwsDirectoryRequest,
    /// As for a run ([`crate::ews_mail::EwsJob::secret`]). Never logged.
    pub secret: mailcraft_model::secret::Secret,
    /// Set when the job is called off: it stops before its next request.
    pub cancel: Arc<AtomicBool>,
}

/// A job in flight.
struct Job {
    account: Id,
    /// The mailbox opening it started under: an answer for another mailbox is nobody's.
    opening: u64,
    stretch: (Timestamp, Timestamp),
    /// The ids of the public calendars this read covers: a partial read of it only holds the
    /// days back while those are still picked.
    picks: Vec<String>,
    /// The caches of those picks as they stood when the read started, by pick and mirror calendar:
    /// an answer for one that was removed since — the folder closed while the read was on its way —
    /// is about nothing that is shown, and leaves no retry or freshness behind (#1270 review).
    caches: Vec<(String, Id)>,
    /// The number of the selection the request was made for (`public_selection`): a pick closed
    /// since, by the dialog or by an undo, ended it though the same folder may be picked again.
    selection: u64,
    cancel: Arc<AtomicBool>,
    rx: Receiver<EwsDirectoryResult>,
    /// The password the read went with (memory only): a refusal forgets this one, not one typed since.
    secret: mailcraft_model::secret::Secret,
    /// Who the account signed in as when it started ([`MailApp::signer`]).
    signer: Option<String>,
}

/// A read that came in part: its stretch, how often in a row, when, the stretches that overlap
/// it and were read whole since, and the public calendars the read covered.
#[derive(Debug, Default)]
struct PartialRead {
    stretch: (Timestamp, Timestamp),
    times: u32,
    at: f64,
    whole_since: Vec<(Timestamp, Timestamp)>,
    /// The picked public calendars of the read that came in part: closing one of them changes
    /// what a retry is for, and the old wait must not hold the account's own calendars back.
    picks: Vec<String>,
}

impl PartialRead {
    /// Whether `window` still waits for this read's retry at `now`.
    fn holds(&self, window: (Timestamp, Timestamp), now: f64) -> bool {
        // (Together: two reads that overlap may have the window whole between them.)
        let mut since = self.whole_since.clone();
        since.sort_unstable();
        let read_to = since.into_iter().fold(window.0, |to, read| if read.0 <= to { to.max(read.1) } else { to });
        self.stretch.0 <= window.0
            && window.1 <= self.stretch.1
            && read_to < window.1
            && now - self.at < (FIRST_RETRY_MS * f64::from(1u32 << self.times.saturating_sub(1).min(8))).min(LONGEST_RETRY_MS)
    }
}

/// The job in flight, the stretches each account's calendar was read for and when, and the reads
/// that came to nothing.
#[derive(Default)]
pub(crate) struct EwsCalendar {
    job: Option<Job>,
    /// (From, to, when, and the public calendars the read covered: a read of the own calendars
    /// alone says nothing of a folder picked since — opening it must not wait out the minutes an
    /// earlier read of other days' picks holds the days (#1270 review). And the local numbers of
    /// the mirror calendars of those picks the read left: closing a pick takes its cache away
    /// and opening it again restores the selection without the cache, so a read whose mirrors
    /// are gone is no read of what is shown now.)
    read: HashMap<Id, Vec<(Timestamp, Timestamp, f64, Vec<String>, Vec<Id>)>>,
    /// The failed reads, keyed by the public calendars the read covered: an error about one
    /// pick's calendars waits for that selection alone, so closing the calendar that couldn't
    /// be read leaves the rest to start again at once (#1270 review).
    failures: HashMap<(Id, Vec<String>), (u32, f64)>,
    /// The reads of each account that came in part (at most [`MAX_READ`]): only their days wait
    /// before they are read again.
    partial: HashMap<Id, Vec<PartialRead>>,
    /// The caches (pick, mirror calendar) each account's picks had when last looked at: one that
    /// is gone takes the reads, waits and failures of its pick with it.
    caches: HashMap<Id, Vec<(String, Id)>>,
    /// The selection number each account's picks had when last looked at: one closed since took
    /// its waits with it, though it may be picked again by now.
    looked: HashMap<Id, u64>,
    /// The picked calendars each account had when last looked at: a pick that is gone takes its
    /// waits with it even when it never had a cache to lose — closing an undownloaded folder and
    /// opening it again restores the very selection a failure was keyed by, and that failure must
    /// not hold the reopened folder back (#1270 review round 21).
    picks: HashMap<Id, Vec<String>>,
}

impl MailApp {
    /// Whether a read of an Exchange server account's calendar is in flight.
    pub fn ews_calendar_reading(&self) -> bool {
        self.ews_calendar.job.is_some()
    }

    /// Take in what came, and start a read when one is due. Called every frame.
    pub(crate) fn ews_calendar_tick(&mut self, ctx: &egui::Context) {
        let now = crate::now_ms();
        self.poll_ews_calendar(now);
        self.ews_calendar_tick_at(now);
        if self.ews_calendar.job.is_some() {
            // (The host wakes the window when the answer is there, too.)
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        } else if self.session.view.module == Module::Calendar && self.ews_calendar_accounts().next().is_some() {
            ctx.request_repaint_after(std::time::Duration::from_secs(5));
        }
    }

    /// The Exchange server accounts whose calendar may be read now.
    fn ews_calendar_accounts(&self) -> impl Iterator<Item = Id> + '_ {
        self.session
            .mailbox
            .account_rows()
            .into_iter()
            .filter(|a| a.kind == AccountKind::Exchange)
            .map(|a| a.id)
            .filter(|id| !self.jmap_refused.contains(id) && !self.ews_certificate.contains_key(id))
            .collect::<Vec<_>>()
            .into_iter()
    }

    /// The ids of the public calendars a calendar read of `account` would cover: the ones the
    /// owner picked, as the request builder takes them ([`ews_directory_request`]).
    pub(crate) fn ews_calendar_picks(&self, account: Id) -> Vec<String> {
        self.session.mailbox.account_rows().into_iter().find(|a| a.id == account).map_or(Vec::new(), |a| {
            a.opened_public
                .iter()
                .filter(|picked| picked.kind == mailcraft_model::PublicFolderKind::Calendar)
                .take(mailcraft_model::MAX_PUBLIC_FOLDERS)
                .map(|picked| picked.id.clone())
                .collect()
        })
    }

    /// The caches of the public calendars `account` has picked, by pick and the mirror calendar
    /// that holds it here (a pick not downloaded yet has none).
    pub(crate) fn ews_calendar_caches(&self, account: Id) -> Vec<(String, Id)> {
        let picks = self.ews_calendar_picks(account);
        self.session
            .mailbox
            .calendars
            .iter()
            .filter(|c| c.origin.account == account && c.group == mailcraft_model::PUBLIC_GROUP && picks.contains(&c.origin.id))
            .map(|c| (c.origin.id.clone(), c.id))
            .collect()
    }

    /// Whether an answer of the read that covered `picks` under `caches` (both taken when the
    /// read was asked for) is about nothing that is shown: a cache of it removed since, or a pick
    /// the owner closed since. A pick that was never downloaded has no cache to lose — closing it
    /// leaves no cache behind to be missed, so the picks themselves are checked too; the answer,
    /// retry or failure of a folder the owner called off is nobody's, and the folder opened again
    /// must be read at once. A selection that stands as it was keeps its waits (#1270 review
    /// round 20).
    pub(crate) fn ews_calendar_caches_lost(&self, account: Id, picks: &[String], caches: &[(String, Id)]) -> bool {
        let now = self.ews_calendar_caches(account);
        caches.iter().any(|cache| !now.contains(cache)) || {
            let open = self.ews_calendar_picks(account);
            picks.iter().any(|pick| !open.contains(pick))
        }
    }

    /// Whether the answer of `job` is about nothing that is shown: its caches or picks are gone,
    /// or a pick of it was closed since, though an undo and a redo, say, picked it again (#3184
    /// review).
    fn ews_calendar_job_lost(&self, job: &Job) -> bool {
        self.ews_calendar_caches_lost(job.account, &job.picks, &job.caches)
            || public_folders::closed_since(&self.session, job.selection, job.account, &job.picks)
    }

    /// A pick whose cache was removed since it was last looked at — closing the folder takes its
    /// calendar and events away, and opening it again restores the selection without them — takes
    /// the reads, the waits and the failures that name it with it: they were about a cache that
    /// isn't there, and holding the reopened folder back for them would delay rebuilding it
    /// (#1270 review). A pick that left the selection does the same whether or not it ever had a
    /// cache: an undownloaded folder the owner closed and reopened restores the very selection a
    /// failure was keyed by, and that failure is about the closed selection, not the reopened
    /// one (#1270 review round 21). The caches that stand keep theirs.
    fn ews_calendar_sweep(&mut self, account: Id) {
        let now = self.ews_calendar_caches(account);
        let before = self.ews_calendar.caches.insert(account, now.clone()).unwrap_or_default();
        let mut gone: Vec<String> = before.iter().filter(|cache| !now.contains(cache)).map(|(pick, _)| pick.clone()).collect();
        let now_picks = self.ews_calendar_picks(account);
        let before_picks = self.ews_calendar.picks.insert(account, now_picks.clone()).unwrap_or_default();
        // (One closed and picked again since the last look stands in the selection as before: an
        // undo and a redo do that without the close the dialog reports (#3184 review).)
        let looked = self.ews_calendar.looked.insert(account, public_folders::selection_number(&self.session)).unwrap_or_default();
        let closed = |pick: &String| public_folders::closed_since(&self.session, looked, account, std::slice::from_ref(pick));
        for pick in before_picks.iter().filter(|pick| !now_picks.contains(pick) || closed(pick)) {
            if !gone.contains(pick) {
                gone.push(pick.clone());
            }
        }
        self.ews_calendar_dropped(account, &gone);
    }

    /// What the sweep found gone: the reads, waits and failures naming one of `gone` for this
    /// account leave; the ones of the picks that stand keep theirs.
    fn ews_calendar_dropped(&mut self, account: Id, gone: &[String]) {
        if gone.is_empty() {
            return;
        }
        let names_one = |picks: &[String]| picks.iter().any(|pick| gone.contains(pick));
        if let Some(read) = self.ews_calendar.read.get_mut(&account) {
            read.retain(|(_, _, _, picks, _)| !names_one(picks));
        }
        if let Some(parts) = self.ews_calendar.partial.get_mut(&account) {
            parts.retain(|part| !names_one(&part.picks));
        }
        self.ews_calendar.failures.retain(|(owner, picks), _| *owner != account || !names_one(picks));
    }

    /// The close itself calls a public folder off — not a later sweep: the sweep can only see a
    /// selection that left, and a folder closed and reopened between two sweeps leaves the
    /// selection as it was, so the old retry would still name the reopened folder's selection
    /// and delay its first read. What names the pick goes with the close; the reads of the
    /// standing picks keep theirs, and so do another account's (#1270 review round 22).
    pub(crate) fn ews_calendar_pick_closed(&mut self, account: Id, pick: &str) {
        let gone = [pick.to_owned()];
        // (A read in flight that covers the pick goes with the close too: its answer or failure
        // arrives against the stored records this call just cleared, and the caches-lost test
        // can't see a close the owner undid before the answer came - the failure of a read made
        // while the folder was still open would else restore the retry hold the reopened folder
        // now waits on. A read of another selection keeps its way (#1270 review round 40).)
        if self.ews_calendar.job.as_ref().is_some_and(|job| job.account == account && job.picks.iter().any(|p| p == pick)) {
            self.ews_calendar_stop();
        }
        self.ews_calendar_dropped(account, &gone);
    }

    /// [`ews_calendar_tick`](Self::ews_calendar_tick) at `now` (milliseconds). Whether a job was started.
    pub(crate) fn ews_calendar_tick_at(&mut self, now: f64) -> bool {
        if !self.session.driver.auto_sync() || self.services.ews_calendar.is_none() || self.ews_calendar.job.is_some() || self.offline() {
            return false;
        }
        if self.session.view.module != Module::Calendar || self.ui.backstage {
            return false;
        }
        // A Send/Receive of an Exchange server account goes first, and may be sending a change.
        // (Nothing is read for a mailbox whose servers the owner hasn't confirmed, #2418.)
        if matches!(self.sync_rx, Some(MailRun::Ews { .. })) || self.unconfirmed {
            return false;
        }
        let window = self.session.calendar_window();
        let accounts: Vec<Id> = self.ews_calendar_accounts().collect();
        for account in accounts {
            // About to have its Send/Receive, or having it beside the first: that reads the
            // calendar, and may be sending a change (#2418).
            if self.session.driver.round.is_queued(account) || self.ews_extra_for(account) {
                continue;
            }
            // (The public calendars a read of this account would cover: a partial read only
            // holds the days back while the same ones are picked — closing the calendar that
            // came in part must not leave the account's own calendars waiting for its retry
            // (#1365 review) — and a whole read holds them back only for the same selection too.
            // Taken from the mailbox, before the request is built: while a read holds, nothing
            // is built at all (#1365 review).)
            self.ews_calendar_sweep(account);
            let picks = self.ews_calendar_picks(account);
            if self.ews_calendar_read_lately(account, window, now, &picks) {
                continue;
            }
            // (The failure waits by the same selection: the error was about those calendars,
            // and closing one takes its wait with it, while the unchanged selection keeps
            // growing its backoff as before (#1270 review).)
            let (failures, at) = self.ews_calendar.failures.get(&(account, picks.clone())).copied().unwrap_or((0, 0.0));
            let patience = (FIRST_RETRY_MS * f64::from(1u32 << failures.saturating_sub(1).min(8))).min(LONGEST_RETRY_MS);
            if failures > 0 && now - at < patience {
                continue;
            }
            if self.ews_calendar.partial.get(&account).is_some_and(|parts| parts.iter().any(|part| part.picks == picks && part.holds(window, now))) {
                continue;
            }
            if self.ews_calendar_start(account, window) {
                return true;
            }
        }
        false
    }

    /// Start a read of `window` of `account`'s calendar. `false` when it can't be: nothing is asked
    /// for, so without a password at hand a Send/Receive asks for it first.
    fn ews_calendar_start(&mut self, account: Id, window: (Timestamp, Timestamp)) -> bool {
        // (Before every read, one started for an invitation too: a read that fails is told apart
        // from a selection that ended only by what was looked at here (CodeRabbit on #3184).)
        self.ews_calendar_sweep(account);
        let Some(secret) = self.ews_secret(account) else { return false };
        let Ok(request) = ews_directory_request(&self.session, account, Some(window.0), Some(window.1), Part::Calendar, true) else {
            return false;
        };
        let Some(run) = self.services.ews_calendar.as_ref() else { return false };
        let cancel = Arc::new(AtomicBool::new(false));
        let (stretch, selection) = ((request.from, request.to), request.public_selection);
        let secret: mailcraft_model::secret::Secret = secret.into();
        let signer = self.signer(self.ews_credential_account(account));
        let rx = run(EwsCalendarJob { request, secret: secret.clone(), cancel: cancel.clone() });
        let (picks, caches) = (self.ews_calendar_picks(account), self.ews_calendar_caches(account));
        self.ews_calendar.job =
            Some(Job { account, opening: self.session.openings(), stretch, picks, caches, selection, cancel, rx, secret, signer });
        true
    }

    /// Ask the server of the Exchange server account `account` for the days round `day` now, for a
    /// meeting that should be on the calendar and isn't here (an invitation that is to be
    /// answered): what [`MailApp::calendar_job_around`] is to a Microsoft account. It only reads,
    /// and waits for what is under way. Why not, when it can't be asked now.
    pub(crate) fn ews_calendar_around(&mut self, account: Id, day: mailcraft_time::Date) -> Result<(), String> {
        if self.services.ews_calendar.is_none() {
            return Err(tl!("This build can't reach the account's calendar.").to_string());
        }
        let running =
            matches!(self.sync_rx, Some(MailRun::Ews { .. })) || self.session.driver.round.is_queued(account) || self.ews_extra_for(account);
        if running || self.ews_calendar.job.is_some() {
            return Err(tl!("The calendar is being updated already.").to_string());
        }
        let may = !self.offline() && !self.unconfirmed && self.ews_calendar_accounts().any(|id| id == account);
        let window = self.session.days_as_instants(day.add_days(-1), day.add_days(2));
        if may && self.ews_calendar_start(account, window) {
            Ok(())
        } else {
            Err(tl!("This account's calendar can't be asked yet: Send/Receive signs it in first.").to_string())
        }
    }

    /// Whether `window` of `account`'s calendar was read in the last few minutes.
    fn ews_calendar_read_lately(&self, account: Id, window: (Timestamp, Timestamp), now: f64, picks: &[String]) -> bool {
        self.ews_calendar.read.get(&account).is_some_and(|read| {
            read.iter().any(|(from, to, at, read_picks, mirrors)| {
                *from <= window.0
                    && window.1 <= *to
                    && now - at < FRESH_MS
                    && read_picks == picks
                    && mirrors.iter().all(|id| self.session.mailbox.calendars.iter().any(|c| c.id == *id && c.origin.account == account))
            })
        })
    }

    /// `account`'s calendar was read for `from..to` at `now` (a Send/Receive's stretch, or a job's).
    #[cfg(test)]
    pub(crate) fn ews_calendar_was_read(&mut self, account: Id, from: Timestamp, to: Timestamp, now: f64) {
        let picks = self.ews_calendar_picks(account);
        self.ews_calendar_was_read_with(account, from, to, now, picks);
    }

    /// As [`ews_calendar_was_read`](Self::ews_calendar_was_read), for a read that covered the
    /// public calendars `picks` (a job's own, which the owner may have changed since).
    fn ews_calendar_was_read_with(&mut self, account: Id, from: Timestamp, to: Timestamp, now: f64, picks: Vec<String>) {
        // (Whoever read them: days now read whole wait for nothing any more — for the selection
        // that read them: a read of the own calendars alone doesn't make a public calendar's
        // days whole (#1270 review).)
        if let Some(parts) = self.ews_calendar.partial.get_mut(&account) {
            parts.retain(|part| !(part.picks == picks && from <= part.stretch.0 && part.stretch.1 <= to));
            for part in parts.iter_mut().filter(|part| part.picks == picks && from < part.stretch.1 && part.stretch.0 < to) {
                part.whole_since.push((from, to));
                if part.whole_since.len() > MAX_READ {
                    part.whole_since.remove(0);
                }
            }
        }
        // (The mirrors of the picks this read covered, as they stand once it was taken in.)
        let mirrors: Vec<Id> = self
            .session
            .mailbox
            .calendars
            .iter()
            .filter(|c| c.origin.account == account && c.group == mailcraft_model::PUBLIC_GROUP && picks.contains(&c.origin.id))
            .map(|c| c.id)
            .collect();
        // (A read that went well ends the wait of its selection's failures, as a calendar-only
        // job's success does: the ten minutes of an old failure can't hold back what was just read
        // (#1270 review).)
        self.ews_calendar.failures.remove(&(account, picks.clone()));
        let read = self.ews_calendar.read.entry(account).or_default();
        read.retain(|(_, _, at, _, _)| now - at < FRESH_MS);
        read.push((from, to, now, picks, mirrors));
        if read.len() > MAX_READ {
            read.remove(0);
        }
    }

    /// A Send/Receive's piece was taken in: the stretch of the calendar it read counts as read
    /// (#1274), when its calendar part came whole and was taken in.
    ///
    /// `picks`: the public calendars picked when the run's request was made — what it read, not
    /// what is picked by the time it ends: a folder opened while it ran was not part of it, and
    /// its first read must not wait out the minutes a read it was no part of holds (#1270 review).
    pub(crate) fn ews_calendar_run_read(
        &mut self,
        stretch: Option<(Id, Timestamp, Timestamp)>,
        picks: &[String],
        caches: &[(String, Id)],
        said: &serde_json::Value,
    ) {
        if let Some((account, from, to)) = stretch
            && said["calendarTaken"].as_bool() == Some(true)
            // (A cache removed, or a pick closed, while the run was on its way — the folder
            // closed — makes it a read of nothing that is shown.)
            && !self.ews_calendar_caches_lost(account, picks, caches)
        {
            // (What was closed before this read is looked at first: seen only later, a pick closed
            // and picked again would take this newer read with it.)
            self.ews_calendar_sweep(account);
            self.ews_calendar_was_read_with(account, from, to, crate::now_ms(), picks.to_vec());
        }
    }

    /// A Send/Receive of an Exchange server account starts: a read in flight is called off, and
    /// nothing of it is taken in (it may have been asked for before a change went up).
    pub(crate) fn ews_calendar_stop(&mut self) {
        if let Some(job) = self.ews_calendar.job.take() {
            job.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// As [`ews_calendar_stop`](Self::ews_calendar_stop), for a read of `account` only (a run
    /// beside the first starts, #2418).
    pub(crate) fn ews_calendar_stop_for(&mut self, account: Id) {
        if self.ews_calendar.job.as_ref().is_some_and(|job| job.account == account) {
            self.ews_calendar_stop();
        }
    }

    /// Another mailbox took the place of the open one: a read in flight is called off, and what
    /// was read and failed is forgotten (its account ids may name others there, #2418).
    pub(crate) fn ews_calendar_forget(&mut self) {
        self.ews_calendar_stop();
        self.ews_calendar = EwsCalendar::default();
    }

    /// Take in the answer of the job in flight, once it is there.
    pub(crate) fn poll_ews_calendar(&mut self, now: f64) {
        let Some(job) = self.ews_calendar.job.as_ref() else { return };
        let result = match job.rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                log::warn!("ews calendar: the read stopped without an answer (its thread ended early)");
                if let Some(job) = self.ews_calendar.job.take()
                    && !self.ews_calendar_job_lost(&job)
                {
                    self.ews_calendar_failed(job.account, job.picks, now);
                }
                return;
            }
        };
        let Some(job) = self.ews_calendar.job.take() else { return };
        // Another mailbox took the place of the one the read was for: what it brings is nobody's.
        if job.opening != self.session.openings() || result.account != job.account {
            return;
        }
        // (A cache removed, or a pick closed, while the read was on its way — the folder closed —
        // leaves the answer about nothing that is shown: no read, no retry and no failure is
        // recorded for it, and the folder, opened again, is read at once (#1270 review).)
        let lost = self.ews_calendar_job_lost(&job);
        // Nor what the server or user name the account had before it was changed brings: not
        // even a sign-in it turned down (#962 review). It counts as a read that failed, so that
        // it isn't asked again on every tick.
        let changed = result.auth_refused && job.signer != self.signer(self.ews_credential_account(job.account));
        if changed || !mailcraft_engine::cmd::ews_directory::read_as_now(&self.session.mailbox, job.account, &result) {
            if !lost {
                self.ews_calendar_failed(job.account, job.picks, now);
            }
            return;
        }
        let account = job.account;
        if result.auth_refused {
            // As a Send/Receive does: the next one asks for the password again.
            // (Only the password it went with: one typed meanwhile is the owner's newer word.)
            self.ews_password_refused_with(account, &(job.signer.clone(), job.secret.to_string()));
            return;
        }
        if !result.untrusted.is_empty() {
            // The certificate question comes first (File › Info).
            self.ews_certificate.insert(account, result.untrusted.clone());
            self.jmap_refused.insert(account);
            return;
        }
        if !result.signed_in_with.is_empty() {
            self.ews_signed_in.insert(account, result.signed_in_with.clone());
        }
        // (A list or a calendar that came in part leaves the days to be read again.)
        let mut part = result.calendars.as_ref().is_some_and(|list| !list.complete) || result.events.iter().any(|download| !download.complete);
        // (So does a public calendar that couldn't be read, where the account's own were: other
        // days of these don't wait for it (#3184 review).)
        part |= result.public_only;
        let mut came_whole = (result.errors.is_empty() || result.public_only) && result.busy_for.is_none();
        match apply_ews_directory(&mut self.session, &result) {
            Ok(said) => {
                // (A calendar the merge refused is not read.)
                came_whole &= said["refused"].as_u64() == Some(0);
                // (Calendars the merge didn't take whole are read again, as after a part.)
                part |= said["calendarsTaken"].as_bool() != Some(true);
                let first = said["errors"].as_array().and_then(|all| all.iter().find_map(serde_json::Value::as_str)).map(str::to_string);
                if let Some(first) = first {
                    log::warn!("ews calendar: the read of the days on screen said {} problem(s)", result.errors.len().max(1));
                    self.status(first);
                }
            }
            Err(e) => {
                self.status(e.to_string());
                if !lost {
                    self.ews_calendar_failed(account, job.picks.clone(), now);
                }
                return;
            }
        }
        if lost {
            return;
        }
        if came_whole && part {
            self.ews_calendar.failures.remove(&(account, job.picks.clone()));
            let parts = self.ews_calendar.partial.entry(account).or_default();
            // (The wait of the same read: the same stretch with other public calendars picked
            // is a different read and starts its own wait (#1365 review).)
            let times = parts.iter().find(|part| part.stretch == job.stretch && part.picks == job.picks).map_or(0, |part| part.times);
            parts.retain(|part| !(part.stretch == job.stretch && part.picks == job.picks));
            parts.push(PartialRead { stretch: job.stretch, times: times.saturating_add(1), at: now, whole_since: Vec::new(), picks: job.picks });
            if parts.len() > MAX_READ {
                parts.remove(0);
            }
        } else if came_whole {
            self.ews_calendar.failures.remove(&(account, job.picks.clone()));
            self.ews_calendar_was_read_with(account, job.stretch.0, job.stretch.1, now, job.picks.clone());
        } else {
            self.ews_calendar_failed(account, job.picks.clone(), now);
        }
    }

    fn ews_calendar_failed(&mut self, account: Id, picks: Vec<String>, now: f64) {
        // (The counter of the selection that is failing is read first, and kept: pruning it for
        // being older than the longest patience would start its backoff over at one minute each
        // time the ten-minute wait is up.)
        let key = (account, picks);
        let failures = self.ews_calendar.failures.get(&key).map_or(0, |(n, _)| *n);
        // (A wait older than the longest patience blocks nothing: let those go, so opening and
        // closing selections can't pile up failure keys without end.)
        self.ews_calendar.failures.retain(|k, (_, at)| *k == key || now - *at <= LONGEST_RETRY_MS);
        self.ews_calendar.failures.insert(key, (failures.saturating_add(1), now));
    }
}

/// The account and the stretch a calendar read that went well read; `None` for one that didn't. A
/// Send/Receive's calendar part that came whole and was taken in counts as read so.
pub(crate) fn read_stretch(result: &EwsDirectoryResult) -> Option<(Id, i64, i64)> {
    // (A calendar list or a calendar that came in part leaves the days to be read again, #2416, #2418.)
    if !result.errors.is_empty()
        || result.auth_refused
        || !result.untrusted.is_empty()
        || result.busy_for.is_some()
        || result.public_unread
        || result.calendars.as_ref().is_some_and(|list| !list.complete)
        || result.events.iter().any(|download| !download.complete)
    {
        return None;
    }
    // (What every calendar was read for: a public folder's stretch is wider than the account's
    // own (#1365 review).)
    let from = result.events.iter().map(|download| download.from).max()?;
    let to = result.events.iter().map(|download| download.to).min()?;
    (to > from).then_some((result.account, from, to))
}

#[cfg(test)]
#[path = "ews_calendar_tests.rs"]
mod tests;
