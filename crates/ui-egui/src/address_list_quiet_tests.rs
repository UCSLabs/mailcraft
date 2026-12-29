// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The address list of each Exchange server account downloaded by itself (#3181), the Address
//! Book never opened: when the window starts and a day later, quietly, once the account's mail
//! has signed in, and never again by itself with a password the server turned down.
//!
//! The host is a stand-in that answers as told; the people and addresses are invented.

use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use mailcraft_engine::Session;
use mailcraft_model::Mailbox;
use mailcraft_model::sync::{EwsMailResult, EwsResolveRequest};
use serde_json::json;

use super::*;
use crate::Services;

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;
const URL: &str = "https://exchange.example.org/EWS/Exchange.asmx";
const TYPED: &str = "an invented password";

/// One download the host was asked for: the account, the generation held, the password it went
/// with, and the job's cancel.
type Asked = Arc<Mutex<Vec<(Id, Option<u32>, String, Arc<AtomicBool>)>>>;
/// The answers of downloads held back: a job that is neither answered nor hung up.
type Kept = Arc<Mutex<Vec<Sender<EwsResolveResult>>>>;

/// A window with one Exchange server account whose password was typed, and a host that answers
/// each download with what `answer` makes of it, or holds it back (`None`).
fn window(answer: impl Fn(&EwsResolveRequest, &str) -> Option<EwsResolveResult> + 'static) -> (MailApp, Id, Asked, Kept) {
    let mut app = MailApp::new(Session::at(Mailbox::with_local_account("", ""), NOW, 0), Services::default());
    app.autosave = false;
    let account = add(&mut app, "me@example.org");
    let (asked, kept) = (Asked::default(), Kept::default());
    let (log, keep) = (asked.clone(), kept.clone());
    app.services.ews_resolve = Some(Box::new(move |job| {
        assert!(job.request.address_list, "nobody is looked up");
        log.lock().unwrap().push((job.request.account, job.request.address_list_held, job.secret.to_string(), job.cancel.clone()));
        let (tx, rx) = std::sync::mpsc::channel();
        match answer(&job.request, &job.secret) {
            Some(result) => tx.send(result).unwrap(),
            None => keep.lock().unwrap().push(tx),
        }
        rx
    }));
    (app, account, asked, kept)
}

fn add(app: &mut MailApp, email: &str) -> Id {
    let added = app.execute("account.add", json!({"email": email, "kind": "exchange", "ews": {"url": URL}})).unwrap();
    let account = added["id"].as_u64().unwrap();
    app.passwords.insert(account, TYPED.into());
    account
}

/// The generation `sequence`, which the server publishes: downloaded, or said to be the one held.
fn publishes(sequence: u32, request: &EwsResolveRequest) -> Option<EwsResolveResult> {
    let account = request.account;
    if request.address_list_held == Some(sequence) {
        return Some(EwsResolveResult { account, address_list_unchanged: true, ..Default::default() });
    }
    let ada = DirectoryPerson { name: "Ada Lovelace".into(), email: "ada@example.org".into(), ..Default::default() };
    let list = EwsAddressList { name: "Address list".into(), sequence, people: vec![Arc::new(ada)], more: false, own_addresses: None };
    Some(EwsResolveResult { account, address_list: Some(list), ..Default::default() })
}

fn turned_down(request: &EwsResolveRequest) -> Option<EwsResolveResult> {
    let error = Some("Couldn't download the organisation's address book: the server turned the password down".to_string());
    Some(EwsResolveResult { account: request.account, error, auth_refused: true, ..Default::default() })
}

fn fails(request: &EwsResolveRequest, lasting: bool) -> Option<EwsResolveResult> {
    let error = Some("Couldn't download the organisation's address book: the server can't be reached".to_string());
    Some(EwsResolveResult { account: request.account, error, address_list_lasting: lasting, ..Default::default() })
}

const HOUR: f64 = 3600.0 * 1000.0;

fn poll(app: &mut MailApp) {
    let ctx = egui::Context::default();
    for _ in 0..3 {
        app.poll_address_book(&ctx);
    }
}

