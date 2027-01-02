// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What can go wrong with a connection, a server or a service ([`NetError`]), and a secret blanked
//! out of what a server wrote back.

use mailcraft_i18n::{Arg, Text, said};

use crate::cert::CertificateProblem;

/// Canonical, non-sensitive reason that Google's refresh grant was revoked or expired.
/// A provider's error description is never used to decide whether to discard a token.
pub const GOOGLE_REFRESH_REVOKED: &str = "Google's previous authorization has expired or been revoked";

/// What went wrong. The reasons that are MailCraft's own words are texts the window says in
/// its language ([`Text`], made with `said!`); what a server or the system said is kept as it
/// said it. The English ([`Display`](std::fmt::Display)) is what the CLI, MCP and the log read
/// (#872).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetError {
    Connect {
        host: String,
        reason: Text,
    },
    Tls {
        host: String,
        reason: Text,
    },
    Proto(mailcraft_proto::ProtoError),
    Config(Text),
    /// The server refused a command of the account check (`mailcraft_net::test_account`): the protocol and
    /// the command's fixed name, never its arguments, and why, as [`mailcraft_proto::ProtoError::Rejected`]
    /// holds it.
    Refused {
        protocol: &'static str,
        command: &'static str,
        reason: Text,
    },
    /// The owner called the sign-in on the provider's page off (`mailcraft_net::oauth::sign_in`).
    SignInCancelled,
    /// The sign-in on the provider's page wasn't finished in the time it is waited for.
    SignInTimedOut,
    /// The sign-in is good, but it doesn't cover what was asked for until the owner agrees to
    /// that on the provider's page: a token for Microsoft Graph, for an owner who was never
    /// asked (`mailcraft_net::oauth::refresh_for`). Signing in to mail again is
    /// not the cure; `mailcraft_net::oauth::sign_in_for` is.
    ConsentNeeded(String),
    /// The service took the sign-in and won't do this for the account all the same (Microsoft
    /// Graph's 403): asking again changes nothing.
    Forbidden(String),
    /// "Not now, later" (Microsoft Graph's 429, 503 and 504). `retry_after` is how many
    /// seconds the service asked to be left alone for, when it said.
    Busy {
        text: String,
        retry_after: Option<u32>,
    },
    /// The system does not trust the server's certificate, or it is one nobody may trust
    /// ([`https`](crate::https)): what setup shows is in it. It holds nothing of the
    /// certificate in its text.
    Certificate(Box<CertificateProblem>),
    /// A shared mailbox Microsoft won't open for the owner of the token (#70), by Graph's own
    /// code: asking again by itself changes nothing.
    SharedRefused(mailcraft_model::sync::SharedRefusal),
}

impl From<mailcraft_proto::ProtoError> for NetError {
    fn from(e: mailcraft_proto::ProtoError) -> NetError {
        NetError::Proto(e)
    }
}

impl std::fmt::Display for NetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.said(), f)
    }
}

impl std::error::Error for NetError {}

impl NetError {
    /// The error as the owner is told it, in words the window can say in its language: those
    /// of the mail servers' sign-in and connection, and the account's settings. (What
    /// Microsoft's sign-in and Graph say is still English for now.)
    pub fn said(&self) -> Text {
        match self {
            NetError::Connect { host, reason } => said!("couldn't reach {host}: {reason}", host, reason = Arg::said(reason.clone())),
            NetError::Tls { host, reason } => {
                said!("couldn't make a secure connection to {host}: {reason}", host, reason = Arg::said(reason.clone()))
            }
            NetError::Proto(e) => e.said(),
            NetError::Config(why) => why.clone(),
            NetError::Refused { protocol, command, reason } => refused_said(protocol, command, reason.clone()),
            NetError::SignInCancelled => Text::verbatim("the sign-in was cancelled"),
            NetError::SignInTimedOut => Text::verbatim("the sign-in wasn't finished in time"),
            NetError::ConsentNeeded(text) => Text::verbatim(format!("permission is still to be given: {text}")),
            NetError::Forbidden(text) | NetError::Busy { text, .. } => Text::verbatim(text.clone()),
            NetError::Certificate(problem) => Text::verbatim(problem.to_string()),
            NetError::SharedRefused(refusal) => Text::verbatim(refusal.said()),
        }
    }

    /// The same error with `secret` (a password, a token) blanked out, should a server have written it back.
    pub fn without(self, secret: &str) -> NetError {
        self.without_all(&[secret])
    }

