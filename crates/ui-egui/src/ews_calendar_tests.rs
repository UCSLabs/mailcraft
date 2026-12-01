// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! An Exchange server account's calendar read for the days the owner goes to (#1274), with a host
//! made by hand that answers each read with one appointment in the stretch it was asked for.

use std::cell::RefCell;
use std::rc::Rc;

use mailcraft_engine::{Module, Session};
use mailcraft_model::remote::{CalendarsDownload, EventsDownload, RemoteCalendar, RemoteEvent, RemoteEventKind};
use mailcraft_model::sync::EwsDirectoryRequest;
use mailcraft_model::{Account, AccountKind, EwsServer, Id, Rights};
use serde_json::json;

use super::*;
use crate::Services;

const NOW: i64 = 1_791_993_600;
const ME: &str = "ada@example.org";
const MINUTE: f64 = 60_000.0;

type Asked = Rc<RefCell<Vec<EwsDirectoryRequest>>>;

/// What the host answers: one appointment at the start of the stretch, or the result `answer` makes.
fn host(asked: &Asked, answer: fn(&EwsDirectoryRequest) -> EwsDirectoryResult) -> Services {
    let asked = asked.clone();
    Services {
        ews_calendar: Some(Box::new(move |job: EwsCalendarJob| {
            asked.borrow_mut().push(job.request.clone());
            let (tx, rx) = std::sync::mpsc::channel();
            let _ = tx.send(answer(&job.request));
            rx
        })),
        ..Default::default()
    }
}

fn found(request: &EwsDirectoryRequest) -> EwsDirectoryResult {
    let main = RemoteCalendar { id: "cal-main".into(), main: true, rights: Rights::Edit, ..Default::default() };
    let start = request.from + 9 * 86_400;
    let event = RemoteEvent {
        id: format!("event-{}", request.from),
        title: format!("Found from {}", request.from),
        start,
        end: start + 3_600,
        kind: RemoteEventKind::Single,
        ..Default::default()
    };
    EwsDirectoryResult {
        account: request.account,
        email: request.email.clone(),
        calendars: Some(CalendarsDownload {
            account: request.account,
            email: ME.into(),
            complete: true,
            calendars: vec![main],
            ..Default::default()
        }),
        events: vec![EventsDownload {
            account: request.account,
            email: ME.into(),
            from: request.from,
            to: request.to,
            complete: true,
            events: vec![event],
            ..Default::default()
        }],
        ..Default::default()
    }
}

/// A window with an Exchange server account whose password was given this session, the calendar
/// in front, and the host above.
fn app(answer: fn(&EwsDirectoryRequest) -> EwsDirectoryResult) -> (MailApp, Id, Asked) {
    let asked: Asked = Rc::default();
    let session = Session::at(mailcraft_model::Mailbox::default(), NOW, 0);
    let mut a = MailApp::new(session, host(&asked, answer));
    a.autosave = false;
    let server = EwsServer { url: "https://mail.example.org/EWS/Exchange.asmx".into(), ..Default::default() };
    let account = a.session.mailbox.add_account(Account { email: ME.into(), kind: AccountKind::Exchange, ews: Some(server), ..Default::default() });
    a.passwords.insert(account, "not-a-real-password".into());
    a.session.view.module = Module::Calendar;
    (a, account, asked)
}

fn titles(a: &MailApp) -> Vec<String> {
    let mut titles: Vec<String> = a.session.mailbox.events.values().map(|e| e.title.clone()).collect();
    titles.sort();
    titles
}

#[test]
fn the_days_on_screen_are_read_with_the_calendar_alone_and_nothing_sent() {
    let (mut a, account, asked) = app(found);
    assert!(a.ews_calendar_tick_at(0.0));
    let request = asked.borrow()[0].clone();
    assert_eq!(request.account, account);
    assert_eq!((request.from, request.to), a.session.calendar_window());
    assert!(request.calendars && !request.contacts && !request.tasks && request.background);
    assert!(request.changes.is_none() && request.contact_changes.is_none() && request.task_changes.is_none());
    // One at a time.
    assert!(!a.ews_calendar_tick_at(1.0));
    a.poll_ews_calendar(2.0);
    assert!(!a.ews_calendar_reading());
    assert_eq!(titles(&a), [format!("Found from {}", request.from)]);
    // The same days a moment later: they were just read.
    assert!(!a.ews_calendar_tick_at(MINUTE));
    assert_eq!(asked.borrow().len(), 1);
    // Five minutes on, with the calendar still in front: read again.
    assert!(a.ews_calendar_tick_at(6.0 * MINUTE));
    assert_eq!(asked.borrow().len(), 2);
}

