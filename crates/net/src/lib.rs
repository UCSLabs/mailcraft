// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! MailCraft's network side, for the desktop app and the CLI.
//!
//! Sockets and TLS under the protocol clients of `mailcraft-proto`: [`test_account`] checks a
//! sign-in, [`send`] sends one message through SMTP, and [`sync`] synchronises with the account's
//! servers both ways: it sends the Outbox, pushes the flag changes, moves and deletions made
//! here to IMAP, and downloads new mail, flag changes and removals from there. [`oauth`]
//! signs the owner in on the provider's own page, for accounts whose servers take an access
//! token (SASL XOAUTH2) instead of a password, and [`lookup_mx`] finds out where a domain's mail
//! goes, which tells its provider. [`graph`] asks Microsoft Graph for what a Microsoft 365
//! account has that IMAP and SMTP don't reach: sending where SMTP is switched off, the calendar,
//! the contacts, and which folders the owner keeps under Favorites in Outlook. [`report`] sends
//! a problem report the owner wrote to the project's report relay, on their click. All of them
//! block, so a host calls them on a background thread; every connection has timeouts.
//!
//! A password or a token is only ever sent inside TLS, or to a server on this machine. It never
//! appears in an error or a log line.
//!
//! On the web this crate is empty but for [`AVAILABLE`]: a browser can't open sockets.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

/// Whether this build can talk to mail servers.
#[cfg(target_arch = "wasm32")]
pub const AVAILABLE: bool = false;

#[cfg(not(target_arch = "wasm32"))]
pub mod dav;
#[cfg(not(target_arch = "wasm32"))]
pub mod dav_find;
#[cfg(not(target_arch = "wasm32"))]
mod favorite_paths;
#[cfg(not(target_arch = "wasm32"))]
pub mod gmail;
#[cfg(not(target_arch = "wasm32"))]
pub mod graph;
#[cfg(not(target_arch = "wasm32"))]
pub mod idle;
#[cfg(test)]
mod idle_tests;
#[cfg(not(target_arch = "wasm32"))]
mod imap_fetch;
#[cfg(not(target_arch = "wasm32"))]
mod kinds;
#[cfg(not(target_arch = "wasm32"))]
pub mod oauth;
#[cfg(not(target_arch = "wasm32"))]
mod push;
#[cfg(not(target_arch = "wasm32"))]
mod send;
#[cfg(not(target_arch = "wasm32"))]
mod sync;

// (`cfg(test)` on its own line: that is how clippy knows test code, which may unwrap.)
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod custom_oauth_sync_tests;
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod tests;

// What stands under this crate (`mailcraft-net-base`): passed on under the names it has always had
// here, as far as other crates use it. The rest is this crate's alone, and no other crate may name
// `mailcraft-net-base` (`cargo xtask layers`).
/// The fake IMAP and SMTP servers of the tests, on this machine alone; never in a build that isn't a test's.
#[cfg(any(test, feature = "stand-in"))]
#[cfg(not(target_arch = "wasm32"))]
pub use mailcraft_net_base::fake;
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
use mailcraft_net_base::tls_test_support;
#[cfg(not(target_arch = "wasm32"))]
use mailcraft_net_base::{blank_all, http, kept, scrub, transport, xml_text};
#[cfg(not(target_arch = "wasm32"))]
pub use mailcraft_net_base::{https, report, subscription, update, update_download};

/// Fetching a message's pictures and what is asked for the same way (`mailcraft_net_base::pictures`).
#[cfg(not(target_arch = "wasm32"))]
pub mod pictures {
    pub use mailcraft_net_base::pictures::{
        Cancel, MAX_BYTES, MAX_REDIRECTS, PATIENCE, PictureError, fetch, fetch_cancellable, fetch_secure_cancellable, fetch_unencrypted, is_public,
        unsubscribe,
    };
    pub(crate) use mailcraft_net_base::pictures::{Limits, Reach, Sent, ask_with, unpack};
}

#[cfg(not(target_arch = "wasm32"))]
pub use native::*;

