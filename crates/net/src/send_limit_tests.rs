// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What the outgoing server says of how large a message it takes (`SIZE`, RFC 1870) is brought
//! back by what talks to it anyway: a send, and the check of an account being set up.

use mailcraft_model::send_limit::SendLimit;

use super::*;
use crate::check_account;

const SAID: u64 = 10_485_760;

fn saying(size: &str) -> FakeSmtp {
    Fake::smtp(SmtpWorld { size: size.into(), ..smtp_world() })
}

/// What a run that sends one message brings back.
fn from_a_send(account: Account) -> Option<SendLimit> {
    let result = sync(&SyncRequest { outbox: vec![hello()], ..request(account, local_folders()) });
    assert_eq!(result.sent, [9], "{:?}", result.errors);
    result.send_limit
}

fn from_the_check(account: &Account) -> Option<SendLimit> {
    check_account(account, PASSWORD, None, &std::sync::atomic::AtomicBool::new(false)).unwrap()
}

#[test]
fn a_send_and_the_account_check_bring_back_what_the_server_takes() {
    for (size, limit) in [("", Some(SAID)), ("SIZE 52428800", Some(52_428_800)), ("size=26214400", Some(26_214_400))] {
        let smtp = saying(size);
        let mut account = account(None, Some(&smtp));
        for said in [from_a_send(account.clone()), from_the_check(&account)] {
            let said = said.unwrap();
            assert_eq!((said.message, said.attachments), (limit, None), "{size}");
            assert_eq!((said.server.as_str(), said.user.as_str()), (format!("127.0.0.1:{}", smtp.port).as_str(), account.login()));
            assert!(said.said_at > 0);
            assert!(account.learn_send_limit(said), "it is this account's");
            account.send_limit = None;
        }
    }
}

/// A server that names no limit (nothing, `SIZE` alone, `SIZE 0`), or one nothing can mean, was
/// asked and has none: an earlier limit goes.
#[test]
fn a_server_that_names_none_has_none() {
    for size in ["NOOP", "SIZE", "SIZE 0", "SIZE lots", "SIZE -5", "SIZE 12", "SIZE 99999999999999999999999999"] {
        let smtp = saying(size);
        let mut account = account(None, Some(&smtp));
        account.learn_send_limit(SendLimit::said(&account, Some(SAID), None, 5).unwrap());
        let said = from_a_send(account.clone()).unwrap();
        assert_eq!((said.message, said.attachments), (None, None), "{size}");
        assert!(account.learn_send_limit(said));
        assert_eq!(account.send_limit_here().and_then(|l| l.message), None);
    }
}

/// Nothing to send: the server isn't talked to for this, and nothing is said.
#[test]
fn a_run_with_nothing_to_send_never_asks() {
    let smtp = saying("");
    let result = sync(&request(account(None, Some(&smtp)), local_folders()));
    assert_eq!((result.send_limit, smtp.world().connections), (None, 0));
}
