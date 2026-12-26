// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! New mail while MailCraft runs hidden in the tray since it was started at sign-in (#1373): the
//! server's word that mail has come (IMAP IDLE) starts the account's Send/Receive, and what it
//! brings gets a desktop alert, frame after frame of the window's own logic, without a click or a
//! key. A window that was never shown has never had the keyboard: winit only says a window is
//! focused once it is, so its input says `focused: false` from the start. The servers and the
//! system's notifications are stand-ins; every address is invented.

use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};

use mailcraft_engine::Session;
use mailcraft_model::sync::{FolderDelta, IdleNote, SignInNo, SyncRequest, SyncResult};
use mailcraft_model::{Address, FolderKind, Id, Message};
use serde_json::json;

use crate::alerts::{AlertHost, AlertTrouble, Click, DesktopAlert};
use crate::{IdleWatch, MailApp, Services};

#[derive(Clone, Default)]
struct Shown(Arc<Mutex<Vec<DesktopAlert>>>);

impl AlertHost for Shown {
    fn show(&self, alert: &DesktopAlert) -> Result<(), String> {
        self.0.lock().unwrap().push(alert.clone());
        Ok(())
    }
    fn trouble(&self) -> Option<AlertTrouble> {
        None
    }
    fn clicked(&self) -> Vec<Click> {
        Vec::new()
    }
}

/// What the stand-in servers were asked, and the ends to answer through.
#[derive(Default)]
struct Servers {
    runs: Vec<(SyncRequest, Sender<SyncResult>)>,
    idle: Vec<Sender<IdleNote>>,
}

fn window() -> (MailApp, Shown, Arc<Mutex<Servers>>, Id, Id) {
    let shown = Shown::default();
    let mut app = MailApp::new(Session::empty(), Services { alert: Some(Box::new(shown.clone())), ..Services::default() });
    app.autosave = false;
    app.background_start = true;
    let account = app
        .execute("account.add", json!({"email": "noor@example.org", "incoming": {"host": "imap.example.org", "port": 993, "security": "tls"}}))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let inbox = app.session.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    app.session.prefs.sync_minutes = 30;
    app.passwords.insert(account, "a-made-up-secret".into());
    let servers: Arc<Mutex<Servers>> = Default::default();
    let asked = servers.clone();
    app.services.sync = Some(Box::new(move |request| {
        let (tx, rx) = mpsc::channel();
        asked.lock().unwrap().runs.push((request, tx));
        rx
    }));
    let listened = servers.clone();
    app.services.idle = Some(Box::new(move |_request| {
        let (tx, notes) = mpsc::channel();
        listened.lock().unwrap().idle.push(tx);
        IdleWatch { stop: Arc::new(AtomicBool::new(false)), notes }
    }));
    (app, shown, servers, account, inbox)
}

/// A frame of the window's logic, with no input but whether the window has the keyboard.
fn frame(app: &mut MailApp, ctx: &egui::Context, focused: bool) {
    let raw = egui::RawInput { focused, ..Default::default() };
    let _ = ctx.run_logic(&raw, |ctx| app.logic(ctx));
}

fn frames(app: &mut MailApp, ctx: &egui::Context, focused: bool) {
    for _ in 0..4 {
        frame(app, ctx, focused);
    }
}

/// The run the window last asked for brings `messages` to the Inbox.
fn answer(servers: &Arc<Mutex<Servers>>, account: Id, inbox: Id, messages: &[(u32, &str, &str)]) {
    let new: Vec<Message> = messages
        .iter()
        .map(|(uid, from, subject)| Message {
            uid: *uid,
            from: Address::new(*from, "sender@sender.example"),
            subject: (*subject).into(),
            ..Default::default()
        })
        .collect();
    let uid_seen = messages.iter().map(|m| m.0).max().unwrap_or(0);
    let delta =
        FolderDelta { id: Some(inbox), remote: "INBOX".into(), kind: FolderKind::Inbox, uid_validity: 7, uid_seen, new, ..Default::default() };
    let servers = servers.lock().unwrap();
    let (_, tx) = servers.runs.last().expect("a Send/Receive was asked for");
    tx.send(SyncResult { account, folders: vec![delta], ..Default::default() }).unwrap();
}

#[test]
fn new_mail_while_hidden_since_sign_in_is_fetched_and_alerted_without_a_click() {
    let (mut app, shown, servers, account, inbox) = window();
    let ctx = egui::Context::default();
    // Started: the first Send/Receive goes by itself, and its first download is not news.
    frames(&mut app, &ctx, false);
    assert_eq!(servers.lock().unwrap().runs.len(), 1, "the start's own Send/Receive");
    answer(&servers, account, inbox, &[(1, "Old Friend", "From before")]);
    frames(&mut app, &ctx, false);
    assert!(shown.0.lock().unwrap().is_empty(), "no alert for a first download");

    // The server says mail has come: the account's run starts by itself, and what it brings is
    // alerted, once, with the sender and subject alone.
    assert_eq!(servers.lock().unwrap().idle.len(), 1, "the Inbox is listened to");
    servers.lock().unwrap().idle[0].send(IdleNote::Arrived).unwrap();
    frames(&mut app, &ctx, false);
    assert_eq!(servers.lock().unwrap().runs.len(), 2, "IDLE started a Send/Receive");
    answer(&servers, account, inbox, &[(2, "Rowan Pike", "Lunch on Friday?")]);
    frames(&mut app, &ctx, false);
    let alerts = shown.0.lock().unwrap().clone();
    assert_eq!(alerts.iter().map(|a| (a.title.as_str(), a.body.as_str())).collect::<Vec<_>>(), [("Rowan Pike", "Lunch on Friday?")]);

    // With the window in front, mail that comes is seen there: no alert.
    servers.lock().unwrap().idle[0].send(IdleNote::Arrived).unwrap();
    frames(&mut app, &ctx, true);
    answer(&servers, account, inbox, &[(3, "Rowan Pike", "Seen in the window")]);
    frames(&mut app, &ctx, true);
    let runs = servers.lock().unwrap().runs.len();
    let alerts = shown.0.lock().unwrap().clone();
    assert_eq!(alerts.len(), 1, "{runs} runs: {alerts:?}");
}