    /// The same error with every one of `secrets` blanked out at once ([`blank_all`]): one that
    /// overlaps another leaves no part of either behind (#2426).
    pub fn without_all(self, secrets: &[&str]) -> NetError {
        use mailcraft_proto::ProtoError as P;
        let clean = |text: String| blank_all(&text, secrets);
        let blank = |text: Text| text.map_plain(&|said: String| blank_all(&said, secrets));
        match self {
            NetError::Connect { host, reason } => NetError::Connect { host, reason: blank(reason) },
            NetError::Tls { host, reason } => NetError::Tls { host, reason: blank(reason) },
            NetError::Config(text) => NetError::Config(blank(text)),
            NetError::Refused { protocol, command, reason } => NetError::Refused { protocol, command, reason: blank(reason) },
            NetError::Proto(e) => NetError::Proto(match e {
                P::Io(text) => P::Io(blank(text)),
                P::Protocol(text) => P::Protocol(blank(text)),
                P::Rejected(text) => P::Rejected(blank(text)),
                P::Auth(text) => P::Auth(blank(text)),
                P::Unsent(text) => P::Unsent(blank(text)),
                P::SignInEnded(text) => P::SignInEnded(blank(text)),
                P::NotSignedIn(text) => P::NotSignedIn(blank(text)),
                P::SignInBusy(text) => P::SignInBusy(blank(text)),
            }),
            NetError::ConsentNeeded(text) => NetError::ConsentNeeded(clean(text)),
            NetError::Forbidden(text) => NetError::Forbidden(clean(text)),
            NetError::Busy { text, retry_after } => NetError::Busy { text: clean(text), retry_after },
            unworded @ (NetError::SignInCancelled | NetError::SignInTimedOut | NetError::SharedRefused(_) | NetError::Certificate(_)) => unworded,
        }
    }

    /// Whether a sign-in that is good doesn't cover what was asked for yet
    /// ([`NetError::ConsentNeeded`]): the owner has to agree to it on the provider's page,
    /// which is not signing in again.
    pub fn is_consent_needed(&self) -> bool {
        matches!(self, NetError::ConsentNeeded(_))
    }

    /// Whether the other side refused the sign-in itself (a wrong password, a token or refresh
    /// token it no longer takes), as against trouble reaching it: only then is asking the
    /// owner to sign in again the cure. A sign-in that never went out (a password with a NUL, a
    /// token the server takes no way: `ProtoError::Unsent`) is no refusal: signing in again
    /// wouldn't mend it (#1556 review). Nor is one that didn't say the password is wrong
    /// ([`Self::unclear_sign_in`]).
    pub fn is_refused_sign_in(&self) -> bool {
        matches!(self, NetError::Proto(mailcraft_proto::ProtoError::Auth(_)))
    }

    /// Whether a sign-in with a password came to nothing without the server saying that the
    /// password is wrong: it is kept, and not shown to the server again and again. Whether the
    /// owner is asked for it: not when the server named another reason.
    pub fn unclear_sign_in(&self) -> Option<bool> {
        match self {
            NetError::Proto(mailcraft_proto::ProtoError::NotSignedIn(_)) => Some(true),
            NetError::Proto(mailcraft_proto::ProtoError::SignInBusy(_)) => Some(false),
            _ => None,
        }
    }

    /// Whether the mail server refused a token because it doesn't cover mail
    /// ([`mailcraft_proto::ProtoError::is_scope_missing`]): a renewed token won't either, so
    /// it isn't renewed for it; the owner signs in again (#1844 review).
    pub fn is_scope_missing(&self) -> bool {
        matches!(self, NetError::Proto(e) if e.is_scope_missing())
    }

    /// The server let go of a sign-in part-way through a session (#1556): Microsoft ends it with
    /// `BYE … AccessTokenExpired`, and a server may answer a command with the RFC 5530
    /// `AUTHENTICATIONFAILED` code. Known by what the protocol reader saw (that code, that
    /// `BYE`), never by the words of an error, which may repeat ours (a recipient's address).
    pub fn is_spent_token(&self) -> bool {
        matches!(self, NetError::Proto(mailcraft_proto::ProtoError::SignInEnded(_)))
    }