/// `ms` go by for every list.
fn later(app: &mut MailApp, ms: f64) {
    for held in &mut app.address_lists {
        (held.at_ms, held.confirmed_ms) = (held.at_ms - ms, held.confirmed_ms - ms);
    }
}

fn count(asked: &Asked) -> usize {
    asked.lock().unwrap().len()
}

/// Nothing was put in front of the owner, and the account is as it was.
fn quiet(app: &MailApp, account: Id) {
    assert!(app.dialog.is_none(), "nothing is asked");
    assert!(app.status_msg.is_none(), "{:?}", app.status_msg.as_ref().map(|(text, _)| text));
    assert!(app.session.sync_status.is_empty(), "{}", app.session.sync_status);
    assert!(!app.jmap_refused.contains(&account) && !app.ews_refused.contains(&account), "no sign-in is asked for");
}

#[test]
fn the_list_comes_when_the_window_starts_with_no_address_book_opened() {
    let (mut app, account, asked, _) = window(|request, _| publishes(3, request));
    poll(&mut app);
    assert_eq!(count(&asked), 1);
    assert_eq!(app.address_list(account).map(|list| list.people.len()), Some(1));
    assert!(app.address_book.is_none(), "People shows nothing of it");
    quiet(&app, account);
    // Opened after that, the Address Book shows the one held.
    app.run("people.addressBook", json!({})).unwrap();
    poll(&mut app);
    assert_eq!((count(&asked), app.address_book_found().len()), (1, 1));
}

#[test]
fn a_day_later_it_is_asked_about_again_and_downloaded_only_when_the_server_has_another() {
    let published = Arc::new(Mutex::new(3));
    let now = published.clone();
    let (mut app, account, asked, _) = window(move |request, _| publishes(*now.lock().unwrap(), request));
    poll(&mut app);
    later(&mut app, REFRESH_MS - 1000.0);
    poll(&mut app);
    assert_eq!(count(&asked), 1, "not within the day");
    let version = app.address_lists[0].version;
    later(&mut app, 2000.0);
    poll(&mut app);
    // Unchanged: the list held stays, confirmed now.
    assert_eq!((count(&asked), app.address_lists[0].version), (2, version));
    assert!(crate::now_ms() - app.address_lists[0].confirmed_ms < 60_000.0);
    // And the day after the server has written another.
    *published.lock().unwrap() = 4;
    later(&mut app, REFRESH_MS);
    poll(&mut app);
    assert_eq!(app.address_list(account).map(|list| list.sequence), Some(4));
    let held: Vec<Option<u32>> = asked.lock().unwrap().iter().map(|a| a.1).collect();
    assert_eq!(held, [None, Some(3), Some(3)]);
    quiet(&app, account);
}

/// The window left open with nothing going on is drawn again when the list is due.
#[test]
fn an_idle_window_wakes_for_the_next_look() {
    let (mut app, _, _, _) = window(|request, _| publishes(3, request));
    let ctx = egui::Context::default();
    let mut wakes = std::time::Duration::MAX;
    for _ in 0..4 {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| app.poll_address_book(&ui.ctx().clone()));
        out.textures_delta.clear();
        wakes = out.viewport_output.values().map(|v| v.repaint_delay).min().unwrap();
    }
    assert!(wakes <= std::time::Duration::from_secs(24 * 3600), "{wakes:?}");
}

#[test]
fn without_a_password_it_waits_and_goes_once_there_is_one() {
    let (mut app, account, asked, _) = window(|request, _| publishes(3, request));
    app.passwords.clear();
    poll(&mut app);
    assert_eq!(count(&asked), 0);
    quiet(&app, account);
    app.passwords.insert(account, TYPED.into());
    poll(&mut app);
    assert_eq!(count(&asked), 1);
}

