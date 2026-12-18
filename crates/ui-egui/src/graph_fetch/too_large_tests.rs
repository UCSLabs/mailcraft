// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A message the server wouldn't give whole because it is too large: the reading pane says so,
//! rather than promising it with the next Send/Receive, which would only be refused again. One
//! refused for another reason still waits for the next Send/Receive.

use std::sync::mpsc;

use mailcraft_engine::Session;
use mailcraft_model::sync::{GraphFetchResult, ServerMessage};
use mailcraft_model::{FolderKind, Id, Mailbox, Message};
use serde_json::json;

use super::*;
use crate::Services;

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;

const TOO_LARGE: &str = "Only the beginning of this message is here: the whole message is too large to download.";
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

fn said(app: &MailApp, id: Id) -> &'static str {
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
