// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What a server said of how much it takes: kept for the place it was said of, and for no other.

use crate::send_limit::{GRAPH_MESSAGE_LIMIT, LEAST_LIMIT, MOST_LIMIT, SendLimit, SendLimits};
use crate::{Account, AccountKind, JmapServer, Mailbox, OAuth, OAuthProvider, Security, Server};

const MB: u64 = 1024 * 1024;

fn imap() -> Account {
    Account {
        id: 1,
        email: "ada@example.org".into(),
        kind: AccountKind::Imap,
        outgoing: Some(Server { host: "SMTP.example.org".into(), port: 587, security: Security::StartTls }),
        ..Default::default()
    }
}

fn said(account: &Account, message: u64) -> SendLimit {
    SendLimit::said(account, Some(message), None, 100).unwrap()
}

fn mailbox(account: Account) -> Mailbox {
    let mut mailbox = Mailbox::default();
    mailbox.accounts = vec![account];
    mailbox
}

#[test]
fn a_limit_is_the_servers_it_was_said_by_alone() {
    let mut a = imap();
    assert!(a.learn_send_limit(said(&imap(), 10 * MB)));
    assert_eq!(mailbox(a.clone()).send_limits(1), SendLimits { message: Some(10 * MB), attachments: None });
    // The host's letter case is no other server.
    a.outgoing.as_mut().unwrap().host = "smtp.example.org".into();
    assert!(a.send_limit_here().is_some());

    let host = |a: &mut Account| a.outgoing.as_mut().unwrap().host = "smtp.example.net".into();
    let port = |a: &mut Account| a.outgoing.as_mut().unwrap().port = 465;
    let user = |a: &mut Account| a.username = "ada.l".into();
    let own = |a: &mut Account| (a.outgoing_own_sign_in, a.outgoing_username) = (true, "relay".into());
    let none = |a: &mut Account| a.outgoing = None;
    let local = |a: &mut Account| a.kind = AccountKind::Local;
    let changes: [&dyn Fn(&mut Account); 6] = [&host, &port, &user, &own, &none, &local];
    for change in changes {
        let mut b = a.clone();
        change(&mut b);
        assert_eq!(mailbox(b.clone()).send_limits(1), SendLimits::default(), "{b:?}");
        assert!(!b.learn_send_limit(said(&a, 5 * MB)), "an answer that came late, of the server before");
        b.clamp_send_limit();
        assert_eq!(b.send_limit, None);
    }
}

#[test]
fn the_same_word_again_is_no_news_and_another_is() {
    let mut a = imap();
    assert!(a.learn_send_limit(said(&a, 10 * MB)));
    let again = SendLimit { said_at: 900, ..said(&a, 10 * MB) };
    assert!(!a.learn_send_limit(again));
    assert_eq!(a.send_limit.as_ref().unwrap().said_at, 100);
    // One that names none any more takes the limit away.
    assert!(a.learn_send_limit(SendLimit::said(&a, None, None, 900).unwrap()));
    assert_eq!(mailbox(a).send_limits(1), SendLimits::default());
}

/// What a run brings back is held to the same bounds as what a server says and a file holds.
#[test]
fn what_a_run_says_is_kept_within_bounds() {
    let mut a = imap();
    let run = |message, attachments| SendLimit { message: Some(message), attachments: Some(attachments), ..said(&imap(), MB) };
    assert!(a.learn_send_limit(run(1, u64::MAX)));
    assert_eq!(mailbox(a.clone()).send_limits(1), SendLimits { message: None, attachments: Some(MOST_LIMIT) });
    assert!(!a.learn_send_limit(run(2, u64::MAX)), "the same, within bounds");
    // An account with a place too long to be kept has none.
    a.username = "a".repeat(3000);
    assert_eq!(SendLimit::said(&a, Some(10 * MB), None, 100), None);
    assert!(!a.learn_send_limit(SendLimit { user: a.username.clone(), ..said(&imap(), 10 * MB) }));
}

