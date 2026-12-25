// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! An IMAP account's message that its mail to keep offline left as its headers and preview
//! (#653) is fetched whole by its UID when it is opened, and before a reply, with the password
//! its Send/Receive goes with; without one nothing is asked of the server.

use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use mailcraft_engine::Session;
use mailcraft_model::sync::{GraphFetchResult, GraphFetched, ImapFetchKey};
use mailcraft_model::{Body, FolderKind, Message};

use super::*;
use crate::Services;

type Jobs = Arc<Mutex<Vec<(ImapFetchJob, mpsc::Sender<GraphFetchResult>)>>>;

const NOW: i64 = 1_791_993_600;

/// A window with an IMAP account keeping a month, whose Inbox holds a message of a year ago of
/// which only the headers and a preview are here, and a host that keeps every job for the test
/// to answer. The password is known when `password` is.
fn window(password: bool) -> (MailApp, Id, Jobs) {
    let mut app = MailApp::new(Session::at(mailcraft_model::Mailbox::default(), NOW, 0), Services::default());
    app.autosave = false;
    app.session.driver.set_auto_sync(false);
    let account =
        app.execute("account.add", json!({"email": "ada@mail.example", "incoming": {"host": "imap.mail.example"}})).unwrap()["id"].as_u64().unwrap();
    app.execute("account.edit", json!({"id": account, "keepOffline": "1m"})).unwrap();
    let inbox = app.session.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    let f = app.session.mailbox.folder_mut(inbox).unwrap();
    (f.remote, f.uid_validity) = ("INBOX".into(), 7);
    let message = Message {
        account,
        folder: inbox,
        uid: 42,
        subject: "A year ago".into(),
        received: NOW - 365 * 86_400,
        unfetched: true,
        body: Body { text: "A preview".into(), html: None },
        ..Default::default()
    };
    let waiting = app.session.mailbox.add_message(message).unwrap();
    if password {
        app.passwords.insert(account, "hunter2".into());
    }
    app.session.view.folder = inbox;
    app.session.sync_progress.full_paused = true;
    let jobs: Jobs = Default::default();
    let kept = jobs.clone();
    app.services.imap_fetch = Some(Box::new(move |job: ImapFetchJob| {
        let (tx, rx) = mpsc::channel();
        kept.lock().unwrap().push((job, tx));
        rx
    }));
    (app, waiting, jobs)
}

fn key() -> String {
    ImapFetchKey { remote: "INBOX".into(), uid_validity: 7, uid: 42 }.write()
}

/// Every message asked for comes whole.
fn answer(jobs: &Jobs) {
    for (job, tx) in std::mem::take(&mut *jobs.lock().unwrap()) {
        let mut result = GraphFetchResult { account: job.request.account.id, email: job.request.account.email.clone(), ..Default::default() };
        for id in &job.request.ids {
            let mime = b"From: Bob <bob@example.org>\r\nSubject: A year ago\r\n\r\nAll of it, from the server.\r\n".to_vec();
            result.fetched.push(GraphFetched { id: id.clone(), mime });
        }
        tx.send(result).unwrap();
    }
}

#[test]
fn opening_a_preview_only_imap_message_fetches_it_by_its_uid() {
    let (mut app, waiting, jobs) = window(true);
    app.session.sel.messages = vec![waiting];
    app.drive_fetch();
    {
        let asked = jobs.lock().unwrap();
        assert_eq!(asked.len(), 1);
        let (job, _) = &asked[0];
        assert_eq!(job.request.ids, vec![key()]);
        assert_eq!(job.secret, "hunter2");
        assert!(!job.request.background);
    }
    assert!(app.fetching.fetching(waiting));
    answer(&jobs);
    app.drive_fetch();
    let m = app.session.mailbox.message(waiting).unwrap();
    assert!(!m.unfetched && m.body.text.contains("All of it"), "{:?}", m.body.text);
    // Older than the window: whole for the rest of the session, not thinned again meanwhile.
    assert_eq!(app.session.run("account.thinOffline", &json!({})).unwrap()["thinned"], 0);
}

#[test]
fn a_reply_waits_for_the_whole_message() {
    let (mut app, waiting, jobs) = window(true);
    let said = app.run("mail.reply", json!({"id": waiting})).unwrap();
    assert_eq!(said["pending"], "download");
    assert_eq!(jobs.lock().unwrap().len(), 1);
    answer(&jobs);
    app.drive_fetch();
    assert!(!app.session.mailbox.message(waiting).unwrap().unfetched);
    let subject = app.session.compose.as_ref().map(|c| c.subject.clone());
    assert!(subject.as_deref().is_some_and(|s| s.contains("A year ago")), "{subject:?}");
}

#[test]
fn without_the_password_nothing_is_asked_of_the_server() {
    let (mut app, waiting, jobs) = window(false);
    app.session.sel.messages = vec![waiting];
    app.drive_fetch();
    assert!(jobs.lock().unwrap().is_empty());
    assert!(app.session.mailbox.message(waiting).unwrap().unfetched);
    assert!(app.session.driver.fetch.offline);
}

