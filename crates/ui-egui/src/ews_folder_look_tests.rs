// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The folder on screen of an Exchange server account read by itself (Q15): after the selection
//! settles and not before, not again within a minute, never while a run is under way, offline,
//! with Send/Receive by itself off, without a password at hand, with a password turned down or a
//! certificate question waiting; quiet, and no round. A run under way is told the folder on
//! screen. The host is a fake that notes every job; every address is invented.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use mailcraft_engine::Session;
use mailcraft_model::sync::{EwsMailRequest, EwsMailResult, EwsScope};
use mailcraft_model::{Account, AccountKind, EwsServer, FolderKind, Id, ServerFolder};
use serde_json::json;

use super::{AGAIN_MS, SETTLE_MS};
use crate::{MailApp, Services};

const EMAIL: &str = "ada@corp.example";
const URL: &str = "https://mail.example.org/EWS/Exchange.asmx";
/// A clock of the tests' own (ms).
const T0: f64 = 1_000_000.0;

/// A job the fake host was given: its request, what it is told is on screen, and the way to end it.
struct Job {
    request: EwsMailRequest,
    on_screen: Arc<Mutex<String>>,
    tx: Sender<EwsMailResult>,
}

type Jobs = Arc<Mutex<Vec<Job>>>;

/// A window with an Exchange server account whose Inbox and folders "Projects" and "Travel" are
/// the server's, a password in memory, Send/Receive by itself on, and a host that keeps each job.
fn window() -> (MailApp, Id, Id, Id, Jobs) {
    let mut app = MailApp::new(Session::empty(), Services::default());
    app.autosave = false;
    app.session.prefs.sync_minutes = 5;
    app.session.driver.set_auto_sync(true);
    let mb = &mut app.session.mailbox;
    let server = EwsServer { url: URL.into(), ..Default::default() };
    let account =
        mb.add_account(Account { name: "Work".into(), email: EMAIL.into(), kind: AccountKind::Exchange, ews: Some(server), ..Default::default() });
    let inbox = mb.folder_of_kind(account, FolderKind::Inbox).unwrap();
    mb.folder_mut(inbox).unwrap().server = Some(ServerFolder { id: "INBOX-ID".into(), ..Default::default() });
    let projects = mb.add_folder(account, None, "Projects").unwrap();
    mb.folder_mut(projects).unwrap().server = Some(ServerFolder { id: "PROJECTS-ID".into(), ..Default::default() });
    let travel = mb.add_folder(account, None, "Travel").unwrap();
    mb.folder_mut(travel).unwrap().server = Some(ServerFolder { id: "TRAVEL-ID".into(), ..Default::default() });
    app.session.view.folder = inbox;
    app.passwords.insert(account, "an invented password".into());
    let jobs: Jobs = Default::default();
    let kept = jobs.clone();
    app.services.ews = Some(Box::new(move |job: crate::ews_mail::EwsJob| -> Receiver<EwsMailResult> {
        let (tx, rx) = channel();
        kept.lock().unwrap().push(Job { request: job.request, on_screen: job.on_screen, tx });
        rx
    }));
    (app, account, projects, travel, jobs)
}

fn count(jobs: &Jobs) -> usize {
    jobs.lock().unwrap().len()
}

/// The run under way ends, as a host ends it: its last piece, taken in.
fn finish(app: &mut MailApp, jobs: &Jobs, account: Id) {
    let last = EwsMailResult { account, email: EMAIL.into(), url: URL.into(), ..Default::default() };
    jobs.lock().unwrap().last().unwrap().tx.send(last).unwrap();
    app.poll_ews();
    assert!(app.sync_rx.is_none(), "the run is over");
}

/// `folder` comes on screen at `at` and stays there: the ticks until a light run could start.
fn show(app: &mut MailApp, folder: Id, at: f64) -> Option<Id> {
    app.session.view.folder = folder;
    assert_eq!(app.folder_look_tick_at(at), None, "nothing at once");
    assert_eq!(app.folder_look_tick_at(at + SETTLE_MS - 100.0), None, "not before it settles");
    app.folder_look_tick_at(at + SETTLE_MS + 10.0)
}

