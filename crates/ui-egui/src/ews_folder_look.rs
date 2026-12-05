// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The folder on screen of an Exchange server account brought up to date (Q15): Outlook's cached
//! mode gives the folder the owner selects the first turn, and so does this.
//!
//! - **A folder that comes on screen** is read by itself, quietly: a light run of its account
//!   (the Inbox and that folder, [`mailcraft_engine::cmd::ews_mail::ews_mail_request`]) starts
//!   [`SETTLE_MS`] after the selection settles, so that arrowing through the folder pane starts
//!   nothing for each folder passed over. The same folder isn't read so again within
//!   [`AGAIN_MS`]; Send/Receive reads it whenever the owner asks.
//! - **Never behind the owner's back where they said no**: nothing while working offline or with
//!   Send/Receive by itself off (`syncMinutes` 0), and nothing asked: only with a password in
//!   memory or with the operating system, none the server turned down, and no certificate
//!   question waiting.
//! - **One run at a time**: while a Send/Receive, a round waiting its turn, a sign-in, the
//!   calendar's job or a run beside the first is under way, the folder waits; when a run of every
//!   folder of its own account is under way, that run reads it next
//!   ([`crate::ews_mail::EwsJob::on_screen`]), and nothing more is started for it. A run of its
//!   account that doesn't read it (a light one, the Inbox pass, one that only goes up) is waited for.
//! - **Quiet**: no row in Send/Receive Progress, nothing in the status line, and it is no round
//!   (the next round comes when it would have). What went wrong goes to the log as a round's does.
//! - An online archive's folders have their own read ([`MailApp::archive_tick`]): not this one.

use std::collections::HashMap;

use mailcraft_engine::sync_driver::Start;
use mailcraft_model::{AccountKind, Id};
use serde_json::json;

use crate::{MailApp, MailRun};

/// How long a folder stays on screen before it is read (ms): long enough that arrowing through
/// the folder pane starts nothing.
pub(crate) const SETTLE_MS: f64 = 1_500.0;
/// How long a folder read by itself isn't read so again (ms).
pub(crate) const AGAIN_MS: f64 = 60_000.0;
/// The most folders remembered as read lately.
const MAX_LOOKED: usize = 256;

/// The folder on screen, and what was done about it.
#[derive(Default)]
pub(crate) struct FolderLook {
    /// The mail folder on screen and since when (ms); `None` for none.
    shown: Option<(Id, f64)>,
    /// It was seen to: read, left to a run under way, or not one to read.
    done: bool,
    /// The folders read by themselves lately, with when (ms).
    looked: HashMap<Id, f64>,
    /// The account whose light run is under way.
    pub(crate) running: Option<Id>,
    /// What the window last told runs is on screen (its server id).
    said: String,
}

impl FolderLook {
    /// Another mailbox took the place of the open one: nothing of this is about it.
    pub(crate) fn forget(&mut self) {
        *self = FolderLook::default();
    }
}

impl MailApp {
    /// Every frame: [`MailApp::folder_look_tick_at`] by the clock.
    pub(crate) fn folder_look_tick(&mut self) {
        self.folder_look_tick_at(crate::now_ms());
    }

    /// The folder on screen of an Exchange server account is read by itself once it has been on
    /// screen [`SETTLE_MS`] (see the module). The account whose light run was started, if one was.
    pub(crate) fn folder_look_tick_at(&mut self, now: f64) -> Option<Id> {
        let on_screen = self.archive_folder_on_screen();
        self.tell_runs_on_screen(on_screen.map(|(folder, _)| folder));
        let Some((folder, account)) = on_screen else {
            self.folder_look.shown = None;
            return None;
        };
        // (A clock put back starts the wait again.)
        match self.folder_look.shown {
            Some((shown, since)) if shown == folder && since <= now => {}
            _ => {
                self.folder_look.shown = Some((folder, now));
                self.folder_look.done = false;
            }
        }
        let since = self.folder_look.shown.map_or(now, |(_, since)| since);
        if self.folder_look.done || now - since < SETTLE_MS {
            return None;
        }
        match self.folder_look_wanted(folder, account, now) {
            Look::Not => {
                self.folder_look.done = true;
                None
            }
            Look::Wait => None,
            Look::Read => {
                self.folder_look.done = true;
                match self.start_ews_mail(account, true, &json!({"light": true})) {
                    Ok(started) if started["started"].as_bool() == Some(true) => {
                        self.folder_look.looked.retain(|_, at| now - *at < AGAIN_MS && *at <= now);
                        if self.folder_look.looked.len() < MAX_LOOKED {
                            self.folder_look.looked.insert(folder, now);
                        }
                        self.folder_look.running = Some(account);
                        log::info!("ews mail: the folder on screen is read by itself");
                        Some(account)
                    }
                    Ok(_) => None,
                    Err(e) => {
                        log::info!("ews mail: the folder on screen couldn't be read by itself now: {e}");
                        None
                    }
                }
            }
        }
    }

