// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What the host answers when a mail server can't be used, for the window's tests, which have no
//! network (`test-support`). `mailcraft-host-run`'s tests hold each to what a real check and a
//! real Send/Receive say.

use mailcraft_i18n::{Arg, Text, said};
use mailcraft_model::sync::{SignInNo, SyncResult};

/// A check of an account whose server announces `LOGINDISABLED`.
pub fn takes_no_password() -> Text {
    sign_in_failed(said!("the server doesn't take a password on this connection"))
}

/// A check of an account whose server refuses the sign-in with `reason`.
pub fn refused(reason: &str) -> Text {
    sign_in_failed(Text::verbatim_answer(reason, "NO", Some("LOGIN")))
}

/// A Send/Receive of an account whose server announces `LOGINDISABLED`.
pub fn synced_where_no_password_is_taken() -> SyncResult {
    unclear(takes_no_password(), false)
}

/// A Send/Receive of an account whose server refuses the sign-in with `reason`, which doesn't say
/// that the password is wrong.
pub fn synced_with_a_refusal(reason: &str) -> SyncResult {
    unclear(refused(reason), true)
}

fn unclear(why: Text, ask: bool) -> SyncResult {
    let mut result = SyncResult { auth_refused: Some(false), ..Default::default() };
    let why = no_new_mail(why);
    result.sign_in_unclear = Some(SignInNo { said: why.to_string(), ask });
    result.problem(why);
    result
}

fn sign_in_failed(reason: Text) -> Text {
    said!("sign-in failed: {reason}", reason = Arg::said(reason))
}

fn no_new_mail(why: Text) -> Text {
    Text::new("{what}: {error}", vec![("what", Arg::said(said!("Couldn't check for new mail"))), ("error", Arg::said(why))])
}