#[test]
fn working_offline_it_waits_and_goes_once_back_online() {
    let (mut app, _, asked, _) = window(|_, _| None);
    app.execute("sync.offline", json!({"value": true})).unwrap();
    poll(&mut app);
    assert_eq!(count(&asked), 0);
    app.execute("sync.offline", json!({"value": false})).unwrap();
    poll(&mut app);
    assert_eq!(count(&asked), 1);
    assert!(app.downloading_address_list());
    // Turned on during a download: that is called off, and goes again at once after.
    app.execute("sync.offline", json!({"value": true})).unwrap();
    assert!(!app.downloading_address_list());
    assert!(asked.lock().unwrap()[0].3.load(Ordering::Relaxed), "the job is called off");
    poll(&mut app);
    assert_eq!(count(&asked), 1);
    app.execute("sync.offline", json!({"value": false})).unwrap();
    poll(&mut app);
    assert_eq!(count(&asked), 2);
}

/// Turned down, it is not tried again by itself with that password, however long the window
/// stays open: an account that locks after a few wrong passwords is never locked by it. The
/// password is kept: the account's mail says whether it is wrong.
#[test]
fn a_password_turned_down_is_tried_once_only() {
    let (mut app, account, asked, _) = window(|request, secret| if secret == TYPED { turned_down(request) } else { publishes(3, request) });
    poll(&mut app);
    for wait in [RETRY_MS, REFRESH_MS, REFRESH_MS * 10.0] {
        later(&mut app, wait + 1000.0);
        poll(&mut app);
    }
    assert_eq!(count(&asked), 1);
    assert_eq!(app.passwords.get(&account).map(|p| p.as_str()), Some(TYPED));
    quiet(&app, account);
    // Another password is another try, at once.
    app.passwords.insert(account, "another invented password".into());
    poll(&mut app);
    assert_eq!(count(&asked), 2);
    assert!(app.address_list(account).is_some());
}

/// A list held whose refresh is turned down: the same.
#[test]
fn a_refresh_turned_down_is_tried_once_only_too() {
    let refuse = Arc::new(Mutex::new(false));
    let now = refuse.clone();
    let (mut app, account, asked, _) = window(move |request, _| if *now.lock().unwrap() { turned_down(request) } else { publishes(3, request) });
    poll(&mut app);
    *refuse.lock().unwrap() = true;
    for _ in 0..4 {
        later(&mut app, REFRESH_MS + 1000.0);
        poll(&mut app);
    }
    assert_eq!(count(&asked), 2);
    assert!(app.address_list(account).is_some(), "the list held stays");
    quiet(&app, account);
}

/// The Address Book opened is the owner asking: it is tried once more, and turned down then it
/// asks for the sign-in as it always did.
#[test]
fn the_address_book_opened_after_a_password_was_turned_down_asks_once_more() {
    let (mut app, account, asked, _) = window(|request, _| turned_down(request));
    poll(&mut app);
    app.run("people.addressBook", json!({})).unwrap();
    poll(&mut app);
    assert_eq!(count(&asked), 2);
    assert!(!app.passwords.contains_key(&account) && app.ews_turned_down(account));
    // Away from it again nothing goes by itself: there is no password.
    app.run("view.mail", json!({})).unwrap();
    later(&mut app, REFRESH_MS + 1000.0);
    poll(&mut app);
    assert_eq!(count(&asked), 2);
}

/// How soon the window is drawn again by itself, in milliseconds.
fn wakes(app: &MailApp) -> f64 {
    let ctx = egui::Context::default();
    let mut delay = std::time::Duration::ZERO;
    for _ in 0..3 {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| app.wake_for_lists(ui.ctx()));
        out.textures_delta.clear();
        delay = out.viewport_output.values().map(|v| v.repaint_delay).min().unwrap();
    }
    delay.as_secs_f64() * 1000.0
}

/// Nobody waits for it, and a server in trouble or a slow line isn't helped by a try a minute.
#[test]
fn another_failure_is_tried_again_an_hour_later_and_a_lasting_one_a_day_later() {
    for (lasting, wait) in [(false, HOUR), (true, REFRESH_MS)] {
        let (mut app, account, asked, _) = window(move |request, _| fails(request, lasting));
        poll(&mut app);
        assert!((wait - 60_000.0..wait + 1000.0).contains(&wakes(&app)), "{}", wakes(&app));
        later(&mut app, wait - 5000.0);
        poll(&mut app);
        assert_eq!(count(&asked), 1);
        later(&mut app, 6000.0);
        poll(&mut app);
        assert_eq!(count(&asked), 2);
        quiet(&app, account);
    }
}

