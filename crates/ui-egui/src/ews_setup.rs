// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Setting up an Exchange server account (#252, E7): what the window asks of the host
//! ([`EwsSetupJob`]) and what the host tells it ([`EwsSetupEvent`]).
//!
//! The window only collects: an address, a password, perhaps the server's address and a user
//! name. The host does the rest on a thread of its own, and nothing is sent anywhere before the
//! owner presses Connect: it asks the DNS who takes the domain's mail, searches for the server
//! (Autodiscover), asks the owner before the sign-in goes to a host outside the domain, and tests
//! the account with one request for the Inbox. What comes back is what the page says, in words:
//! the host never hands the window a sentence a server wrote.
//!
//! The password travels in the job, in memory, and is in no log line. The shapes here have no
//! `Debug` that shows it.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Receiver;

use mailcraft_model::Id;

use crate::MailApp;

/// What the host is asked to do ([`crate::Services::ews_setup`]).
pub struct EwsSetupJob {
    /// The owner's address.
    pub email: String,
    /// The name to sign in with; empty means the address.
    pub username: String,
    /// The password. Empty for a job that only looks at the server's certificate.
    pub password: mailcraft_model::secret::Secret,
    /// The server's Exchange Web Services address when the owner typed it (no search is made);
    /// empty to search for it.
    pub url: String,
    /// The SHA-256 fingerprint of the one certificate the owner has just agreed to trust for this
    /// account although the system doesn't; empty for none.
    pub trusted: String,
    /// Only look at the certificate the server at `url` shows: nothing is signed in, so no
    /// password is sent ([`MailApp::review_ews_certificate`]).
    pub certificate_only: bool,
    /// A search before this test (the one that stopped at the certificate) found the mailbox's
    /// online archive kept in Exchange Online (#1818); false for an address the owner typed.
    pub cloud_archive: bool,
    /// Set when the owner gives up: the host stops at the next safe place.
    pub cancel: Arc<AtomicBool>,
    /// The owner's answers to the questions the host asks ([`EwsSetupEvent::Consent`]): yes or no.
    pub answers: Receiver<bool>,
}

impl std::fmt::Debug for EwsSetupJob {
    /// Which kind of job it is, and nothing of the owner's.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EwsSetupJob").field("searches", &self.url.is_empty()).field("certificate_only", &self.certificate_only).finish()
    }
}

/// Why the owner is asked before the sign-in goes to a host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EwsConsentReason {
    /// The search was sent on to another host.
    Redirect,
    /// The search was asked to start again with an address in another mail domain.
    OtherDomain,
    /// The server's settings name a mail server on another host.
    MailServer,
    /// A host in the owner's own domain that is not its Autodiscover server asks for the sign-in,
    /// or is named as the mail server by one that didn't have it (AU3-V1).
    SignIn,
    /// A host the domain's `autodiscover` name is an alias of, not named by its SRV record.
    Alias,
}

/// A certificate the owner may be asked to trust for this account.
#[derive(Clone, PartialEq, Eq)]
pub struct EwsCertificate {
    /// The address of the server that showed it: the account is added with this address, and the
    /// test is made again against it.
    pub url: String,
    /// The SHA-256 fingerprint, 64 lower-case hexadecimal digits.
    pub fingerprint: String,
    /// Who it was issued to.
    pub subject: String,
    /// Who issued it.
    pub issuer: String,
    /// The first moment it is valid, in seconds since 1970-01-01 UTC.
    pub not_before: i64,
    /// The last moment it is valid, in seconds since 1970-01-01 UTC.
    pub not_after: i64,
    /// It is not the first: the account trusted another one, and this is what the server shows now.
    pub changed: bool,
    /// The search that found the server found the mailbox's online archive kept in Exchange
    /// Online (#1818): the test made again once the certificate is trusted says so too.
    pub cloud_archive: bool,
}

impl std::fmt::Debug for EwsCertificate {
    /// The names and the fingerprint are an organisation's own: not for a log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EwsCertificate").field("changed", &self.changed).finish_non_exhaustive()
    }
}

/// Why a certificate can never be trusted, whatever the owner says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EwsCertificateFault {
    /// Its last day is past.
    Expired,
    /// Its first day has not come.
    NotYetValid,
    /// It is for another server.
    WrongName,
}

/// Why setting the account up came to nothing: each is a sentence the owner can act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EwsSetupFailure {
    /// Nobody answered at the usual places.
    Unreachable,
    /// The domain has no automatic setup.
    NoAutodiscover,
    /// A secure connection could not be set up.
    SecureConnection,
    /// The server's answer could not be read.
    Unreadable,
    /// The setup was sent somewhere that is not encrypted.
    InsecureRedirect,
    /// The server or the organisation refused.
    ServerRefused,
    /// The answer has no address for Exchange Web Services.
    NoExchangeAddress,
    /// The server wants a way of signing in that MailCraft doesn't speak yet.
    SignInNotSupported,
    /// The server's automatic setup takes only NTLM, which a typed server address is signed in to with.
    SignInNtlm,
    /// The owner did not agree to a host.
    Declined,
    /// The user name or password was not accepted.
    SignInRefused,
    /// Too many redirects in a row.
    TooManyRedirects,
    /// The organisation has switched Exchange Web Services off, or doesn't allow it.
    NotAllowed,
    /// The server answered, but not as an Exchange server does.
    NotExchange,
    /// The address or the user name can't be used.
    BadSettings,
    /// A certificate nobody may trust.
    Certificate(EwsCertificateFault),
    /// Anything else.
    Other,
}

/// How a setup job ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EwsSetupEnd {
    /// The account works: the Inbox could be had at this address.
    Works {
        /// The address of Exchange Web Services that worked.
        url: String,
        /// How the sign-in went: `basic` or `ntlm`.
        signed_in_with: String,
        /// The automatic setup found the mailbox's online archive kept in Exchange Online (#1818).
        cloud_archive: bool,
    },
    /// The mailbox is in Microsoft 365. Nothing was sent there; it is a Microsoft account.
    ExchangeOnline,
    /// The server's certificate needs the owner's say.
    Certificate(EwsCertificate),
    /// A job that only looked at the certificate: nothing needs the owner's say now.
    CertificateFine,
    /// It didn't work, and why.
    Failed(EwsSetupFailure),
}

/// What the host tells the window while a job is under way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EwsSetupEvent {
    /// May the sign-in go to `host`? The window asks the owner and sends the answer.
    Consent {
        /// The host (or mail domain) in question.
        host: String,
        /// Why it is asked.
        reason: EwsConsentReason,
    },
    /// The job is over.
    Finished(EwsSetupEnd),
}

impl MailApp {
    /// What File › Info says of how an Exchange server account's last run signed in, in words;
    /// `None` before any run has.
    pub(crate) fn ews_sign_in_words(&self, account: Id) -> Option<&'static str> {
        match self.ews_signed_in.get(&account).map(String::as_str) {
            Some("ntlm") => Some("NTLM"),
            Some("basic") => Some(tl!("Basic (user name and password over a secure connection)")),
            _ => None,
        }
    }
}
