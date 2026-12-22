// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! An error as a log line says it (#2682): `Error::logged` is the reason the owner reads, with a
//! server's code named only when it is one `ResponseCode` names. Any other is whatever letters and
//! digits the server wrote, which could be the password it was sent. The program's new-mail watch
//! logs its errors through it, from outside the crate.

use crate::error::UNLOGGED_CODE;
use crate::{EndpointError, Error, PolicyReason, ResponseCode, TransportError};

/// A code this program has no words for: a short identifier, as a server's codes are.
const NEW_CODE: &str = "ErrorNobodyHasWordsForThis";
/// A password, as a server that was sent it could write it back in place of a code: letters and
/// digits, as a code is.
const PASSWORD: &str = "Hunter2Secret";

#[test]
fn a_code_not_named_here_is_in_the_reason_but_not_in_the_log() {
    for code in [NEW_CODE, PASSWORD] {
        let refused = ResponseCode::from_name(code);
        assert_eq!(refused, ResponseCode::Other(code.to_owned()), "a short identifier is kept as the code it was");
        assert_eq!(refused.logged(), UNLOGGED_CODE);
        let error = Error::Server(refused);
        assert_eq!(error.logged(), format!("the server answered with {UNLOGGED_CODE}"));
        assert!(!error.logged().contains(code), "the log never names {code}: {}", error.logged());
        // The reason the owner reads is as it was, and names the code.
        assert_eq!(error.to_string(), format!("the server answered with {code}"));
    }
    // A name that is no code is not named either.
    let unnamed = Error::Server(ResponseCode::from_name(""));
    assert_eq!(unnamed.logged(), format!("the server answered with {UNLOGGED_CODE}"));
    assert_eq!(unnamed.to_string(), "the server answered with an unnamed error");
}

#[test]
fn a_code_named_here_is_named_in_the_log_as_in_the_reason() {
    for name in ["ErrorAccessDenied", "ErrorServerBusy", "ErrorInvalidRequest", "ErrorMailboxMoveInProgress", "ErrorInternalServerTransientError"] {
        let code = ResponseCode::from_name(name);
        assert_eq!(code.logged(), name);
        let error = Error::Server(code);
        assert_eq!(error.logged(), format!("the server answered with {name}"));
        assert_eq!(error.logged(), error.to_string());
    }
}

#[test]
fn every_other_error_is_logged_as_the_owner_reads_it() {
    let errors = [
        Error::Endpoint(EndpointError::NotEncrypted),
        Error::Transport(TransportError::Unreachable),
        Error::Unauthorized,
        Error::Blocked(PolicyReason::Disabled),
        Error::Blocked(PolicyReason::Other),
        Error::Forbidden,
        Error::Busy { back_off_ms: 2_500 },
        Error::Malformed,
        Error::Unexpected,
        Error::Unreadable,
        Error::TooLarge,
        Error::Status(502),
    ];
    for error in errors {
        assert_eq!(error.logged(), error.to_string(), "{error:?}");
    }
}
