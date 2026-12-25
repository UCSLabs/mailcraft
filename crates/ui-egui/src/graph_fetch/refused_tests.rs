// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A password that an Exchange or JMAP server turns down while a message is downloaded is let go of,
//! as after a Send/Receive: the messages read after it, by an agent or the owner, don't try it again
//! (a domain account is locked by a few of those).

use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use mailcraft_engine::Session;
use mailcraft_model::sync::{GraphFetchResult, ServerMessage};
use mailcraft_model::{Body, FolderKind, Mailbox, Message};

use super::*;
use crate::Services;
use crate::control::{ControlRequest, Outcome};

/// The secret each job went with, and where its answer goes.
type Jobs = Arc<Mutex<Vec<(String, mpsc::Sender<GraphFetchResult>)>>>;

const NOW: i64 = 1_791_993_600;

/// A window with an account of `kind` ("exchange" or "jmap") signed in with "old-password", whose Inbox
/// holds three old messages of which only the previews are here, and a host that keeps every job.
fn window(kind: &str) -> (MailApp, Id, Vec<Id>, Jobs) {
    let mut app = MailApp::new(Session::at(Mailbox::default(), NOW, 0), Services::default());
    app.autosave = false;
    app.session.driver.set_auto_sync(false);
    let server = if kind == "exchange" {
        json!({"email": "ada@example.org", "kind": kind, "ews": {"url": "https://exchange.example.org/EWS/Exchange.asmx"}})
    } else {
        json!({"email": "ada@example.org", "kind": kind, "jmap": {"session": "https://jmap.example.org/jmap/session"}})
    };
    let account = app.execute("account.add", server).unwrap()["id"].as_u64().unwrap();
    app.passwords.insert(account, "old-password".into());
    app.session.sync_progress.full_paused = true;
    let inbox = app.session.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    let ids = (0..3)
        .map(|n| {
            let old = Message {
                account,
                folder: inbox,
                subject: "Old".into(),
                received: NOW - 400 * 86_400,
                unfetched: true,
                body: Body { text: "A preview".into(), html: None },
                server: Some(ServerMessage { id: format!("M{n}"), folder: "F1".into(), ..Default::default() }),
                ..Default::default()
            };
            app.session.mailbox.add_message(old).unwrap()
        })
        .collect();
    let jobs: Jobs = Default::default();
    let (ews, jmap) = (jobs.clone(), jobs.clone());
    app.services.ews_fetch = Some(Box::new(move |job: EwsFetchJob| keep(&ews, job.secret.to_string())));
    app.services.jmap_fetch = Some(Box::new(move |job: JmapFetchJob| keep(&jmap, job.secret.to_string())));
    (app, account, ids, jobs)
}

fn keep(jobs: &Jobs, secret: String) -> mpsc::Receiver<GraphFetchResult> {
    let (tx, rx) = mpsc::channel();
    jobs.lock().unwrap().push((secret, tx));
    rx
}

/// An agent reads message `id`: whether it waits for its download.
fn read(app: &mut MailApp, id: Id) -> bool {
    let (request, _) = ControlRequest::new("engine.execute", json!({"command": "mail.get", "params": {"id": id}}));
    matches!(crate::agent_gate::screen(app, &request.from_agent(Vec::new()), &[]).unwrap(), Outcome::Pending)
}

/// The oldest job is answered: its server turned the sign-in down.
fn refuse(jobs: &Jobs, account: Id) {
    let (_, tx) = jobs.lock().unwrap().remove(0);
    let errors = vec!["turned down".to_string()];
    let _ = tx.send(GraphFetchResult { account, email: "ada@example.org".into(), auth_refused: true, errors, ..Default::default() });
}

#[test]
fn a_password_refused_to_an_agents_read_is_not_tried_for_the_next_message() {
    for kind in ["exchange", "jmap"] {
        let (mut app, account, ids, jobs) = window(kind);
        assert!(read(&mut app, ids[0]), "{kind}");
        refuse(&jobs, account);
        app.poll_agent_reads();
        assert!(!read(&mut app, ids[1]) && !read(&mut app, ids[2]), "{kind}: nothing more is asked of the server");
        assert!(jobs.lock().unwrap().is_empty(), "{kind}");
        assert!(!app.passwords.contains_key(&account) && app.jmap_refused.contains(&account), "{kind}");
    }
}

#[test]
fn a_password_refused_to_an_opened_message_is_not_tried_for_the_next_one() {
    for kind in ["exchange", "jmap"] {
        let (mut app, account, ids, jobs) = window(kind);
        app.session.view.folder = app.session.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
        app.session.sel.messages = vec![ids[0]];
        app.drive_fetch();
        assert_eq!(jobs.lock().unwrap().len(), 1, "{kind}");
        refuse(&jobs, account);
        app.drive_fetch();
        app.session.sel.messages = vec![ids[1]];
        app.drive_fetch();
        assert!(jobs.lock().unwrap().is_empty(), "{kind}: nothing more is asked of the server");
        assert!(app.jmap_refused.contains(&account), "{kind}: the pane says to sign in again");
    }
}

/// Two were under way when the owner gave the new password: the second refusal is of the old one.
#[test]
fn a_late_refusal_of_the_old_password_leaves_the_new_one() {
    for kind in ["exchange", "jmap"] {
        let (mut app, account, ids, jobs) = window(kind);
        assert!(read(&mut app, ids[0]) && read(&mut app, ids[1]), "{kind}");
        refuse(&jobs, account);
        app.poll_agent_reads();
        app.adopt_password(account, "new-password".into());
        refuse(&jobs, account);
        app.poll_agent_reads();
        assert!(read(&mut app, ids[2]), "{kind}");
        assert_eq!(jobs.lock().unwrap()[0].0, "new-password", "{kind}");
    }
}

/// A host that holds the credential itself renews it for its next Send/Receive: a download it is turned
/// down for doesn't end those.
#[test]
fn a_credential_the_host_holds_is_left_to_the_host() {
    let (mut app, account, ids, jobs) = window("jmap");
    app.services.jmap_host_credentials = Some(Box::new(|_| true));
    assert!(read(&mut app, ids[0]));
    refuse(&jobs, account);
    app.poll_agent_reads();
    assert!(!app.jmap_refused.contains(&account));
}
