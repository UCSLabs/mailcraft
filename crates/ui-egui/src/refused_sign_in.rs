// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What an Exchange server run signed in with, and having the system forget a password it was
//! refused with (#1270).
//!
//! The entry in the credential store may hold another password by then: another window, with the
//! same account, has one a server accepted. So the entry goes only while it holds the refused one.
//! That is looked at in the background, in turn with what is written to the store
//! ([`crate::secret_write`]): a password accepted since is written after it, and stays.

use std::sync::mpsc;

use mailcraft_model::secret::Secret;

use super::{Id, MailApp};

/// What a run signed in with: the password, and the name it is kept under, which tells the server
/// and the user name it is for. A refusal is of this alone.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct RunSignIn {
    key: String,
    password: Secret,
}

/// A refused sign-in the store is asked to forget.
pub(crate) struct Forgetting {
    refused: RunSignIn,
    /// That the store has it no longer, or an error where that can't be told (it is locked, or
    /// couldn't remove it), while it is asked; `None` once it has answered.
    answer: Option<mpsc::Receiver<Result<(), ()>>>,
    /// It may still be there: a read of the store is not to bring it back this session.
    stays: bool,
}

#[cfg(test)]
#[path = "refused_sign_in_tests.rs"]
pub(crate) mod tests;

impl MailApp {
    /// What a run of `account` signs in with: `password`, for the sign-in the settings name now.
    pub(crate) fn ews_run_sign_in(&self, account: Id, password: &str) -> Option<RunSignIn> {
        Some(RunSignIn { key: self.ews_password_name(account)?, password: Secret::new(password) })
    }

    /// The name the password of `account` is kept under, with the settings it has now.
    fn ews_password_name(&self, account: Id) -> Option<String> {
        let holder = self.session.mailbox.account(self.ews_credential_account(account))?;
        Some(Self::secret_key("password", holder))
    }

    /// The same as [`Self::ews_password_refused`] for a run of `account`, which went with `used`;
    /// whether the account's password was forgotten.
    pub(crate) fn ews_run_refused(&mut self, account: Id, used: Option<RunSignIn>) -> bool {
        // (The owner gave another password meanwhile, or another server or user name for it: that
        // sign-in hasn't been tried. Only what the system remembers of the refused one goes, or
        // the next start would go with it, CodeRabbit on #1270.)
        let another = |used: &RunSignIn| match self.ews_secret(account) {
            Some(now) => self.ews_run_sign_in(account, &now).as_ref() != Some(used),
            None => self.ews_password_name(account).as_ref() != Some(&used.key),
        };
        match used {
            Some(used) if another(&used) => {
                self.forget_refused_sign_in(used);
                false
            }
            Some(used) => {
                self.ews_sign_in_refused(account, Some(used));
                true
            }
            None => {
                self.ews_password_refused(account);
                true
            }
        }
    }

    /// The first run's sign-in is let go of with the run, whose mailbox was replaced or read
    /// again: what was refused of it by then isn't remembered any longer.
    pub(crate) fn drop_ews_run_sign_in(&mut self) {
        if let Some(used) = self.ews_run_password.take()
            && self.sync_refused
        {
            self.forget_refused_sign_in(used);
        }
    }

    /// Have the system forget `refused`, unless it remembers another password under that name.
    pub(crate) fn forget_refused_sign_in(&mut self, refused: RunSignIn) {
        if self.secret_cache.get(&refused.key) == Some(&refused.password) {
            self.secret_cache.remove(&refused.key);
        }
        let Some(store) = self.services.secrets.clone() else { return };
        if self.refused_sign_ins.iter().any(|f| f.answer.is_some() && f.refused == refused) {
            return;
        }
        self.refused_sign_ins.retain(|f| f.answer.is_some() || f.refused != refused);
        let answer = self.secret_writes.remove_if(store, refused.key.clone(), refused.password.clone());
        self.refused_sign_ins.push(Forgetting { refused, answer: Some(answer), stays: false });
    }

    /// Whether `secret`, read from the store under `key`, is one it was asked to forget: the read
    /// may have been before that.
    pub(crate) fn is_refused_sign_in(&self, key: &str, secret: &str) -> bool {
        self.refused_sign_ins.iter().any(|f| f.refused.key == key && f.refused.password.as_str() == secret)
    }

    /// A server accepted `sent`, the password of `account` kept under `key`: it is remembered. A
    /// refused one of that name the store is still to forget goes first.
    pub(crate) fn remember_accepted_password(&mut self, account: Id, key: &str, sent: &str) {
        if !self.ui.remember_sign_in || self.data_removed || self.unconfirmed || self.services.secrets.is_none() {
            return;
        }
        // (The very one that was refused is good again.)
        self.refused_sign_ins.retain(|f| f.refused.key != key || f.refused.password.as_str() != sent);
        self.remember("password", account, sent);
    }

    /// Once a frame, before what a read of the store brought is taken in: what the store answered.
    pub(crate) fn poll_refused_sign_ins(&mut self) {
        let reading = self.secret_read.is_some();
        self.refused_sign_ins.retain_mut(|asked| {
            match asked.answer.as_ref().map(mpsc::Receiver::try_recv) {
                Some(Err(mpsc::TryRecvError::Empty)) => return true,
                Some(Ok(Ok(()))) | None => {}
                Some(Ok(Err(())) | Err(mpsc::TryRecvError::Disconnected)) => {
                    log::warn!("couldn't make sure that the operating system's credential store forgot a refused password");
                    asked.stays = true;
                }
            }
            asked.answer = None;
            // (A read under way may still bring it.)
            asked.stays || reading
        });
    }
}
