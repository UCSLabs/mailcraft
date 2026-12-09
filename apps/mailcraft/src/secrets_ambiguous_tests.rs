// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A credential store that finds one entry twice: KDE's Secret Service (ksecretd) can answer a
//! search with the same item listed twice, and the store then calls the lookup ambiguous. A
//! sign-in kept there is still the one sign-in: read, written over and deleted as such. Fake store
//! only.

use std::any::Any;
use std::collections::HashMap;
use std::sync::Arc;

use keyring_core::api::{CredentialApi, CredentialStoreApi};
use keyring_core::{Credential, CredentialStore, Entry, Error, Result, mock};
use mailcraft_host::SecretStore;

use super::os::{self, OsStore};

/// keyring's mock store, where an entry that is there is found twice, as ksecretd finds it.
#[derive(Debug)]
struct Twice(Arc<CredentialStore>);

#[derive(Debug)]
struct TwiceEntry {
    store: Arc<CredentialStore>,
    service: String,
    user: String,
}

impl TwiceEntry {
    fn one(&self) -> Result<Entry> {
        self.store.build(&self.service, &self.user, None)
    }

    /// Both of what a search finds, when the entry is there at all.
    fn found(&self) -> Result<Vec<Entry>> {
        self.one()?.get_secret()?;
        Ok(vec![self.one()?, self.one()?])
    }
}

impl CredentialApi for TwiceEntry {
    fn set_secret(&self, secret: &[u8]) -> Result<()> {
        // As the Secret Service store does: one item found is written over, none is made.
        match self.found() {
            Ok(found) => Err(Error::Ambiguous(found)),
            Err(Error::NoEntry) => self.one()?.set_secret(secret),
            Err(e) => Err(e),
        }
    }

    fn get_secret(&self) -> Result<Vec<u8>> {
        Err(Error::Ambiguous(self.found()?))
    }

    fn delete_credential(&self) -> Result<()> {
        Err(Error::Ambiguous(self.found()?))
    }

    fn get_credential(&self) -> Result<Option<Arc<Credential>>> {
        Err(Error::Ambiguous(self.found()?))
    }

    fn get_specifiers(&self) -> Option<(String, String)> {
        Some((self.service.clone(), self.user.clone()))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl CredentialStoreApi for Twice {
    fn vendor(&self) -> String {
        "twice".into()
    }

    fn id(&self) -> String {
        "twice".into()
    }

    fn build(&self, service: &str, user: &str, _: Option<&HashMap<&str, &str>>) -> Result<Entry> {
        let entry = TwiceEntry { store: self.0.clone(), service: service.into(), user: user.into() };
        Ok(Entry::new_with_credential(Arc::new(entry)))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn backend() -> (OsStore, Arc<CredentialStore>) {
    let mock: Arc<CredentialStore> = mock::Store::new().unwrap();
    let twice: Arc<CredentialStore> = Arc::new(Twice(mock.clone()));
    (OsStore::with(Box::new(move || Ok(twice.clone()))), mock)
}

fn entry(mock: &Arc<CredentialStore>, name: &str) -> Entry {
    mock.build(os::SERVICE, name, None).unwrap()
}

/// A sign-in kept in two pieces, each found twice, is read back whole: the account syncs.
#[test]
fn a_secret_found_twice_is_read() {
    let (store, mock) = backend();
    let key = "refresh:ada@mailcraft.example";
    entry(&mock, &format!("{key}#n")).set_password("2").unwrap();
    entry(&mock, &format!("{key}#0")).set_password("first-").unwrap();
    entry(&mock, &format!("{key}#1")).set_password("second").unwrap();
    assert_eq!(store.get(key).as_deref(), Some("first-second"));
    assert_eq!(store.take_trouble(), None);
}

/// A new sign-in over one found twice is kept, and nothing of the longer one stays.
#[test]
fn a_secret_found_twice_is_written_over_and_deleted() {
    let (store, mock) = backend();
    let key = "refresh:ada@mailcraft.example";
    entry(&mock, &format!("{key}#n")).set_password("2").unwrap();
    entry(&mock, &format!("{key}#0")).set_password("old-").unwrap();
    entry(&mock, &format!("{key}#1")).set_password("token").unwrap();

    store.set(key, "new").unwrap();
    assert_eq!(store.get(key).as_deref(), Some("new"));
    assert!(matches!(entry(&mock, &format!("{key}#1")).get_password(), Err(Error::NoEntry)));

    store.delete(key);
    assert_eq!(store.get(key), None);
    for part in ["n", "0", "1"] {
        assert!(matches!(entry(&mock, &format!("{key}#{part}")).get_password(), Err(Error::NoEntry)));
    }
    assert_eq!(store.take_trouble(), None, "an item gone after its first listing is no trouble");
}

/// Entries found for one name that hold different things are no secret at all.
#[test]
fn entries_that_disagree_are_not_used() {
    let mock: Arc<CredentialStore> = mock::Store::new().unwrap();
    let a = mock.build(os::SERVICE, "a", None).unwrap();
    let b = mock.build(os::SERVICE, "b", None).unwrap();
    a.set_password("one").unwrap();
    b.set_password("other").unwrap();
    assert_eq!(os::agreed(&[a, b]), None);
    let same = mock.build(os::SERVICE, "a", None).unwrap();
    assert_eq!(os::agreed(&[mock.build(os::SERVICE, "a", None).unwrap(), same]).as_deref(), Some("one"));
    assert_eq!(os::agreed(&[]), None);
}