/// The window had the keyboard when it was last drawn, then went to the tray: the passes of logic
/// alone that follow say it hasn't any more, and new mail is alerted (the focus a full pass saw
/// last is not taken for the window's).
#[test]
fn a_window_hidden_after_it_had_the_keyboard_is_not_taken_for_focused() {
    let (mut app, shown, servers, account, inbox) = window();
    let ctx = egui::Context::default();
    frames(&mut app, &ctx, true);
    answer(&servers, account, inbox, &[(1, "Old Friend", "From before")]);
    frames(&mut app, &ctx, true);
    // A full pass with the keyboard, as the last one drawn before the window was hidden.
    ctx.begin_pass(egui::RawInput { focused: true, ..Default::default() });
    app.logic(&ctx);
    ctx.end_pass().textures_delta.clear();
    servers.lock().unwrap().idle[0].send(IdleNote::Arrived).unwrap();
    frames(&mut app, &ctx, false);
    answer(&servers, account, inbox, &[(2, "Rowan Pike", "While hidden")]);
    frames(&mut app, &ctx, false);
    let alerts = shown.0.lock().unwrap().clone();
    assert_eq!(alerts.iter().map(|a| a.body.as_str()).collect::<Vec<_>>(), ["While hidden"]);
}

/// An account whose password isn't at hand is left out of the rounds that start by themselves, and
/// nothing is asked: a window in the tray has its icon say so ([`MailApp::waiting_for_sign_in`]).
#[test]
fn an_account_left_out_for_want_of_its_password_is_counted_until_it_is_given() {
    let (mut app, _, servers, account, _) = window();
    let ctx = egui::Context::default();
    assert_eq!(app.waiting_for_sign_in(), 0);
    let password = app.passwords.remove(&account).unwrap();
    frames(&mut app, &ctx, false);
    assert!(servers.lock().unwrap().runs.is_empty() && app.dialog.is_none(), "left out, and nothing asked");
    assert_eq!(app.waiting_for_sign_in(), 1);

    // Nothing is said while it isn't known, or while nothing would start by itself anyway.
    let (_send, receive) = mpsc::channel();
    app.secret_read = Some((app.session.openings(), receive));
    assert_eq!(app.waiting_for_sign_in(), 0, "the credential store hasn't answered");
    app.secret_read = None;
    app.session.driver.set_auto_sync(false);
    assert_eq!(app.waiting_for_sign_in(), 0);
    app.session.driver.set_auto_sync(true);

    // An account without a server has no sign-in to wait for.
    app.session.mailbox.add_account(mailcraft_model::Account::default());
    assert_eq!(app.waiting_for_sign_in(), 1);
    app.passwords.insert(account, password);
    assert_eq!(app.waiting_for_sign_in(), 0);
}

#[test]
fn a_password_turned_down_while_hidden_is_counted_without_a_question() {
    let (mut app, _, servers, account, _) = window();
    let ctx = egui::Context::default();
    frames(&mut app, &ctx, false);
    assert_eq!((servers.lock().unwrap().runs.len(), app.waiting_for_sign_in()), (1, 0));
    let refused = SyncResult { account, auth_refused: Some(true), errors: vec!["the server turned the password down".into()], ..Default::default() };
    servers.lock().unwrap().runs[0].1.send(refused).unwrap();
    frames(&mut app, &ctx, false);
    assert!(app.dialog.is_none());
    assert_eq!(app.waiting_for_sign_in(), 1);
}

/// A server that turns the sign-in away for a while (#2804): the owner is waited for only when the
/// password may be the reason, and then for as long as the no holds, the next try's time or not.
#[test]
fn a_sign_in_put_off_is_counted_only_when_the_password_may_be_why() {
    let (mut app, _, servers, account, _) = window();
    let ctx = egui::Context::default();
    frames(&mut app, &ctx, false);
    let busy = SignInNo { said: "too many connections".into(), ask: false };
    let answer = SyncResult { account, sign_in_unclear: Some(busy.clone()), errors: vec![busy.said.as_str().into()], ..Default::default() };
    servers.lock().unwrap().runs[0].1.send(answer).unwrap();
    frames(&mut app, &ctx, false);
    assert!(app.session.quiet_run(account).is_none(), "the next try is put off");
    assert_eq!(app.waiting_for_sign_in(), 0, "it is made without the owner");
    let password = app.passwords.remove(&account).unwrap();
    assert_eq!(app.waiting_for_sign_in(), 1, "without a password it can't be");
    app.passwords.insert(account, password);

    app.session.note_sign_in_no(account, false, &SignInNo { said: "sign-in failed".into(), ask: true });
    assert_eq!(app.waiting_for_sign_in(), 1);
    for wait in &mut app.session.mailbox.account_mut(account).unwrap().sign_in_waits {
        wait.until = wait.since;
    }
    assert!(app.session.quiet_run(account).is_some(), "it is time for the next try");
    assert_eq!(app.waiting_for_sign_in(), 1, "the no still holds");
    app.session.end_sign_in_wait(account, false);
    assert_eq!(app.waiting_for_sign_in(), 0);
}
