// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A suggested recipient outside the owner's organisation is said to be (#3182), as the External
//! tag of a message has it.

use mailcraft_model::{Contact, Labeled, Mailbox};
use serde_json::json;

use super::compose::suggest;
use crate::Session;

/// A session of the account `own`, whose contacts are the people of `known`, all called Ada.
fn session(own: &str, known: &[&str]) -> Session {
    let mut s = Session::at(Mailbox::with_local_account("Avery Quinn", own), 1_791_993_600, 0);
    for email in known {
        s.mailbox.add_contact(Contact { display_name: "Ada".into(), emails: vec![Labeled::new("work", *email)], ..Default::default() });
    }
    s
}

/// Who is outside, and who isn't.
fn split(s: &Session) -> (Vec<String>, Vec<String>) {
    let (out, inside): (Vec<_>, Vec<_>) = suggest(s, "a", 20).into_iter().partition(|x| x.external);
    (out.into_iter().map(|x| x.email).collect(), inside.into_iter().map(|x| x.email).collect())
}

#[test]
fn people_outside_the_organisation_are_said_to_be() {
    let known = ["ada@example.org", "ada@sub.example.org", "ada@partner.example", "ada@notexample.org", "ada@gmail.com"];
    let s = session("avery@example.org", &known);
    assert_eq!(
        split(&s),
        (
            vec!["ada@gmail.com".into(), "ada@notexample.org".into(), "ada@partner.example".into()],
            vec!["ada@example.org".into(), "ada@sub.example.org".into(), "avery@example.org".into()]
        )
    );
    let mut s = s;
    let said = s.run("compose.suggest", &json!({"query": "ada@"})).unwrap();
    let flags: Vec<_> = said["suggestions"].as_array().unwrap().iter().map(|x| x["external"].as_bool()).collect();
    assert_eq!(flags, [Some(false), Some(true), Some(true), Some(true), Some(false)], "{said}");
}

#[test]
fn an_owner_without_an_organisation_has_nobody_outside_it() {
    let s = session("avery@gmail.com", &["ada@example.org", "ada@gmail.com"]);
    assert!(split(&s).0.is_empty());
}

#[test]
fn the_owners_own_address_elsewhere_isnt_outside() {
    let mut s = session("avery@example.org", &["ada@gmail.com"]);
    s.run("account.add", &json!({"email": "avery.home@gmail.com", "imap": {"host": "imap.gmail.com"}, "smtp": {"host": "smtp.gmail.com"}})).unwrap();
    assert_eq!(split(&s).0, ["ada@gmail.com"]);
}
