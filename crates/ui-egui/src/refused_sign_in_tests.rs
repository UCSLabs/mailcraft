// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The passwords a system remembers, for the tests.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::SecretStore;

/// The passwords a system remembers, for the tests.
#[derive(Default)]
pub(crate) struct Kept(pub(crate) Mutex<HashMap<String, String>>);

impl SecretStore for Kept {
    fn get(&self, key: &str) -> Option<String> {
        self.0.lock().unwrap().get(key).cloned()
    }
    fn set(&self, key: &str, secret: &str) -> Result<(), mailcraft_host::SecretError> {
        self.0.lock().unwrap().insert(key.into(), secret.into());
        Ok(())
    }
    fn delete(&self, key: &str) {
        self.0.lock().unwrap().remove(key);
    }
}
