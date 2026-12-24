// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Account Settings › other servers that receive the mail (#2198): shown for an account that takes
//! them, saved through `account.setTrustedServers`, and a name that isn't one keeps the page open.

use mailcraft_engine::Session;

use super::*;
use crate::{MailApp, Services};

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;

/// A window with an IMAP account and a Microsoft account; their ids.
fn app() -> (MailApp, Id, Id) {
    let mut a = MailApp::new(Session::at(mailcraft_model::Mailbox::default(), NOW, 0), Services::default());
    a.autosave = false;
    a.session.driver.set_auto_sync(false);
    let add = |a: &mut MailApp, params: Value| a.session.run("account.add", &params).unwrap()["id"].as_u64().unwrap();
    let imap =
        add(&mut a, json!({"email": "ada@mail.example", "incoming": {"host": "imap.mail.example"}, "outgoing": {"host": "smtp.mail.example"}}));
    let graph = add(&mut a, json!({"email": "ada@contoso.example", "kind": "microsoft"}));
    (a, imap, graph)
}

fn kept(a: &MailApp, id: Id) -> Vec<String> {
    a.session.mailbox.account(id).unwrap().trusted_servers.clone()
}

#[test]
fn the_names_are_shown_and_saved() {
    let (mut a, imap, graph) = app();
    assert!(AccountSetup::open(&a, &json!({"id": graph})).unwrap().trusted_servers.is_none());
    let mut w = AccountSetup::open(&a, &json!({"id": imap})).unwrap();
    assert_eq!(w.trusted_servers.as_ref().unwrap().command(imap), None);
    w.trusted_servers.as_mut().unwrap().text = "Filter.Gateway.Example, relay.gateway.example".into();
    assert!(w.act(&mut a, Action::Go));
    assert_eq!(kept(&a, imap), ["filter.gateway.example", "relay.gateway.example"]);
    let w = AccountSetup::open(&a, &json!({"id": imap})).unwrap();
    assert_eq!(w.trusted_servers.as_ref().unwrap().text, "filter.gateway.example, relay.gateway.example");
}

#[test]
fn a_name_that_isnt_one_keeps_the_page_open_and_saves_nothing() {
    let (mut a, imap, _) = app();
    let mut w = AccountSetup::open(&a, &json!({"id": imap})).unwrap();
    w.name = "Renamed".into();
    w.trusted_servers.as_mut().unwrap().text = "not_a_server".into();
    assert!(!w.act(&mut a, Action::Go));
    assert!(w.error.contains("not_a_server"), "{}", w.error);
    assert!(kept(&a, imap).is_empty());
    assert_ne!(a.session.mailbox.account(imap).unwrap().display_name, "Renamed");
}