#[test]
fn a_folder_that_stays_on_screen_is_read_quietly_with_the_inbox() {
    let (mut app, account, projects, _, jobs) = window();
    assert_eq!(show(&mut app, projects, T0), Some(account));
    assert_eq!(count(&jobs), 1);
    {
        let all = jobs.lock().unwrap();
        let job = &all[0];
        assert_eq!(job.request.scope, EwsScope::Light { also: vec!["PROJECTS-ID".into()] });
        assert!(job.request.background && !job.request.list_folders && job.request.directory.is_none());
        assert_eq!(job.on_screen.lock().unwrap().as_str(), "PROJECTS-ID", "the run knows the folder on screen");
    }
    // Quiet: no row of Progress, no word in the status line, and it is no round.
    assert!(app.session.sync_progress.accounts.is_empty(), "{:?}", app.session.sync_progress.accounts.len());
    assert!(app.session.sync_status.is_empty(), "{}", app.session.sync_status);
    assert_eq!(app.session.driver.round.last_auto, 0.0, "the next round comes when it would have");
    assert!(app.session.driver.round.queue.is_empty());
    // Ticks while it runs start nothing more.
    assert_eq!(app.folder_look_tick_at(T0 + 5_000.0), None);
    assert_eq!(count(&jobs), 1);
}

#[test]
fn arrowing_through_the_folders_starts_nothing_until_one_stays() {
    let (mut app, account, projects, travel, jobs) = window();
    let inbox = app.session.view.folder;
    let mut at = T0;
    for folder in [projects, travel, inbox, projects, travel] {
        app.session.view.folder = folder;
        assert_eq!(app.folder_look_tick_at(at), None);
        at += 400.0;
        assert_eq!(app.folder_look_tick_at(at), None);
        at += 400.0;
    }
    assert_eq!(count(&jobs), 0, "no run for a folder passed over");
    // Travel stays on screen.
    assert_eq!(app.folder_look_tick_at(at + SETTLE_MS), Some(account));
    assert_eq!(jobs.lock().unwrap()[0].request.scope, EwsScope::Light { also: vec!["TRAVEL-ID".into()] });
}

#[test]
fn a_folder_is_not_read_so_again_within_a_minute() {
    let (mut app, account, projects, travel, jobs) = window();
    assert_eq!(show(&mut app, projects, T0), Some(account));
    finish(&mut app, &jobs, account);
    // Away and back within the minute: nothing.
    assert_eq!(show(&mut app, travel, T0 + 5_000.0), Some(account));
    finish(&mut app, &jobs, account);
    assert_eq!(show(&mut app, projects, T0 + 10_000.0), None);
    assert_eq!(count(&jobs), 2);
    // Staying there doesn't read it later either; coming back after the minute does.
    assert_eq!(app.folder_look_tick_at(T0 + AGAIN_MS + 30_000.0), None);
    app.session.view.folder = travel;
    let _ = app.folder_look_tick_at(T0 + AGAIN_MS + 31_000.0);
    assert_eq!(show(&mut app, projects, T0 + AGAIN_MS + 32_000.0), Some(account));
    assert_eq!(count(&jobs), 3);
}

/// A light run ends as any run does, and leaves what File › Info says of the folders a whole run
/// couldn't read as it was.
#[test]
fn a_light_run_leaves_the_last_whole_runs_word_on_unreadable_folders() {
    let (mut app, account, projects, _, jobs) = window();
    app.ews_unreadable.insert(account, vec!["Old".into()]);
    assert_eq!(show(&mut app, projects, T0), Some(account));
    finish(&mut app, &jobs, account);
    assert!(app.folder_look.running.is_none());
    assert_eq!(app.ews_unreadable.get(&account), Some(&vec!["Old".to_owned()]));
    assert!(app.session.sync_status.is_empty(), "{}", app.session.sync_status);
}