/// A list held that can't be refreshed: the same, and it stays.
#[test]
fn a_refresh_that_failed_is_tried_again_an_hour_later() {
    let (mut app, account, asked, _) =
        window(|request, _| if request.address_list_held.is_some() { fails(request, false) } else { publishes(3, request) });
    poll(&mut app);
    for (wait, tries) in [(REFRESH_MS + 1000.0, 2), (HOUR - 5000.0, 2), (6000.0, 3), (RETRY_MS + 1000.0, 3)] {
        later(&mut app, wait);
        poll(&mut app);
        assert_eq!(count(&asked), tries);
    }
    assert!(app.address_list(account).is_some());
}

/// The Address Book opened is the owner asking: at once, then every minute while it is on screen.
/// Not where the server's answer was that there is none: that is looked up in instead.
#[test]
fn the_address_book_opened_after_a_failure_tries_at_once() {
    let (mut app, _, asked, _) = window(|request, _| fails(request, false));
    poll(&mut app);
    app.run("people.addressBook", json!({})).unwrap();
    poll(&mut app);
    assert_eq!(count(&asked), 2, "at once, and once");
    later(&mut app, RETRY_MS + 1000.0);
    poll(&mut app);
    assert_eq!(count(&asked), 3);
    // Away from it again, the next one is nobody's, and an hour is waited after it.
    app.run("view.mail", json!({})).unwrap();
    for tries in [4, 4] {
        later(&mut app, RETRY_MS + 1000.0);
        poll(&mut app);
        assert_eq!(count(&asked), tries);
    }
    let (mut app, _, asked, _) = window(|request, _| fails(request, true));
    poll(&mut app);
    app.run("people.addressBook", json!({})).unwrap();
    poll(&mut app);
    assert_eq!(count(&asked), 1);
}

#[test]
fn each_account_has_its_own_list_and_its_own_failure() {
    let (mut app, first, asked, _) = window(|request, secret| if secret == TYPED { turned_down(request) } else { publishes(3, request) });
    let second = add(&mut app, "me@example.net");
    app.passwords.insert(second, "a second invented password".into());
    poll(&mut app);
    later(&mut app, RETRY_MS + 1000.0);
    poll(&mut app);
    let whose: Vec<(Id, String)> = asked.lock().unwrap().iter().map(|a| (a.0, a.2.clone())).collect();
    assert_eq!(whose, [(first, TYPED.to_string()), (second, "a second invented password".to_string())]);
    assert!(app.address_list(first).is_none() && app.address_list(second).is_some());
}

fn suggests(app: &mut MailApp, on: bool) {
    app.execute("file.options", json!({"suggestFromAddressList": on})).unwrap();
    poll(app);
}

/// [`window`], whose server has said what else the account's mailbox takes mail at: the list is wanted
/// for the suggestions alone.
fn said_window(answer: impl Fn(&EwsResolveRequest, &str) -> Option<EwsResolveResult> + 'static) -> (MailApp, Id, Asked, Kept) {
    let mut all = window(answer);
    all.0.session.mailbox.account_mut(all.1).unwrap().server_addresses = Some(Vec::new());
    all
}

/// File > Options > Mail: suggestions that don't go by the list have none downloaded.
#[test]
fn turned_off_for_the_suggestions_nothing_is_downloaded_for_them() {
    let (mut app, account, asked, _) = said_window(|request, _| publishes(3, request));
    suggests(&mut app, false);
    later(&mut app, REFRESH_MS * 2.0);
    poll(&mut app);
    assert_eq!(count(&asked), 0);
    // Turned on, it is read as at a start; off again, what is held goes at once.
    suggests(&mut app, true);
    assert_eq!(count(&asked), 1);
    assert!(app.address_list(account).is_some());
    suggests(&mut app, false);
    assert!(app.address_lists.is_empty());
    suggests(&mut app, true);
    assert_eq!(asked.lock().unwrap().iter().map(|a| a.1).collect::<Vec<_>>(), [None, None], "nothing of it was left");
    quiet(&app, account);
}

