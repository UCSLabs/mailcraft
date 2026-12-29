// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What the window does when a server turns a sign-in down is #1556's
//! ([`crate::MailApp::ews_password_refused`]); what is left here is the credential store its
//! tests share.

#[cfg(test)]
#[path = "refused_sign_in_tests.rs"]
pub(crate) mod tests;
