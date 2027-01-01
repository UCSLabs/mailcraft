// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! One sign-in at a time for each Zimbra account, going with the newest trusted-device token
//! this process knows. A server may roll the token on every use and take only the one it gave
//! last: two jobs of one account created with the stored token would send it a second time as a
//! dead one — answered with a wanted code, which the window takes for the sign-in's end. So the
//! jobs of an account take turns: before it signs in a job locks the account's entry here and,
//! while it holds it, swaps its token for the newest the process heard of when the entry is of
//! the same device. The trust a sign-in brought is written to the entry by the job's `keep`
//! before it lets go, and the next job's sign-in goes with it.
//!
//! Only the sign-in part takes a turn: once `keep` has run — or the call ended without reaching
//! one — the job goes on unlocked. A sign-in refused or wanted a code that went with a trusted
//! token ends the entry (that token is dead); a lost network doesn't. Giving the trusted device
//! back keeps its turn for the whole call and empties the entry, whatever comes of it.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};

use mailcraft_zimbra::{Credentials, Secret};

/// Which account an entry is for: its server's address as the request names it, its user name,
/// and its address.
pub(crate) type Key = (String, String, String);

/// The key of the account a job signs in for.
pub(crate) fn key(url: &str, username: &str, email: &str) -> Key {
    (url.trim().to_string(), username.to_string(), email.to_string())
}

/// The accounts' newest trusted-device tokens. Entries live for the process (one per account:
/// `Box::leak`, so a turn's guard needs no borrow of this map). An account's entry is never
/// taken out of the map — a give-back empties it — so a turn's lock is the same one for every
/// sign-in of the account, whenever it comes.
#[derive(Default)]
pub(crate) struct Devices {
    entries: Mutex<HashMap<Key, &'static Mutex<Option<(Secret, String)>>>>,
}

/// The ledger every job of the process shares.
pub(crate) static DEVICES: LazyLock<Devices> = LazyLock::new(Devices::default);

impl Devices {
    /// The account's entry, made on first use.
    fn entry(&self, key: &Key) -> &'static Mutex<Option<(Secret, String)>> {
        let mut map = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        map.entry(key.clone()).or_insert_with(|| Box::leak(Box::new(Mutex::new(None))))
    }

    /// The job's turn at the account's sign-in: no other job of the account gets one until it
    /// ends. When the `credentials` carry a trusted device whose token the entry knows a newer
    /// of (its own device id's), they are made to go with that.
    pub(crate) fn turn(&self, key: Key, credentials: &mut Credentials) -> Turn {
        let entry = self.entry(&key);
        let guard = entry.lock().unwrap_or_else(|e| e.into_inner());
        if let (Some((_, device)), Some((newest, held))) = (credentials.trusted.as_ref(), guard.as_ref())
            && device == held
        {
            credentials.trusted = Some((newest.clone(), device.clone()));
        }
        Turn { guard }
    }
}

/// A job's turn at an account's sign-in, held until it is dropped (the account's entry's lock,
/// kept the whole time). The trust the sign-in brought goes into the entry by [`Turn::keep`]
/// before the turn is let go.
pub(crate) struct Turn {
    guard: MutexGuard<'static, Option<(Secret, String)>>,
}

impl Turn {
    /// What the sign-in brought: a trusted-device token with its device is the newest the
    /// process knows.
    pub(crate) fn keep(&mut self, brought: &mailcraft_zimbra::Trust) {
        if let Some(token) = &brought.token
            && !brought.device.is_empty()
        {
            *self.guard = Some((Secret::new(token.expose()), brought.device.clone()));
        }
    }

    /// The token the sign-in went with is dead (the server refused it or wanted a code for it):
    /// the entry forgets it.
    pub(crate) fn clear(&mut self) {
        *self.guard = None;
    }
}

#[cfg(test)]
#[path = "zimbra_devices_tests.rs"]
mod tests;