/// Turned off during a download: it is called off, and what still comes of it is nobody's.
#[test]
fn an_answer_that_comes_after_it_was_turned_off_is_dropped() {
    let (mut app, _, asked, kept) = said_window(|_, _| None);
    poll(&mut app);
    assert!(app.downloading_address_list());
    suggests(&mut app, false);
    assert!(asked.lock().unwrap()[0].3.load(Ordering::Relaxed), "the job is called off");
    let list = EwsAddressList { name: "Address list".into(), sequence: 3, people: Vec::new(), more: false, own_addresses: None };
    let _ = kept.lock().unwrap()[0].send(EwsResolveResult { address_list: Some(list), ..Default::default() });
    poll(&mut app);
    assert!(app.address_lists.is_empty() && count(&asked) == 1);
}

/// The Address Book, Read from server and the one read for a new account's organisation are no
/// suggestions: they download it as they did.
#[test]
fn turned_off_the_owners_own_asks_still_download() {
    let (mut app, account, asked, _) = said_window(|request, _| publishes(3, request));
    suggests(&mut app, false);
    app.run("people.addressBook", json!({})).unwrap();
    poll(&mut app);
    assert_eq!((count(&asked), app.address_book_found().len()), (1, 1));
    app.run("view.mail", json!({})).unwrap();
    later(&mut app, REFRESH_MS * 2.0);
    poll(&mut app);
    assert!(count(&asked) == 1 && app.address_list(account).is_some(), "it stays, and isn't refreshed by itself");
    app.run("ui.readOrganisation", json!({})).unwrap();
    poll(&mut app);
    assert_eq!(count(&asked), 2);
    // A list that came by itself and is on screen since is the Address Book's.
    let (mut app, account, asked, _) = said_window(|request, _| publishes(3, request));
    poll(&mut app);
    app.run("people.addressBook", json!({})).unwrap();
    poll(&mut app);
    suggests(&mut app, false);
    assert!(count(&asked) == 1 && app.address_list(account).is_some());
    // A new account's.
    let (mut app, account, asked, _) = window(|request, _| publishes(3, request));
    suggests(&mut app, false);
    later(&mut app, HOUR);
    poll(&mut app);
    assert!(count(&asked) == 1 && app.address_list(account).is_some());
}

/// The owner's choice is one of the settings the host saves and gives back.
#[test]
fn the_choice_is_kept_over_a_restart() {
    let (mut app, _, _, _) = said_window(|request, _| publishes(3, request));
    let kept = |app: &MailApp| serde_json::to_string(&app.prefs()).unwrap();
    assert!(app.session.prefs.suggest_from_address_list, "on unless turned off");
    suggests(&mut app, false);
    let saved = kept(&app);
    let (mut again, _, asked, _) = said_window(|request, _| publishes(3, request));
    again.apply_prefs(serde_json::from_str(&saved).unwrap());
    poll(&mut again);
    assert!(!again.session.prefs.suggest_from_address_list && count(&asked) == 0);
    // Settings saved before there was a choice: on.
    let mut before: serde_json::Value = serde_json::from_str(&saved).unwrap();
    assert!(before["options"].as_object_mut().unwrap().remove("suggestFromAddressList").is_some());
    again.apply_prefs(serde_json::from_value(before).unwrap());
    assert!(again.session.prefs.suggest_from_address_list);
}

/// A shared mailbox and an online archive are read with their owner's sign-in, from the owner's
/// server: the owner's list is theirs.
#[test]
fn a_shared_mailbox_and_an_archive_fetch_no_second_copy() {
    let (mut app, account, asked, _) = window(|request, _| publishes(3, request));
    let archive = app.session.mailbox.add_archive(account).unwrap();
    let mut shared = app.session.mailbox.account(account).unwrap().clone();
    (shared.id, shared.email, shared.shared_of) = (account + 1_000, "office@example.org".into(), Some(account));
    app.session.mailbox.accounts.push(shared);
    app.passwords.insert(account + 1_000, TYPED.into());
    assert!(ews_address_list_request(&app.session, archive).is_ok(), "the archive could be asked with");
    poll(&mut app);
    let whose: Vec<Id> = asked.lock().unwrap().iter().map(|a| a.0).collect();
    assert_eq!(whose, [account]);
}