#[test]
fn a_value_no_server_can_mean_is_none() {
    let a = imap();
    for (value, kept) in [(0, None), (1, None), (LEAST_LIMIT - 1, None), (LEAST_LIMIT, Some(LEAST_LIMIT)), (u64::MAX, Some(MOST_LIMIT))] {
        assert_eq!(said(&a, value).message, kept, "{value}");
    }
    // (What its files may come to can be less than the least message.)
    for (value, kept) in [(0, None), (32 * 1024, Some(32 * 1024)), (u64::MAX, Some(MOST_LIMIT))] {
        assert_eq!(SendLimit::said(&a, None, Some(value), 100).unwrap().attachments, kept, "{value}");
    }
    // Nor is one a file says.
    let mut b = a.clone();
    b.send_limit = Some(SendLimit { message: Some(3), attachments: Some(u64::MAX), ..said(&a, MB) });
    b.clamp_send_limit();
    assert_eq!(mailbox(b).send_limits(1), SendLimits { message: None, attachments: Some(MOST_LIMIT) });
}

#[test]
fn each_kind_of_account_sends_to_a_place_of_its_own() {
    let jmap = Account {
        id: 1,
        email: "ada@example.org".into(),
        kind: AccountKind::Jmap,
        jmap: Some(JmapServer { session: "https://jmap.example.org/session".into(), ..Default::default() }),
        ..Default::default()
    };
    assert_eq!(jmap.sending_place(), Some(("https://jmap.example.org/session".into(), "ada@example.org".into())));
    let microsoft = |email: &str, tenant: &str| Account {
        id: 1,
        email: email.into(),
        kind: AccountKind::Microsoft,
        oauth: Some(OAuth { provider: OAuthProvider::Microsoft, tenant: tenant.into(), ..Default::default() }),
        ..Default::default()
    };
    let personal = microsoft("ada@outlook.com", "9188040d-6c67-4c5b-b112-36a304b66dad");
    assert_eq!(personal.sending_place().unwrap().0, "smtp-mail.outlook.com:587");
    assert_eq!(mailbox(personal).send_limits(1), SendLimits::default(), "nothing until its server says");
    let work = microsoft("ada@example.org", "0f5a3c1e-1111-4222-8333-444455556666");
    assert_eq!(work.sending_place(), None);
    assert_eq!(mailbox(work).send_limits(1).message, Some(GRAPH_MESSAGE_LIMIT));
    for kind in [AccountKind::Local, AccountKind::Exchange, AccountKind::Zimbra, AccountKind::Unknown] {
        let a = Account { kind, ..imap() };
        assert_eq!((a.sending_place(), mailbox(a).send_limits(1)), (None, SendLimits::default()), "{kind:?}");
    }
    assert_eq!(mailbox(imap()).send_limits(77), SendLimits::default());
}

#[test]
fn a_file_without_one_opens_and_one_that_makes_no_sense_is_left_out() {
    let old: Account = serde_json::from_str(r#"{"email": "ada@example.org"}"#).unwrap();
    assert_eq!(old.send_limit, None);
    assert!(!serde_json::to_string(&old).unwrap().contains("sendLimit"));
    let odd: Account = serde_json::from_str(r#"{"email": "ada@example.org", "sendLimit": "lots"}"#).unwrap();
    assert_eq!((odd.email.as_str(), odd.send_limit), ("ada@example.org", None));
    let mut a = imap();
    a.learn_send_limit(said(&imap(), 10 * MB));
    assert_eq!(serde_json::from_str::<Account>(&serde_json::to_string(&a).unwrap()).unwrap(), a);
}

#[test]
fn a_size_and_the_limit_it_is_over_never_read_the_same() {
    let apart = |size, limit| crate::size_labels_apart(mailcraft_i18n::Lang::English, size, limit);
    let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(apart(62 * MB, 50 * MB), pair("62.0 MB", "50.0 MB"));
    assert_eq!(apart(50 * MB + 9 * 1024, 50 * MB), pair("51209 KB", "51200 KB"));
    assert_eq!(apart(50 * MB + 1, 50 * MB), pair("51201 KB", "51200 KB"));
    assert_eq!(apart(50 * MB, 50 * MB - 1), pair("52428800 bytes", "52428799 bytes"));
    assert_eq!(apart(100 * 1024, 64 * 1024), pair("100 KB", "64 KB"));
}
