// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A message the server wouldn't give whole because it is too large: the reading pane says so,
//! and how large a message is downloaded, rather than promising it with the next Send/Receive,
//! which would only be refused again. One refused for another reason still waits for the next
//! Send/Receive.

use std::sync::mpsc;

use mailcraft_engine::Session;
use mailcraft_model::sync::{GraphFetchResult, ServerMessage};
use mailcraft_model::{FolderKind, Id, Mailbox, Message};
use serde_json::json;

use super::*;
use crate::Services;

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;

const TOO_LARGE: &str = "Only the beginning of this message is here: the whole message is larger than 150 MB, the most MailCraft downloads.";
const NEXT_TIME: &str = "Only the beginning of this message is here. The rest downloads with the next Send/Receive.";

/// A window with an Exchange server account whose server answers every message it is asked for
/// as refused, and as too large when `too_large`; the account and its one message whose headers
/// alone are here.
fn window(too_large: bool) -> (MailApp, Id) {
    let mut app = MailApp::new(Session::at(Mailbox::with_local_account("", ""), NOW, 0), Services::default());
    app.autosave = false;
    app.session.driver.set_auto_sync(false);
    let added = app.execute(
        "account.add",
        json!({"email": "ada@example.org", "kind": "exchange", "ews": {"url": "https://exchange.example.org/EWS/Exchange.asmx"}}),
    );
    let ada = added.unwrap()["id"].as_u64().unwrap();
    app.services.ews_fetch = Some(Box::new(move |job: EwsFetchJob| {
        let (tx, rx) = mpsc::channel();
        let ids = job.request.ids.clone();
        let result = GraphFetchResult {
            account: job.request.account,
            email: job.request.email.clone(),
            too_large: if too_large { ids.clone() } else { Vec::new() },
            failed: ids,
            ..Default::default()
        };
        tx.send(result).unwrap();
        rx
    }));
    app.passwords.insert(ada, "invented-password".into());
    let inbox = app.session.mailbox.folder_of_kind(ada, FolderKind::Inbox).unwrap();
    let server = ServerMessage { id: "M0".into(), folder: "F1".into(), ..Default::default() };
    let m = Message {
        account: ada,
        folder: inbox,
        subject: "Holiday photos".into(),
        received: NOW,
        unfetched: true,
        server: Some(server),
        ..Default::default()
    };
    let id = app.session.mailbox.add_message(m).unwrap();
    (app, id)
}

fn said(app: &MailApp, id: Id) -> String {
    crate::reading::unfetched_said(app, app.session.mailbox.message(id).unwrap())
}

#[test]
fn a_message_too_large_to_download_says_so_in_the_reading_pane() {
    let (mut app, id) = window(true);
    assert_eq!(said(&app, id), NEXT_TIME, "nothing is known of it yet");
    app.session.sel.messages = vec![id];
    app.drive_fetch();
    app.drive_fetch();
    assert!(!app.fetching.fetching(id));
    assert!(app.session.mailbox.message(id).unwrap().unfetched);
    assert_eq!(said(&app, id), TOO_LARGE);
    // Opened again: asked again (the server may take more now), and said again.
    app.drive_fetch();
    app.drive_fetch();
    assert_eq!(said(&app, id), TOO_LARGE);
}

#[test]
fn a_microsoft_accounts_message_too_large_to_download_names_its_own_limit() {
    let mut app = MailApp::new(Session::at(Mailbox::with_local_account("", ""), NOW, 0), Services::default());
    app.autosave = false;
    let ms = app.execute("account.add", json!({"email": "ada@example.org", "kind": "microsoft"})).unwrap()["id"].as_u64().unwrap();
    let listing = json!({"result": {"account": ms, "listing": {"folders": [{"id": "in", "name": "Inbox", "kind": "inbox"}], "complete": true}}});
    app.session.run("sync.applyGraph", &listing).unwrap();
    let inbox = app.session.mailbox.folder_of_kind(ms, FolderKind::Inbox).unwrap();
    let server = ServerMessage { id: "R1".into(), folder: "in".into(), ..Default::default() };
    let m = Message {
        account: ms,
        folder: inbox,
        subject: "Holiday film".into(),
        received: NOW,
        unfetched: true,
        server: Some(server),
        ..Default::default()
    };
    let id = app.session.mailbox.add_message(m).unwrap();
    let refused = json!({"result": {"account": ms, "failed": ["R1"], "tooLarge": ["R1"]}});
    app.session.run("sync.applyGraphFetch", &refused).unwrap();
    assert_eq!(said(&app, id), "Only the beginning of this message is here: the whole message is larger than 160 MB, the most MailCraft downloads.");
}

#[test]
fn a_message_refused_for_another_reason_still_waits_for_the_next_send_receive() {
    let (mut app, id) = window(false);
    app.session.sel.messages = vec![id];
    app.drive_fetch();
    app.drive_fetch();
    assert!(!app.fetching.fetching(id));
    assert_eq!(said(&app, id), NEXT_TIME);
}