/// A mailbox opened from a file reaches no server until its servers are confirmed; then the list
/// comes at once.
#[test]
fn servers_to_be_confirmed_are_not_asked_until_they_are() {
    let dir = std::env::temp_dir().join(format!("mailcraft-quiet-list-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("another.mailcraft");
    let mut other = Session::empty();
    other.run("account.add", &json!({"email": "me@example.org", "kind": "exchange", "ews": {"url": URL}})).unwrap();
    other.run("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();
    let (mut app, _, asked, _) = window(|request, _| publishes(3, request));
    app.execute("file.open", json!({"path": path.to_string_lossy()})).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(app.is_unconfirmed());
    let account = app.session.mailbox.accounts.iter().find(|a| a.kind == mailcraft_model::AccountKind::Exchange).unwrap().id;
    app.passwords.insert(account, TYPED.into());
    poll(&mut app);
    assert_eq!(count(&asked), 0);
    app.execute("ui.confirmServers", json!({})).unwrap();
    app.passwords.insert(account, TYPED.into());
    poll(&mut app);
    assert_eq!(count(&asked), 1);
}

/// A host that starts nothing by itself, and a computer MailCraft's data was removed from.
#[test]
fn nothing_goes_where_nothing_starts_by_itself() {
    let (mut app, account, asked, _) = window(|request, _| publishes(3, request));
    // (What else its mailbox takes mail at has been said: nothing is read for the organisation.)
    app.session.mailbox.account_mut(account).unwrap().server_addresses = Some(Vec::new());
    app.session.driver.set_auto_sync(false);
    poll(&mut app);
    app.session.driver.set_auto_sync(true);
    app.data_removed = true;
    poll(&mut app);
    assert_eq!(count(&asked), 0);
}

/// The host's Send/Receive runs, which the test answers piece by piece.
type Mail = Arc<Mutex<Option<Sender<EwsMailResult>>>>;

fn mail(app: &mut MailApp) -> Mail {
    let pipe = Mail::default();
    let feed = pipe.clone();
    app.services.ews = Some(Box::new(move |_| {
        let (tx, rx) = std::sync::mpsc::channel();
        *feed.lock().unwrap() = Some(tx);
        rx
    }));
    pipe
}

fn frames(app: &mut MailApp) {
    let ctx = egui::Context::default();
    for _ in 0..4 {
        ctx.run_ui(egui::RawInput::default(), |ui| app.logic(&ui.ctx().clone())).textures_delta.clear();
    }
}

/// The first Send/Receive goes before it: the list is asked for once the server has let the
/// account's mail in, while that is still being read.
#[test]
fn the_accounts_first_mail_goes_first() {
    let (mut app, account, asked, _) = window(|request, _| publishes(3, request));
    let pipe = mail(&mut app);
    frames(&mut app);
    assert!(app.syncing());
    assert_eq!(count(&asked), 0, "the mail is signing in");
    let first = EwsMailResult {
        account,
        email: "me@example.org".into(),
        url: URL.into(),
        partial: true,
        signed_in_with: "ntlm".into(),
        ..Default::default()
    };
    pipe.lock().unwrap().as_ref().unwrap().send(first).unwrap();
    frames(&mut app);
    assert!(app.syncing(), "the mail is still being read");
    assert_eq!(count(&asked), 1);
}

/// The mail's password turned down is not sent a second time for the list.
#[test]
fn a_password_the_mail_was_turned_down_with_is_not_tried_for_the_list() {
    let (mut app, account, asked, _) = window(|request, _| publishes(3, request));
    let pipe = mail(&mut app);
    frames(&mut app);
    let last = EwsMailResult { account, email: "me@example.org".into(), url: URL.into(), auth_refused: true, ..Default::default() };
    pipe.lock().unwrap().as_ref().unwrap().send(last).unwrap();
    frames(&mut app);
    assert!(app.ews_turned_down(account));
    assert_eq!(count(&asked), 0);
}