#[test]
fn while_another_run_is_under_way_the_folder_waits_and_is_read_after() {
    let (mut app, account, projects, _, jobs) = window();
    let other = app.session.mailbox.add_account(Account {
        name: "Home".into(),
        email: "noor@home.example".into(),
        kind: AccountKind::Exchange,
        ews: Some(EwsServer { url: "https://home.example/EWS/Exchange.asmx".into(), ..Default::default() }),
        ..Default::default()
    });
    app.passwords.insert(other, "another invented password".into());
    app.start_ews_mail(other, true, &json!({})).unwrap();
    assert_eq!(count(&jobs), 1);
    assert_eq!(show(&mut app, projects, T0), None, "a run is under way");
    assert_eq!(app.folder_look_tick_at(T0 + 10_000.0), None);
    let last = EwsMailResult {
        account: other,
        email: "noor@home.example".into(),
        url: "https://home.example/EWS/Exchange.asmx".into(),
        ..Default::default()
    };
    jobs.lock().unwrap()[0].tx.send(last).unwrap();
    app.poll_ews();
    assert!(app.sync_rx.is_none());
    // Still on screen: read now.
    assert_eq!(app.folder_look_tick_at(T0 + 11_000.0), Some(account));
    assert_eq!(count(&jobs), 2);
}

/// A run of the folder's own account under way reads it next (it is told what is on screen), and
/// nothing more is started for it.
#[test]
fn a_run_of_its_own_account_under_way_reads_it_and_nothing_more_starts() {
    let (mut app, account, projects, travel, jobs) = window();
    app.start_ews_mail(account, true, &json!({})).unwrap();
    assert_eq!(jobs.lock().unwrap()[0].request.scope, EwsScope::All);
    assert_eq!(show(&mut app, projects, T0), None);
    assert_eq!(jobs.lock().unwrap()[0].on_screen.lock().unwrap().as_str(), "PROJECTS-ID", "the run is told");
    app.session.view.folder = travel;
    let _ = app.folder_look_tick_at(T0 + 3_000.0);
    assert_eq!(jobs.lock().unwrap()[0].on_screen.lock().unwrap().as_str(), "TRAVEL-ID", "and told again");
    app.session.view.folder = projects;
    let _ = app.folder_look_tick_at(T0 + 4_000.0);
    assert_eq!(app.folder_look_tick_at(T0 + 4_000.0 + SETTLE_MS + 10.0), None);
    finish(&mut app, &jobs, account);
    assert_eq!(app.folder_look_tick_at(T0 + 20_000.0), None, "it was read by that run");
    assert_eq!(count(&jobs), 1);
    // Another module: no folder on screen, and the runs are told so.
    app.session.view.module = mailcraft_engine::Module::Calendar;
    let _ = app.folder_look_tick_at(T0 + 21_000.0);
    assert!(app.ews_on_screen.lock().unwrap().is_empty());
}

#[test]
fn nothing_is_read_where_the_owner_said_no_or_would_be_asked() {
    type Setup = fn(&mut MailApp, Id);
    let cases: [(&str, Setup); 7] = [
        ("offline", |app, _| app.session.prefs.offline = true),
        ("Send/Receive by itself off", |app, _| app.session.prefs.sync_minutes = 0),
        ("no round by itself", |app, _| app.session.driver.set_auto_sync(false)),
        ("no password at hand", |app, account| {
            app.passwords.remove(&account);
        }),
        ("a password turned down", |app, account| {
            app.ews_password_refused(account);
        }),
        ("a certificate question waiting", |app, account| {
            app.ews_certificate.insert(account, "ab".repeat(32));
        }),
        ("a mailbox opened from a file, its servers not confirmed", |app, _| app.unconfirmed = true),
    ];
    for (why, setup) in cases {
        let (mut app, account, projects, _, jobs) = window();
        setup(&mut app, account);
        assert_eq!(show(&mut app, projects, T0), None, "{why}");
        assert_eq!(app.folder_look_tick_at(T0 + 30_000.0), None, "{why}");
        assert_eq!(count(&jobs), 0, "{why}");
        assert!(app.dialog.is_none(), "{why}: nothing asked");
    }
}