    /// Whether `folder` of `account`, on screen long enough, is read now, later, or not at all.
    fn folder_look_wanted(&self, folder: Id, account: Id, now: f64) -> Look {
        let mb = &self.session.mailbox;
        let Some(a) = mb.account(account) else { return Look::Not };
        // An Exchange server account's own folder the server has (an online archive's is read
        // its own way, `archive_tick`).
        if a.kind != AccountKind::Exchange || a.is_archive() || a.ews.is_none() || mb.folder(folder).is_none_or(|f| f.server.is_none()) {
            return Look::Not;
        }
        // A run of every folder of the account is under way: it reads the folder on screen next.
        // One that doesn't read it (a light one, the Inbox pass, one that only goes up) is let
        // finish, and the folder waits on screen for it.
        let own_run = matches!(&self.sync_rx, Some(MailRun::Ews { account: whose, .. }) if *whose == account);
        if (own_run && self.ews_run_follows) || self.ews_extra.iter().any(|run| run.account == account && !run.push_only) {
            return Look::Not;
        }
        if own_run || self.ews_extra_for(account) {
            return Look::Wait;
        }
        // Nothing behind the owner's back where they said no, and nothing asked.
        if self.offline()
            || self.unconfirmed
            || !self.services.can_sync()
            || self.services.ews.is_none()
            || !self.session.driver.auto_sync()
            || self.session.prefs.sync_minutes == 0
        {
            return Look::Not;
        }
        if self.folder_look.looked.get(&folder).is_some_and(|at| now - *at < AGAIN_MS && *at <= now) {
            return Look::Not;
        }
        let signer = self.ews_credential_account(account);
        if !self.can_sync_quietly(account) || self.ews_certificate.contains_key(&signer) || self.ews_certificate.contains_key(&account) {
            return Look::Not;
        }
        // Whatever else is at work goes first; the folder waits on screen.
        let busy = self.job_busy();
        if busy.blocks(Start::InboxCheck, signer)
            || self.run_under_way()
            || self.ews_extra_syncing()
            || self.send_gate.is_some()
            || self.dialog.is_some()
            || self.calendar_job_for(account)
            || self.ews_calendar_reading()
        {
            return Look::Wait;
        }
        Look::Read
    }

    /// Runs under way are told which folder is on screen (its server id, of any account: a run
    /// of another doesn't find it among its folders).
    fn tell_runs_on_screen(&mut self, folder: Option<Id>) {
        let id = folder.and_then(|f| self.session.mailbox.folder(f)).and_then(|f| f.server.as_ref()).map(|s| s.id.as_str()).unwrap_or_default();
        if id == self.folder_look.said {
            return;
        }
        id.clone_into(&mut self.folder_look.said);
        if let Ok(mut shared) = self.ews_on_screen.lock() {
            id.clone_into(&mut shared);
        }
    }

    /// A run of `account` ended: a light run of it no longer is under way.
    pub(crate) fn folder_look_ended(&mut self, account: Id) {
        if self.folder_look.running == Some(account) {
            self.folder_look.running = None;
        }
    }

    /// Whether the run of `account` under way is a light one of the folder on screen.
    pub(crate) fn folder_look_running(&self, account: Id) -> bool {
        self.folder_look.running == Some(account)
    }
}

/// What is done about the folder on screen.
enum Look {
    /// Nothing: not a folder to read so, or one read already, or the owner said no.
    Not,
    /// Not now: something else is at work.
    Wait,
    /// Read it now.
    Read,
}

#[cfg(test)]
#[path = "ews_folder_look_tests.rs"]
mod tests;