/// A password the server turned down is not tried again by every round of the background: as for
/// a JMAP or Exchange server, nothing more is asked until the owner signs in again (#653).
#[test]
fn a_password_the_imap_server_refused_is_not_tried_again_this_session() {
    let (mut app, waiting, jobs) = window(true);
    let account = app.session.mailbox.message(waiting).unwrap().account;
    app.session.sel.messages = vec![waiting];
    app.drive_fetch();
    let refused = {
        let mut asked = jobs.lock().unwrap();
        assert_eq!(asked.len(), 1);
        asked.pop().unwrap()
    };
    let result = GraphFetchResult { account, email: "ada@mail.example".into(), auth_refused: true, ..Default::default() };
    refused.1.send(result).unwrap();
    app.drive_fetch();
    assert!(app.jmap_refused.contains(&account) && !app.passwords.contains_key(&account));
    // And the window says it, as it does for a run turned down (#1556).
    assert!(app.session.mailbox.account(account).unwrap().sign_in_needed);
    // Every round after it, the background and the opened message alike: no way to fetch, the
    // password the window still held or typed again before is no good either.
    assert!(way(&app, account).is_none());
    app.passwords.insert(account, "hunter2".into());
    assert!(way(&app, account).is_none());
    app.drive_fetch();
    assert!(jobs.lock().unwrap().is_empty());
    // The owner signs in again (a Send/Receive's password, or account setup's): it is asked anew.
    app.adopt_password(account, "hunter3".into());
    assert!(matches!(way(&app, account), Some(Way::Imap(secret)) if secret == "hunter3"));
}

/// A download is the sign-in it started with: one turned down by the server the account had before
/// an edit, or with a password another has taken the place of since, forgets and marks nothing,
/// whether the owner opened the message or the background fetched it (#1556).
#[test]
fn a_download_turned_down_for_another_server_or_password_forgets_and_marks_nothing() {
    for (background, changed) in [false, true].into_iter().flat_map(|b| ["server", "address", "password"].map(|c| (b, c))) {
        let label = format!("background: {background}, changed: {changed}");
        let (mut app, waiting, jobs) = window(true);
        let account = app.session.mailbox.message(waiting).unwrap().account;
        if background {
            app.execute("account.edit", json!({"id": account, "keepOffline": "all"})).unwrap();
            app.resume_fetch();
        } else {
            app.session.sel.messages = vec![waiting];
        }
        app.drive_fetch();
        let (job, tx) = jobs.lock().unwrap().pop().unwrap();
        assert_eq!(job.request.background, background, "{label}");
        // (An edit lets go of the password: the same one is typed for the new sign-in.)
        let edit = match changed {
            "server" => json!({"id": account, "incoming": {"host": "imap.mail.example", "port": 1993}}),
            "address" => json!({"id": account, "email": "ada.new@mail.example"}),
            _ => json!({"id": account}),
        };
        app.execute("account.edit", edit).unwrap();
        let now = if changed == "password" { "hunter3" } else { "hunter2" };
        app.passwords.insert(account, now.into());
        tx.send(GraphFetchResult { account, email: "ada@mail.example".into(), auth_refused: true, ..Default::default() }).unwrap();
        app.drive_fetch();
        assert!(!app.session.mailbox.account(account).unwrap().sign_in_needed, "{label}");
        assert!(!app.jmap_refused.contains(&account) && app.passwords.get(&account).is_some_and(|p| p == now), "{label}");
    }
}

/// A server that cannot be reached, or fails some other way, is no refusal: it is asked again.
#[test]
fn an_imap_server_that_failed_for_another_reason_is_asked_again() {
    let (mut app, waiting, jobs) = window(true);
    let account = app.session.mailbox.message(waiting).unwrap().account;
    app.session.sel.messages = vec![waiting];
    app.drive_fetch();
    let (_, tx) = jobs.lock().unwrap().pop().unwrap();
    tx.send(GraphFetchResult { account, offline: true, errors: vec!["no route".into()], ..Default::default() }).unwrap();
    app.drive_fetch();
    assert!(!app.jmap_refused.contains(&account) && app.passwords.contains_key(&account));
}

#[test]
fn a_reply_the_control_channel_s_input_asked_for_opens_as_its_own_once_the_message_comes() {
    // #2767: Reply from an agent's key waits for the download and runs in a later frame.
    let (mut app, waiting, jobs) = window(true);
    app.ui.replies_in_window = true;
    app.driven = true;
    let said = app.run("mail.reply", json!({"id": waiting})).unwrap();
    assert_eq!(said["pending"], "download");
    app.driven = false;
    answer(&jobs);
    app.drive_fetch();
    let compose = app.session.compose.as_ref().map(|c| c.id).expect("the reply is being written");
    let window = app.windows.of_compose(compose).expect("in a window of its own");
    assert!(app.windows.is_agents(window), "the window is the control channel's, as the key that asked for it");
    assert!(!app.driven, "and the window is no longer driven afterwards");
}
