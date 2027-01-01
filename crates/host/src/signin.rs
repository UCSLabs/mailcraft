// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What a check of a stored sign-in hands over for Send/Receive and the credential store to keep
//! ([`Renewed`]). Signing in on the provider's page, and the check itself, are
//! `mailcraft_host_run::signin`.

use crate::Platform;
use crate::secrets::microsoft_secret_key;

/// A refresh token Microsoft rotated the stored one to in the answer to a check, the account's
/// own. It is not kept by the check: the caller keeps it ([`Renewed::keep`]) where it can first
/// make sure the account is still there, so that an answer arriving after the account was removed
/// never puts its sign-in back. Its `Debug` says nothing of either token.
pub struct Renewed {
    pub(crate) token: String,
    /// The token the check began with: the new one replaces that one only.
    pub(crate) from: String,
}

impl std::fmt::Debug for Renewed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Renewed(…)")
    }
}

impl Renewed {
    /// The refresh `token` a check that began with `from` was answered with.
    pub fn new(token: String, from: String) -> Self {
        Renewed { token, from }
    }

    /// Keep it as the sign-in of the account at `email`, in place of the one the check began
    /// with, and only while that one is still the one kept: a sign-in forgotten meanwhile, or
    /// replaced by a newer sign-in, is never written over by an older answer. A store that refuses
    /// leaves the old token, which is good until Microsoft says otherwise.
    pub fn keep(&self, platform: &dyn Platform, email: &str) {
        let Some(store) = platform.secrets() else { return };
        let key = microsoft_secret_key("refresh", email);
        // A look, then a write, with no lock between them: what serialises them is the caller.
        // Every writer of a sign-in (a sign-in, a permission given, a renewal, a removal,
        // forgetting the sign-ins) runs on the session's thread (the phone's `Core::call`), one job
        // after another, so nothing writes this entry between the look and the write.
        if store.get(&key).as_deref() == Some(self.from.as_str()) {
            let _ = store.set(&key, &self.token);
        }
    }
}
