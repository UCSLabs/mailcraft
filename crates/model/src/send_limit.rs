// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! How large a message the server an account sends through takes, as that server said it.
//!
//! An SMTP server may say it in its answer to EHLO (`SIZE`, RFC 1870), a JMAP server in its
//! session (`maxSizeUpload`, RFC 8620 §2; the submission extension `SIZE` and
//! `maxSizeAttachmentsPerEmail`, RFC 8621 §1.3). It is learnt when MailCraft talks to the server
//! anyway, and kept with the account together with the place it was said of: an account given
//! another server, port or user name has no limit known until that one says it. A server that says
//! nothing has none here, and none is guessed. Mail sent through Microsoft Graph has no such server:
//! its limit is the largest message MailCraft hands Graph ([`GRAPH_MESSAGE_LIMIT`]). A recipient's
//! server may take less than any of them.

use serde::{Deserialize, Serialize};

use crate::{Account, AccountKind, Id, Mailbox, OAuthProvider};

/// The least a limit of a whole message is believed at: every SMTP server has to take a message of 64K octets
/// (RFC 5321 §4.5.3.1.7), so a server that says less (or 0, "no limit named") has said nothing.
pub const LEAST_LIMIT: u64 = 64 * 1024;
/// The most a limit is kept at.
pub const MOST_LIMIT: u64 = 1 << 40;
/// The largest message sent through Microsoft Graph, in octets before the base64 it travels in.
pub const GRAPH_MESSAGE_LIMIT: u64 = 150 * 1024 * 1024;
/// Microsoft's server for the mail of its personal accounts, which go over SMTP (#2603).
const OUTLOOK_SMTP: &str = "smtp-mail.outlook.com:587";
/// The longest place kept, in bytes: a JMAP session's address, or a user name.
const MAX_PLACE: usize = 2048;

/// What a server said of how much it takes ([`Account::send_limit`]). One with neither limit is a
/// server that was asked and named none.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SendLimit {
    /// The server that said it: its host and port, or its JMAP session's address.
    pub server: String,
    /// The user name it said it to.
    pub user: String,
    /// The largest message, in octets as it is sent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<u64>,
    /// The most the files of one message may come to, in octets before they are encoded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attachments: Option<u64>,
    /// When it first said so, in seconds since 1970.
    pub said_at: i64,
}

/// Without the place: a JMAP session's address may name the owner.
impl std::fmt::Debug for SendLimit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SendLimit").field("message", &self.message).field("attachments", &self.attachments).finish_non_exhaustive()
    }
}

/// `said` as a limit is kept: nothing for a value too small to be one, and never past
/// [`MOST_LIMIT`].
fn believed(said: Option<u64>) -> Option<u64> {
    said.filter(|n| *n >= LEAST_LIMIT).map(|n| n.min(MOST_LIMIT))
}

/// The same of what the files of a message may come to, which has no least but 0.
fn believed_of_files(said: Option<u64>) -> Option<u64> {
    said.filter(|n| *n > 0).map(|n| n.min(MOST_LIMIT))
}

impl SendLimit {
    /// What the server `account` sends through said now, `at`: the largest message, and the most
    /// its files may come to. `None` for an account that has no such server, or whose place is too
    /// long to be kept.
    pub fn said(account: &Account, message: Option<u64>, attachments: Option<u64>, at: i64) -> Option<SendLimit> {
        let (server, user) = account.sending_place()?;
        SendLimit { server, user, message, attachments, said_at: at }.bounded()
    }

    /// It as it can be kept, whoever says it (a server, a run's result, a file): within bounds, and
    /// `None` when its place is too long to be one.
    fn bounded(self) -> Option<SendLimit> {
        let fits = self.server.len() <= MAX_PLACE && self.user.len() <= MAX_PLACE;
        fits.then(|| SendLimit { message: believed(self.message), attachments: believed_of_files(self.attachments), ..self })
    }

    /// Whether it says the same of the same place, whenever it was said.
    fn same_word(&self, other: &SendLimit) -> bool {
        self.server == other.server && self.user == other.user && self.message == other.message && self.attachments == other.attachments
    }
}

/// How much the server an account sends through takes ([`Mailbox::send_limits`]), as far as it is known.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SendLimits {
    /// The largest message, in octets as it is sent.
    pub message: Option<u64>,
    /// The most the files of one message may come to, in octets before they are encoded.
    pub attachments: Option<u64>,
}

impl Account {
    /// Whether its Outbox goes over SMTP rather than through Microsoft Graph (#2603): a personal
    /// Microsoft account kept in step through Graph. Never a shared mailbox, nor another kind.
    pub fn microsoft_sends_by_smtp(&self) -> bool {
        self.kind == AccountKind::Microsoft
            && !self.is_shared()
            && self.oauth.as_ref().is_some_and(|o| o.provider == OAuthProvider::Microsoft && o.is_personal(&self.email))
    }

    /// Where its mail is handed over and as whom: what a server says of how much it takes is said
    /// of this place alone. `None` for an account whose server says no such thing.
    pub fn sending_place(&self) -> Option<(String, String)> {
        let user = |name: &str| name.trim().to_string();
        match self.kind {
            AccountKind::Jmap => self.jmap.as_ref().map(|server| (server.session.trim().to_string(), user(&self.email))),
            AccountKind::Microsoft => self.microsoft_sends_by_smtp().then(|| (OUTLOOK_SMTP.to_string(), user(self.login()))),
            AccountKind::Imap => {
                let server = self.outgoing.as_ref()?;
                Some((format!("{}:{}", server.host.trim().to_ascii_lowercase(), server.port), user(self.outgoing_login())))
            }
            AccountKind::Local | AccountKind::Exchange | AccountKind::Zimbra | AccountKind::Unknown => None,
        }
    }

    /// What the server it sends through now last said it takes: nothing for what another server,
    /// or the same one to another user, said.
    pub fn send_limit_here(&self) -> Option<&SendLimit> {
        let said = self.send_limit.as_ref()?;
        let (server, user) = self.sending_place()?;
        (said.server == server && said.user == user).then_some(said)
    }

    /// Keep what its server said it takes, when it was said of the place it sends through now.
    /// Whether that is news: a server that says again what it said before changes nothing.
    pub fn learn_send_limit(&mut self, said: SendLimit) -> bool {
        if self.sending_place().is_none_or(|(server, user)| said.server != server || said.user != user) {
            return false;
        }
        let Some(said) = said.bounded() else { return false };
        if self.send_limit.as_ref().is_some_and(|before| before.same_word(&said)) {
            return false;
        }
        self.send_limit = Some(said);
        true
    }

    /// Forget what was said of a place it no longer sends through, and keep what a file says was
    /// said to what can be kept.
    pub fn clamp_send_limit(&mut self) {
        self.send_limit = self.send_limit_here().cloned().and_then(SendLimit::bounded);
    }
}

impl Mailbox {
    /// How much the server that mail written in `account` goes through takes, as far as it is
    /// known: what that server said, or for mail sent through Microsoft Graph (a shared mailbox's
    /// too) the largest message MailCraft hands it. Never a guess: nothing for an account whose
    /// server hasn't said.
    pub fn send_limits(&self, account: Id) -> SendLimits {
        let Some(account) = self.account(account) else { return SendLimits::default() };
        if account.kind == AccountKind::Microsoft && !account.microsoft_sends_by_smtp() {
            return SendLimits { message: Some(GRAPH_MESSAGE_LIMIT), attachments: None };
        }
        account.send_limit_here().map(|said| SendLimits { message: said.message, attachments: said.attachments }).unwrap_or_default()
    }
}
