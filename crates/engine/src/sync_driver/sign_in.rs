// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What a server's no to a password that it doesn't call wrong means for what follows (#2804): one
//! state for each of an account's servers, kept with the mailbox ([`SignInWait`]).
//!
//! - It begins where a server says such a no: a run's answer notes it by itself
//!   ([`crate::cmd::account::apply_sync_part`]); a host with another way to a server (a download, a
//!   watch) notes it with [`Session::note_sign_in_no`].
//! - Everything that starts by itself asks [`Session::sign_in_waits`] first. Rounds try again when a
//!   wait is over; whatever else signs in (a watch for new mail, downloads in the background) stays
//!   away while there is any trouble at all ([`Session::sign_in_trouble`]), so that one try is one.
//! - What the owner asks for goes at once ([`Session::allow_sign_in`]); the count goes on.
//! - It ends when the server lets the password in, and when the owner types one
//!   ([`Session::end_sign_in_wait`]). A changed server or user name ends it by itself.
//!
//! Nothing here depends on the protocol: any account with an incoming or outgoing server and a
//! password can use it.

use mailcraft_model::sync::SignInNo;
use mailcraft_model::{Account, FolderKind, Id, SignInWait};

use crate::Session;

impl Session {
    /// `account`'s incoming server, or its `outgoing` one, let the password in nowhere, saying `no`.
    pub fn note_sign_in_no(&mut self, account: Id, outgoing: bool, no: &SignInNo) {
        let now = self.now();
        if let Ok(a) = self.mailbox.account_mut(account)
            && a.oauth.is_none()
        {
            a.note_sign_in_no(outgoing, no, now);
            self.mailbox_changed();
        }
    }

    /// That server let the password in, or the owner typed another, or it was refused for good and is
    /// asked for anyway: nothing waits for it any more.
    pub fn end_sign_in_wait(&mut self, account: Id, outgoing: bool) {
        if self.mailbox.account_mut(account).is_ok_and(|a| a.end_sign_in_wait(outgoing)) {
            self.mailbox_changed();
        }
    }

    /// The owner typed the password of `account`'s incoming server, or of its `outgoing` one: the
    /// outgoing server's wait ends with the incoming one's when it is shown the same password.
    pub fn password_typed(&mut self, account: Id, outgoing: bool) {
        self.end_sign_in_wait(account, outgoing);
        if !outgoing && self.mailbox.account(account).is_some_and(|a| !a.outgoing_own_sign_in) {
            self.end_sign_in_wait(account, true);
        }
    }

    /// The owner asked for `account`'s Send/Receive: its servers are asked now, however long the
    /// wait still was. The next one is as long as it would have been.
    pub fn allow_sign_in(&mut self, account: Id) {
        let now = self.now();
        let Ok(a) = self.mailbox.account_mut(account) else { return };
        let mut held = false;
        for w in a.sign_in_waits.iter_mut().filter(|w| now < w.until) {
            (w.until, held) = (w.since, true);
        }
        if held {
            self.mailbox_changed();
        }
    }

    /// Whether nothing that starts by itself may show `account`'s password to its incoming server,
    /// or its `outgoing` one, now.
    pub fn sign_in_waits(&self, account: Id, outgoing: bool) -> bool {
        self.mailbox.account(account).is_some_and(|a| a.sign_in_waits_at(outgoing, self.now()))
    }

    /// What that server last said, while it hasn't let the password in since.
    pub fn sign_in_trouble(&self, account: Id, outgoing: bool) -> Option<&SignInWait> {
        self.mailbox.account(account)?.sign_in_trouble(outgoing)
    }

    /// Why `account`'s mail waits in its Outbox, when its outgoing server's no is the reason.
    pub fn outbox_held_by_sign_in(&self, account: Id) -> Option<&SignInWait> {
        let trouble = self.sign_in_trouble(account, true)?;
        let outbox = self.mailbox.folder_of_kind(account, FolderKind::Outbox)?;
        self.mailbox.messages_in(outbox).any(|m| m.held.is_empty()).then_some(trouble)
    }

    /// The no the owner is asked about, since the password may be the reason, and whether it is the
    /// outgoing server's.
    pub fn password_question(&self, account: Id) -> Option<(bool, &SignInWait)> {
        let of = |outgoing: bool, trouble: Option<_>| trouble.filter(|w: &&SignInWait| w.ask).map(|w| (outgoing, w));
        of(false, self.sign_in_trouble(account, false)).or_else(|| of(true, self.outbox_held_by_sign_in(account)))
    }

    /// The owner was asked that question: it isn't put again by itself until a server lets the
    /// password in.
    pub fn password_asked(&mut self, account: Id) {
        if let Ok(a) = self.mailbox.account_mut(account) {
            a.sign_in_waits.iter_mut().for_each(|w| w.asked = true);
            self.mailbox_changed();
        }
    }

    /// A Send/Receive the owner asked for is over: what it came to may be asked about again.
    pub fn password_not_asked(&mut self, account: Id) {
        if let Ok(a) = self.mailbox.account_mut(account) {
            a.sign_in_waits.iter_mut().for_each(|w| w.asked = false);
        }
    }

    /// What a run's answer says of its sign-ins.
    pub(crate) fn note_run_sign_ins(&mut self, account: Id, result: &mailcraft_model::sync::SyncResult) {
        // (The words as the window says them: the run told them in both.)
        let words = |no: &SignInNo| {
            let text = result.problems().into_iter().find(|text| text.to_string() == no.said);
            SignInNo { said: text.map_or_else(|| no.said.clone(), |text| text.in_lang(self.interface_language)), ask: no.ask }
        };
        let (incoming, outgoing) = (result.sign_in_unclear.as_ref().map(words), result.smtp_sign_in_unclear.as_ref().map(words));
        if result.signed_in || result.auth_refused == Some(true) {
            self.end_sign_in_wait(account, false);
        }
        if result.smtp_signed_in == Some(true) || result.smtp_auth_refused == Some(true) {
            self.end_sign_in_wait(account, true);
        }
        if let Some(no) = incoming {
            self.note_sign_in_no(account, false, &no);
        }
        if let Some(no) = outgoing {
            self.note_sign_in_no(account, true, &no);
        }
        // The incoming server took the very password the outgoing one said no to: it isn't wrong.
        if result.signed_in
            && let Ok(a) = self.mailbox.account_mut(account)
            && !a.outgoing_own_sign_in
        {
            a.sign_in_waits.iter_mut().filter(|w| w.outgoing).for_each(|w| w.ask = false);
        }
    }
}

/// An undo step (`now` is the mailbox it is taken in) brings back no wait that is over, and ends none.
pub(crate) fn keep_waits(accounts: &mut [Account], now: &[Account]) {
    for a in accounts {
        if let Some(as_now) = now.iter().find(|n| n.id == a.id) {
            a.sign_in_waits.clone_from(&as_now.sign_in_waits);
        }
    }
}
