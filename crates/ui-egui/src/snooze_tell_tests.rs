// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A snooze given up (#949) is told to the owner by the run that gave it up: in the problems
//! report and the run's summary, as any other problem of the run is.
use mailcraft_engine::Session;
use mailcraft_model::sync::SyncResult;
use mailcraft_model::{FolderKind, Id, Message};
use serde_json::json;

use crate::{MailApp, MailRun, Services};

const NOW: i64 = 1_800_000_000;

/// An account of an IMAP server with `n` snoozed messages of one subject.
fn snoozed(n: usize) -> (MailApp, Id, Vec<Id>) {
    let mut app = MailApp::new(Session::empty(), Services::default());
    app.autosave = false;
    app.session.driver.set_auto_sync(false);
    let servers = json!({"email": "avery@mail.example", "incoming": {"host": "imap.mail.example"}, "outgoing": {"host": "smtp.mail.example"}});
    let account = app.execute("account.add", servers).unwrap()["id"].as_u64().unwrap();
    app.session.clock.now = Some(NOW);
    let inbox = app.session.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    let message = || Message { account, folder: inbox, subject: "Kickoff".into(), ..Default::default() };
    let ids: Vec<Id> = (0..n).map(|_| app.session.mailbox.add_message(message()).unwrap()).collect();
    app.session.mailbox.snooze_messages(&ids, NOW + 60, "Snoozed").unwrap();
    (app, account, ids)
}

/// The server refused to move `id` back twice already, and now a third time, which the next
/// piece of a run sees.
fn refuse(app: &mut MailApp, account: Id, id: Id) {
    let snoozed = app.session.mailbox.snoozed_folder(account).unwrap();
    for refusal in 1..=3 {
        assert_eq!(app.session.mailbox.return_snoozed(&[id], NOW + 61), vec![id]);
        app.session.mailbox.message_mut(id).unwrap().folder = snoozed;
        if refusal < 3 {
            app.session.mailbox.settle_snoozes();
        }
    }
}

/// How many lines say that a snooze was given up.
fn told(app: &MailApp) -> usize {
    app.sync_problems.iter().flat_map(|(.., lines)| lines).filter(|line| line.to_string().contains("no longer snoozed")).count()
}

#[test]
fn an_imap_run_that_gives_a_snooze_up_tells_the_owner() {
    let (mut app, account, ids) = snoozed(1);
    refuse(&mut app, account, ids[0]);

    let (tx, rx) = std::sync::mpsc::channel();
    tx.send(SyncResult { account, ..Default::default() }).unwrap();
    app.sync_rx = Some(MailRun::Imap { account, opening: app.session.openings(), rx });
    app.poll_sync();

    assert!(app.sync_rx.is_none(), "the run is over");
    assert!(app.session.mailbox.message(ids[0]).unwrap().snooze.is_none());
    // Said once, not twice.
    assert_eq!(told(&app), 1, "{:?}", app.account_problem_lines(account));
}

/// Each line is of another message, whether one run gave them up or two (#3546).
#[test]
fn two_snoozes_of_one_subject_given_up_are_two_lines() {
    let (mut app, account, ids) = snoozed(3);
    let (tx, rx) = std::sync::mpsc::channel();
    app.sync_rx = Some(MailRun::Imap { account, opening: app.session.openings(), rx });
    for (id, partial) in [(ids[0], true), (ids[1], false)] {
        refuse(&mut app, account, id);
        tx.send(SyncResult { account, partial, ..Default::default() }).unwrap();
        app.poll_sync();
        assert_eq!(app.sync_rx.is_some(), partial);
    }
    assert_eq!(told(&app), 2, "{:?}", app.account_problem_lines(account));

    refuse(&mut app, account, ids[2]);
    let (tx, rx) = std::sync::mpsc::channel();
    tx.send(SyncResult { account, ..Default::default() }).unwrap();
    app.sync_rx = Some(MailRun::Imap { account, opening: app.session.openings(), rx });
    app.poll_sync();
    assert_eq!(told(&app), 3, "{:?}", app.account_problem_lines(account));
}
