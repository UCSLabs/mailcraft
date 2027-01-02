// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What kind of trouble the check of a mail server ended in ([`crate::test_account`]), for a form
//! that shows it beside the fields it is about.

use mailcraft_i18n::Text;
use mailcraft_model::Server;
use mailcraft_proto::ProtoError;

use crate::NetError;
use crate::transport::{self, Service};

/// What kind of trouble a mail server gave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerFault {
    /// Nothing came back in the time a server is given, on connecting or once connected.
    NoAnswer,
    /// The server's name couldn't be looked up, or has no address. (A device that is offline looks
    /// no name up either.)
    NameNotFound,
    /// The computer is there and takes no connection on the port.
    ConnectionRefused,
    /// There was no secure connection to be had: the handshake, the certificate, or no STARTTLS.
    NotSecure,
    /// The server said that the user name or the password is wrong.
    SignInRefused,
    /// The server turned the sign-in away without saying that the password is wrong, which it may be.
    SignInUnclear,
    /// Anything else; the reason is all there is to tell.
    Other,
}

/// The port `server`, for incoming mail over IMAP, is asked at: its own, or the usual one for its
/// security when it names none.
pub fn imap_port(server: &Server) -> u16 {
    transport::port(server, Service::Imap)
}

/// [`imap_port`] of a server for outgoing mail over SMTP.
pub fn smtp_port(server: &Server) -> u16 {
    transport::port(server, Service::Smtp)
}

impl NetError {
    /// What kind of trouble the error is.
    pub fn fault(&self) -> ServerFault {
        match self {
            NetError::Connect { reason, .. } => transport::connect_fault(reason),
            NetError::Tls { .. } | NetError::Certificate(_) => ServerFault::NotSecure,
            // (Offered, and then refused: the check goes no further without it.)
            NetError::Refused { command: "STARTTLS", .. } => ServerFault::NotSecure,
            NetError::Proto(e) if e.is_unanswered() => ServerFault::NoAnswer,
            NetError::Proto(ProtoError::Auth(_)) => ServerFault::SignInRefused,
            // (A server too busy for a sign-in says nothing of the password.)
            e if e.unclear_sign_in() == Some(true) => ServerFault::SignInUnclear,
            _ => ServerFault::Other,
        }
    }

    /// Why, without the server's name and the kind of trouble before it ([`NetError::said`] has both).
    pub fn reason(&self) -> Text {
        match self {
            NetError::Connect { reason, .. } | NetError::Tls { reason, .. } => reason.clone(),
            NetError::Proto(e) => e.reason().clone(),
            other => other.said(),
        }
    }
}