#[test]
fn days_the_owner_goes_to_are_read_at_once() {
    let (mut a, _, asked) = app(found);
    assert!(a.ews_calendar_tick_at(0.0));
    a.poll_ews_calendar(1.0);
    a.execute("view.goToDate", json!({"date": "2028-03-06"})).unwrap();
    assert!(a.ews_calendar_tick_at(2.0));
    a.poll_ews_calendar(3.0);
    let later = asked.borrow()[1].clone();
    assert_eq!((later.from, later.to), a.session.calendar_window());
    assert!(later.from > NOW + 400 * 86_400);
    assert_eq!(titles(&a).len(), 2);
    // Back to where it was: read a minute ago, so not again.
    a.execute("view.goToDate", json!({"date": "2026-10-14"})).unwrap();
    assert!(!a.ews_calendar_tick_at(MINUTE));
}

#[test]
fn nothing_is_read_when_the_calendar_is_not_in_front_or_nothing_is_at_hand() {
    let (mut a, account, asked) = app(found);
    a.session.view.module = Module::Mail;
    assert!(!a.ews_calendar_tick_at(0.0));
    a.session.view.module = Module::Calendar;
    // Without the password nothing is asked for: a Send/Receive asks the owner first.
    let password = a.passwords.remove(&account).unwrap();
    assert!(!a.ews_calendar_tick_at(0.0));
    a.passwords.insert(account, password);
    // Automatic Send/Receive off: nothing by itself.
    a.session.driver.set_auto_sync(false);
    assert!(!a.ews_calendar_tick_at(0.0));
    a.session.driver.set_auto_sync(true);
    // A password turned down, or a certificate that needs a say, stops it until the owner acts.
    a.jmap_refused.insert(account);
    assert!(!a.ews_calendar_tick_at(0.0));
    a.jmap_refused.remove(&account);
    a.ews_certificate.insert(account, "ab".repeat(32));
    assert!(!a.ews_calendar_tick_at(0.0));
    a.ews_certificate.remove(&account);
    // A stretch a Send/Receive read whole counts as read.
    let window = a.session.calendar_window();
    a.ews_calendar_send_receive_read(&found(&EwsDirectoryRequest {
        account,
        email: ME.into(),
        from: window.0 - 1,
        to: window.1 + 1,
        ..Default::default()
    }));
    assert!(!a.ews_calendar_tick_at(0.0));
    assert!(asked.borrow().is_empty());
}

/// A Send/Receive may send a change the read was asked for before: the read is called off and
/// nothing of it is taken in.
#[test]
fn a_send_receive_calls_the_read_off() {
    let (mut a, _, asked) = app(found);
    assert!(a.ews_calendar_tick_at(0.0));
    a.ews_calendar_stop();
    assert!(!a.ews_calendar_reading());
    a.poll_ews_calendar(1.0);
    assert!(titles(&a).is_empty());
    assert_eq!(asked.borrow().len(), 1);
}

#[test]
fn a_password_turned_down_is_forgotten_and_a_failed_read_waits() {
    let (mut a, account, _) = app(|request| EwsDirectoryResult { account: request.account, auth_refused: true, ..Default::default() });
    assert!(a.ews_calendar_tick_at(0.0));
    a.poll_ews_calendar(1.0);
    assert!(!a.passwords.contains_key(&account));
    assert!(a.jmap_refused.contains(&account));

    let (mut a, account, asked) =
        app(|request| EwsDirectoryResult { account: request.account, errors: vec!["Couldn't reach the server".into()], ..Default::default() });
    assert!(a.ews_calendar_tick_at(0.0));
    a.poll_ews_calendar(1.0);
    assert_eq!(a.status_msg.as_ref().map(|(text, _)| text.as_str()), Some("Couldn't reach the server"));
    // Not again at once, but after a while; the password stays.
    assert!(!a.ews_calendar_tick_at(30_000.0));
    assert!(a.ews_calendar_tick_at(2.0 * MINUTE));
    assert_eq!(asked.borrow().len(), 2);
    assert!(a.passwords.contains_key(&account));
}

/// A new password typed while the read was in flight: the refusal turns down the one the read
/// went with, and leaves the newer one in place for the next try.
#[test]
fn a_refusal_does_not_forget_a_password_the_owner_gave_while_the_read_was_in_flight() {
    let (mut a, account, _) = app(|request| EwsDirectoryResult { account: request.account, auth_refused: true, ..Default::default() });
    assert!(a.ews_calendar_tick_at(0.0));
    a.adopt_password(account, "typed in settings".into());
    a.poll_ews_calendar(1.0);
    assert_eq!(a.passwords.get(&account).map(String::as_str), Some("typed in settings"));
    assert!(!a.jmap_refused.contains(&account), "the old password's refusal is not the new one's");
}

/// What another mailbox's read brings is nobody's.
#[test]
fn an_answer_for_a_mailbox_no_longer_open_is_dropped() {
    let (mut a, _, _) = app(found);
    assert!(a.ews_calendar_tick_at(0.0));
    let job = a.ews_calendar.job.as_mut().unwrap();
    job.opening = job.opening.wrapping_add(1);
    a.poll_ews_calendar(1.0);
    assert!(titles(&a).is_empty());
}

