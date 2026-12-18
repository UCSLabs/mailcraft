// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Your organisation (File > Options > Mail): an Exchange server account's server is asked once,
//! by itself, what else its mailbox takes mail at, and again when the owner asks; what it says
//! is kept on the account and counts for the External tag. The host is a stand-in that answers as
//! told.
//!
//! The people, domains and addresses are invented.

use std::sync::{Arc, Mutex};

use mailcraft_engine::Session;
use mailcraft_model::sync::{EwsAddressList, EwsResolveResult};
use mailcraft_model::{Id, Mailbox};
use serde_json::json;

use crate::{MailApp, Services};

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;

/// A window with one Exchange server account whose password was typed, and a host that counts
/// the downloads of the whole address list and answers each with `own` as the account's own
/// entry's other addresses (`None`: the list has no entry of the account's).
fn window(own: Option<Vec<&'static str>>) -> (MailApp, Id, Arc<Mutex<usize>>) {
    let mut app = MailApp::new(Session::at(Mailbox::with_local_account("", ""), NOW, 0), Services::default());
    app.autosave = false;
    let added = app
        .execute(
            "account.add",
            json!({"email": "avery@lumen.example", "kind": "exchange", "ews": {"url": "https://exchange.lumen.example/EWS/Exchange.asmx"}}),
        )
        .unwrap();
    let account = added["id"].as_u64().unwrap();
    app.passwords.insert(account, "an invented password".into());
    let downloads = Arc::new(Mutex::new(0usize));
    let count = downloads.clone();
    app.services.ews_resolve = Some(Box::new(move |job| {
        let (tx, rx) = std::sync::mpsc::channel();
        if job.request.address_list {
            *count.lock().unwrap() += 1;
            let own_addresses = own.as_ref().map(|l| l.iter().map(|a| a.to_string()).collect::<Vec<_>>());
            let list = EwsAddressList { name: "Address list".into(), sequence: 3, own_addresses: own_addresses.clone(), ..Default::default() };
            tx.send(EwsResolveResult { account: job.request.account, address_list: Some(list), own_addresses, ..Default::default() }).unwrap();
        }
        rx
    }));
    (app, account, downloads)
}

fn poll(app: &mut MailApp) {
    let ctx = egui::Context::default();
    app.poll_address_book(&ctx);
    app.poll_address_book(&ctx);
}

fn tagged_external(app: &mut MailApp, account: Id, from: &str) -> bool {
    let folder = app.session.mailbox.folder_of_kind(account, mailcraft_model::FolderKind::Inbox).unwrap();
    let m = mailcraft_model::Message { account, folder, from: mailcraft_model::Address::new("Jordan Lee", from), uid: 3, ..Default::default() };
    app.session.sender_warnings(&m, false).iter().any(|w| w.kind() == "external")
}

#[test]
fn the_server_is_asked_once_by_itself_and_what_it_says_is_kept() {
    let (mut app, account, downloads) = window(Some(vec!["Avery@Corvid.example", "aq@brightfield.example"]));
    assert!(tagged_external(&mut app, account, "jordan@corvid.example"));
    // Not in People: the list is downloaded for the organisation alone.
    poll(&mut app);
    assert_eq!(*downloads.lock().unwrap(), 1);
    let kept = app.session.mailbox.account(account).and_then(|a| a.server_addresses.clone());
    assert_eq!(kept, Some(vec!["avery@corvid.example".to_string(), "aq@brightfield.example".to_string()]));
    assert!(!tagged_external(&mut app, account, "jordan@corvid.example"));
    // Said once: not asked again by itself, and nothing for Undo to take back.
    poll(&mut app);
    poll(&mut app);
    assert_eq!(*downloads.lock().unwrap(), 1);
    assert!(app.session.mailbox.account(account).is_some_and(|a| a.server_addresses.is_some()));
}

#[test]
fn an_account_with_no_entry_of_its_own_is_asked_again_only_a_while_later() {
    let (mut app, account, downloads) = window(None);
    poll(&mut app);
    poll(&mut app);
    assert_eq!(*downloads.lock().unwrap(), 1);
    assert_eq!(app.session.mailbox.account(account).and_then(|a| a.server_addresses.clone()), None);
}

#[test]
fn read_from_server_asks_again_at_once() {
    let (mut app, account, downloads) = window(Some(vec!["avery@corvid.example"]));
    poll(&mut app);
    assert_eq!(*downloads.lock().unwrap(), 1);
    assert_eq!(app.run("ui.readOrganisation", json!({})).unwrap(), json!({"accounts": [account]}));
    poll(&mut app);
    assert_eq!(*downloads.lock().unwrap(), 2);
    poll(&mut app);
    assert_eq!(*downloads.lock().unwrap(), 2, "once a press");
    assert!(app.run("ui.readOrganisation", json!({"account": 999})).is_err());
}

#[test]
fn nothing_is_asked_while_working_offline() {
    let (mut app, _, downloads) = window(Some(vec!["avery@corvid.example"]));
    app.execute("sync.offline", json!({"value": true})).unwrap();
    poll(&mut app);
    app.run("ui.readOrganisation", json!({})).unwrap();
    poll(&mut app);
    assert_eq!(*downloads.lock().unwrap(), 0);
}

#[test]
fn the_row_shows_the_domains_from_the_owners_addresses_and_those_added() {
    let (mut app, account, _) = window(Some(vec!["avery@corvid.example"]));
    poll(&mut app);
    app.run("mail.setOrganisationDomains", json!({"domains": ["harbor.example"]})).unwrap();
    let (from_addresses, added) = super::domains(&mut app);
    let fixed: Vec<(&str, Vec<&str>)> = from_addresses.iter().map(|(d, a)| (d.as_str(), a.iter().map(String::as_str).collect())).collect();
    assert_eq!(fixed, [("corvid.example", vec!["avery@corvid.example"]), ("lumen.example", vec!["avery@lumen.example"])]);
    assert_eq!(added, ["harbor.example"]);
    assert!(app.session.mailbox.account(account).is_some());
}