    /// A Google refresh grant was explicitly revoked or expired; a transient failure
    /// or a denied browser consent must never make us erase an otherwise usable token.
    pub fn is_revoked_google_refresh(&self) -> bool {
        matches!(self, NetError::Proto(mailcraft_proto::ProtoError::Auth(reason)) if reason.to_string() == GOOGLE_REFRESH_REVOKED)
    }

    /// Whether the other side couldn't be reached or stopped answering, as against an answer
    /// that says no: trying again later is what there is to do.
    pub fn is_unreachable(&self) -> bool {
        matches!(self, NetError::Connect { .. } | NetError::Tls { .. } | NetError::Proto(mailcraft_proto::ProtoError::Io(_)))
    }

    /// Whether the connection the error came from can't be used any more.
    pub fn is_fatal(&self) -> bool {
        use mailcraft_proto::ProtoError as P;
        !matches!(
            self,
            NetError::Proto(P::Rejected(_) | P::Auth(_) | P::Unsent(_) | P::NotSignedIn(_) | P::SignInBusy(_))
                | NetError::Config(_)
                | NetError::Refused { .. }
        )
    }

    /// The error with the `command` the server refused named in it. A plain
    /// [`ProtoError::Rejected`](mailcraft_proto::ProtoError::Rejected) (a command refused before
    /// the sign-in) becomes [`NetError::Refused`]. A sign-in command the server refused has
    /// already been turned into [`ProtoError::NotSignedIn`] or [`ProtoError::SignInBusy`] (the
    /// password was on the wire): its kind is kept, so the password gate and what is forgotten
    /// still read it, and only its reason is wrapped, so the owner reads
    /// "sign-in failed: the server refused the IMAP command LOGIN: …". Anything else, a wrong
    /// password ([`ProtoError::Auth`]) included, is left as it was.
    pub fn naming(self, protocol: &'static str, command: Option<&'static str>) -> NetError {
        use mailcraft_proto::ProtoError as P;
        match (self, command) {
            (NetError::Proto(P::Rejected(reason)), Some(command)) => NetError::Refused { protocol, command, reason },
            (NetError::Proto(P::NotSignedIn(reason)), Some(command)) => NetError::Proto(P::NotSignedIn(refused_said(protocol, command, reason))),
            (NetError::Proto(P::SignInBusy(reason)), Some(command)) => NetError::Proto(P::SignInBusy(refused_said(protocol, command, reason))),
            (other, _) => other,
        }
    }
}

/// The owner-facing wording for a refused command: the protocol, the command's fixed name
/// (never its arguments) and why. Shared by [`NetError::Refused`] and by a sign-in error that
/// keeps its kind but names the command in its reason, so both go through one translated
/// template (#1289).
fn refused_said(protocol: &'static str, command: &'static str, reason: Text) -> Text {
    said!("the server refused the {protocol} command {command}: {reason}", protocol, command, reason = Arg::said(reason))
}

/// `text` with `secret` blanked out.
pub fn scrub(text: &str, secret: &str) -> String {
    if secret.is_empty() || !text.contains(secret) { text.to_string() } else { text.replace(secret, "***") }
}

/// `text` with every one of `hidden` blanked out at once, for a GNOME account's separate
/// incoming and outgoing passwords: matched against the original line, so one that overlaps
/// another leaves no part of either behind (blanking them one after the other could).
pub fn blank_all(text: &str, hidden: &[&str]) -> String {
    if !hidden.iter().any(|s| !s.is_empty() && text.contains(*s)) {
        return text.to_owned();
    }
    // A hostile reply can repeat a long credential at almost every offset. In that case
    // hide the whole line instead of spending unbounded work comparing overlapping matches.
    let comparison_bytes = hidden.iter().fold(0usize, |total, s| total.saturating_add(s.len()));
    if text.len().saturating_mul(comparison_bytes) > 32 * 1024 * 1024 {
        return "***".to_owned();
    }
    let mut clean = String::with_capacity(text.len());
    let mut hidden_until = 0;
    for (offset, character) in text.char_indices() {
        let rest = text.get(offset..).unwrap_or_default();
        let longest = hidden.iter().filter(|s| !s.is_empty() && rest.starts_with(**s)).map(|s| s.len()).max().unwrap_or(0);
        if longest > 0 {
            if offset >= hidden_until {
                clean.push_str("***");
            }
            hidden_until = hidden_until.max(offset.saturating_add(longest));
        } else if offset >= hidden_until {
            clean.push(character);
        }
    }
    clean
}