/// One occurrence the server couldn't give whole: what came is still taken in, but the stretch is
/// not taken as read — the days come back at the failed-read pace, not once the five fresh
/// minutes have passed over a window that is missing something.
#[test]
fn an_incomplete_read_is_applied_but_not_taken_as_read() {
    let (mut a, account, asked) = app(|request| {
        let mut result = found(request);
        if let Some(download) = result.events.first_mut() {
            download.complete = false;
        }
        result
    });
    assert!(a.ews_calendar_tick_at(0.0));
    a.poll_ews_calendar(1.0);
    assert_eq!(titles(&a).len(), 1, "what came is still taken in");
    assert!(a.ews_calendar.read.is_empty(), "the stretch is not taken as read");
    assert!(a.ews_calendar.failures.contains_key(&account), "and it waits at the failed-read pace");
    // Past the first patience, well inside the five minutes a whole read would have kept.
    assert!(a.ews_calendar_tick_at(2.0 * MINUTE));
    assert_eq!(asked.borrow().len(), 2);
}

/// The calendar part of a Send/Receive that came cut — one occurrence unreadable, a list over
/// the bound — is not taken as read either: the days stay for the calendar's own read.
#[test]
fn a_cut_send_receive_read_is_not_recorded_as_read() {
    let (mut a, account, asked) = app(found);
    let window = a.session.calendar_window();
    let mut result = found(&EwsDirectoryRequest { account, email: ME.into(), from: window.0 - 1, to: window.1 + 1, ..Default::default() });
    if let Some(download) = result.events.first_mut() {
        download.complete = false;
    }
    a.ews_calendar_send_receive_read(&result);
    assert!(a.ews_calendar.read.is_empty(), "a cut read says nothing about its stretch");
    assert!(a.ews_calendar_tick_at(0.0), "so the calendar reads for itself");
    assert_eq!(asked.borrow().len(), 1);
}

/// Another mailbox takes the place of the open one: the read cache is keyed by account id, which
/// the new mailbox may hand out again (#503), so the calendar's read state goes with the old one
/// and its read in flight is called off.
#[test]
fn the_calendar_read_state_goes_with_the_replaced_mailbox() {
    let (mut a, account, _) = app(found);
    let window = a.session.calendar_window();
    assert!(a.ews_calendar_tick_at(0.0));
    a.ews_calendar_was_read(account, window.0 - 1, window.1 + 1, 0.0);
    a.session.replace_mailbox(mailcraft_model::Mailbox::with_local_account("", ""));
    a.drop_secrets_if_replaced();
    assert!(a.ews_calendar.read.is_empty());
    assert!(a.ews_calendar.failures.is_empty());
    assert!(!a.ews_calendar_reading(), "the read in flight is called off");
}

/// The account's EWS address changed: what its old server answered says nothing about the new
/// one's days, and the read in flight was asked of the old server.
#[test]
fn an_edited_ews_endpoint_clears_the_days_the_old_server_answered() {
    let (mut a, account, _) = app(found);
    let window = a.session.calendar_window();
    assert!(a.ews_calendar_tick_at(0.0));
    a.ews_calendar_was_read(account, window.0 - 1, window.1 + 1, 0.0);
    a.execute("account.edit", json!({"id": account, "ews": {"url": "https://other.example.org/EWS/Exchange.asmx"}})).unwrap();
    assert!(a.ews_calendar.read.is_empty(), "the old server's days are not the new one's");
    assert!(a.ews_calendar.failures.is_empty());
    assert!(!a.ews_calendar_reading(), "the read in flight was asked of the old server");
}

/// Undo brings another EWS endpoint back: the days the one it undid answered with are not the
/// restored one's, and a read in flight was asked of the other server.
#[test]
fn undoing_an_ews_endpoint_change_clears_the_days_the_other_server_answered() {
    let (mut a, account, _) = app(found);
    let window = a.session.calendar_window();
    a.execute("account.edit", json!({"id": account, "ews": {"url": "https://other.example.org/EWS/Exchange.asmx"}})).unwrap();
    a.passwords.insert(account, "not-a-real-password".into()); // the old server's password is gone with it; typed again
    assert!(a.ews_calendar_tick_at(0.0), "the new endpoint is asked for the days on screen");
    a.ews_calendar_was_read(account, window.0 - 1, window.1 + 1, 0.0);
    a.execute("edit.undo", json!({})).unwrap();
    assert!(a.ews_calendar.read.is_empty(), "the undone endpoint's days are not the restored one's");
    assert!(a.ews_calendar.failures.is_empty());
    assert!(!a.ews_calendar_reading(), "the read in flight was asked of the other server");
}