/// A Google mail access token is for Google's IMAP/SMTP servers alone. Never send it to
/// servers copied from a mailbox file or chosen by a plugin/agent. Loopback is only permitted
/// inside this crate's synthetic protocol tests.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn google_destination(account: &mailcraft_model::Account, host: &str, expected: &str) -> Result<(), NetError> {
    if account.oauth.as_ref().is_some_and(|oauth| oauth.provider == mailcraft_model::OAuthProvider::Google) {
        let name = host.trim().trim_end_matches('.');
        if !(name.eq_ignore_ascii_case(expected) || (cfg!(test) && name.eq_ignore_ascii_case("127.0.0.1"))) {
            return Err(NetError::Config(mailcraft_i18n::said!(
                "Google OAuth access tokens may only be sent to Google's Gmail IMAP and SMTP servers"
            )));
        }
    }
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use mailcraft_i18n::said;
    use mailcraft_model::Account;

    pub use crate::imap_fetch::{fetch_imap, fetch_imap_in};
    pub use crate::send::send;
    pub use crate::sync::{sync, sync_with, sync_with_password_retry, token_may_go_to};
    #[doc(hidden)]
    pub use mailcraft_net_base::read_autoconfig_for_fuzzing;
    pub use mailcraft_net_base::{
        AutodiscoverTargets, CertificateFault, CertificateInfo, CertificateProblem, DavRecords, DavService, NetError, PLACES, Places, SrvTarget,
        autodiscover_hosts, autodiscover_hosts_at, autodiscover_targets, autodiscover_targets_at, describe_certificate, discover, discover_at,
        lookup_autodiscover, lookup_autodiscover_at, lookup_dav, lookup_dav_at, lookup_mx, lookup_mx_at, pin_check_under_way, system_trust_anchors,
    };

    /// Whether this build can talk to mail servers.
    pub const AVAILABLE: bool = true;

    /// What an account that signs in with OAuth is told while there is no token for it.
    pub(crate) fn not_signed_in(account: &Account) -> NetError {
        let who: String = account.email.trim().chars().filter(|c| !c.is_control()).take(80).collect();
        NetError::Config(if who.is_empty() { said!("sign in to the account first") } else { said!("sign in to {who} first", who) })
    }

    /// Check that the account's servers accept the sign-in (IMAP login, then SMTP EHLO/AUTH when an outgoing server is set).
    ///
    /// `secret` is the account's password, or the access token of an account that signs in with
    /// OAuth ([`Account::oauth`]).
    pub fn test_account(account: &Account, secret: &str) -> Result<(), NetError> {
        test_account_with(account, secret, None)
    }

    /// [`test_account`], with the password the outgoing server signs in with when it has one of
    /// its own ([`Account::outgoing_own_sign_in`], #1089). `None` is the account's password only
    /// when the outgoing server has no sign-in of its own; one that has requires its password.
    pub fn test_account_with(account: &Account, secret: &str, outgoing_secret: Option<&str>) -> Result<(), NetError> {
        test_account_until(account, secret, outgoing_secret, &std::sync::atomic::AtomicBool::new(false))
    }

    /// [`test_account_with`], called off by setting `cancel`: nothing more is sent to either server
    /// from then on.
    pub fn test_account_until(
        account: &Account,
        secret: &str,
        outgoing_secret: Option<&str>,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<(), NetError> {
        let patience = crate::transport::Patience::default();
        let stopped = || match cancel.load(std::sync::atomic::Ordering::Relaxed) {
            true => Err(NetError::Proto(mailcraft_proto::ProtoError::Io(crate::transport::STOPPED.into()))),
            false => Ok(()),
        };
        if account.incoming.is_none() && account.outgoing.is_none() {
            return Err(NetError::Config(said!("the account has no mail servers to check")));
        }
        if account.incoming.is_some() {
            stopped()?;
            let mut refused = None;
            let imap = crate::sync::open_imap_attempt(account, secret, &patience, Some(cancel), None, &mut None, &mut refused)
                .map_err(|e| e.naming("IMAP", refused).without(secret))?;
            let _ = imap.logout();
        }
        if account.outgoing.is_some() {
            // A sign-in of the outgoing server's own is never given the account's password: it is
            // asked for, rather than sent to a server it was not kept for (#1089).
            if account.outgoing_own_sign_in && outgoing_secret.is_none() {
                return Err(NetError::Config(said!("enter a password to sign in")));
            }
            stopped()?;
            let smtp_secret = outgoing_secret.unwrap_or(secret);
            let mut refused = None;
            let smtp = crate::send::open_smtp_noting(account, smtp_secret, &patience, Some(cancel), outgoing_secret.is_some(), &mut refused)
                .map_err(|e| e.naming("SMTP", refused).without_all(&[secret, smtp_secret]))?;
            let _ = smtp.quit();
        }
        Ok(())
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod password_tests;

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod dsn_tests;

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod refused_command_tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod said_tests;

// (`cfg(test)` on its own line, so that clippy knows the helpers that unwrap are test code.)
#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod verifier_tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod goa_tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod imap_password_retry_tests;