/// A folder of an online archive has its own read (`archive_tick`): not this one as well.
#[test]
fn an_online_archives_folder_is_left_to_its_own_read() {
    let (mut app, account, _, _, jobs) = window();
    let archive = app.session.mailbox.add_archive(account).unwrap();
    let year = app.session.mailbox.add_folder(archive, None, "2019").unwrap();
    app.session.mailbox.folder_mut(year).unwrap().server = Some(ServerFolder { id: "YEAR-ID".into(), ..Default::default() });
    assert_eq!(show(&mut app, year, T0), None);
    assert_eq!(app.folder_look_tick_at(T0 + 30_000.0), None);
    assert_eq!(count(&jobs), 0);
    // The archive's own read takes it, once.
    app.archive_tick();
    assert_eq!(count(&jobs), 1);
    assert!(jobs.lock().unwrap()[0].request.archive);
    assert_eq!(app.folder_look_tick_at(T0 + 31_000.0), None, "not doubled");
    assert_eq!(count(&jobs), 1);
}

/// A folder here only (not the server's yet), or of an account of another kind: nothing.
#[test]
fn a_folder_the_server_has_not_or_of_another_account_kind_is_not_read_so() {
    let (mut app, account, _, _, jobs) = window();
    let local = app.session.mailbox.add_folder(account, None, "Here only").unwrap();
    assert_eq!(show(&mut app, local, T0), None);
    let pop = app.session.mailbox.add_account(Account { name: "Other".into(), email: "zoe@example.org".into(), ..Default::default() });
    let other_inbox = app.session.mailbox.folder_of_kind(pop, FolderKind::Inbox).unwrap();
    assert_eq!(show(&mut app, other_inbox, T0 + 10_000.0), None);
    assert_eq!(count(&jobs), 0);
}

/// A light run of one folder doesn't read the next one the owner selects meanwhile: that folder
/// waits for it to end and is read after, not passed over (#2367 review).
#[test]
fn a_folder_selected_while_a_light_run_of_another_goes_is_read_after_it() {
    let (mut app, account, projects, travel, jobs) = window();
    assert_eq!(show(&mut app, projects, T0), Some(account));
    // Travel comes on screen while the light run of Projects is under way: it waits.
    assert_eq!(show(&mut app, travel, T0 + 3_000.0), None);
    assert_eq!(app.folder_look_tick_at(T0 + 8_000.0), None);
    assert_eq!(count(&jobs), 1);
    finish(&mut app, &jobs, account);
    // Still on screen: read now.
    assert_eq!(app.folder_look_tick_at(T0 + 9_000.0), Some(account));
    assert_eq!(count(&jobs), 2);
    assert_eq!(jobs.lock().unwrap()[1].request.scope, EwsScope::Light { also: vec!["TRAVEL-ID".into()] });
}

/// A light run whose piece can't be taken in stays quiet: the status line and Send/Receive's own
/// word are left as they were, and the log has it (#2367 review).
#[test]
fn a_light_run_whose_piece_is_refused_says_nothing() {
    let (mut app, account, projects, _, jobs) = window();
    assert_eq!(show(&mut app, projects, T0), Some(account));
    // A piece for another address than the account's: the engine refuses it.
    let wrong = EwsMailResult { account, email: "someone@else.example".into(), url: URL.into(), ..Default::default() };
    jobs.lock().unwrap()[0].tx.send(wrong).unwrap();
    app.poll_ews();
    assert!(app.sync_rx.is_none(), "the run is over");
    assert!(app.status_msg.is_none(), "{:?}", app.status_msg);
    assert!(app.session.sync_status.is_empty(), "{}", app.session.sync_status);
    assert!(app.folder_look.running.is_none());
}

/// A light run whose host ends without its last piece stays quiet too (#2367 review); a Send/Receive
/// the owner asked for still says it stopped.
#[test]
fn a_light_run_that_stops_without_its_last_piece_says_nothing() {
    let (mut app, account, projects, _, jobs) = window();
    assert_eq!(show(&mut app, projects, T0), Some(account));
    jobs.lock().unwrap().clear();
    app.poll_ews();
    assert!(app.sync_rx.is_none(), "the run is let go of");
    assert!(app.folder_look.running.is_none());
    assert!(app.status_msg.is_none(), "{:?}", app.status_msg);
    assert!(app.session.sync_status.is_empty(), "{}", app.session.sync_status);
    // An ordinary Send/Receive keeps its word.
    app.start_ews_mail(account, false, &json!({})).unwrap();
    jobs.lock().unwrap().clear();
    app.poll_ews();
    assert!(!app.session.sync_status.is_empty(), "Send/Receive says it stopped");
}
